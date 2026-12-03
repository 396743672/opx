//! Windows 免提权性能计数器（PDH）与 Win32 系统信息。
//!
//! 这里只采集 Argus 在标准用户下也能拿到的字段：
//! - `\Energy Meter(*)\Power`：CPU 封装/核心功耗（mW）；
//! - `\Processor Information(*)\Actual Frequency` / `% Processor Performance`：当前主频；
//! - `\LogicalDisk(*)\Disk Read/Write Bytes/sec`：逻辑盘读写速率；
//! - `GetPhysicallyInstalledSystemMemory` / `GlobalMemoryStatusEx`：为硬件保留的内存；
//! - `IsProcessorFeaturePresent`：虚拟化是否启用；
//! - `GetPerformanceInfo`：进程/线程/句柄、缓存与池字节（交叉校验 WMI）。
//!
//! ACPI 热区温度同样可以标准用户读取，但评估 `_TMP` 会触发部分笔记本固件
//! 被动散热限频。因此 `sample_thermal_zones()` 只提供函数，**不进入默认采样
//! 路径**；只有显式设置环境变量 `OPX_ENABLE_ACPI_THERMAL=1` 时才调用。

use std::collections::HashMap;
use std::mem::{size_of, MaybeUninit};
use std::ptr;
use std::slice;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::BOOL;
use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_FMT_LARGE,
    PDH_MORE_DATA,
};
use windows_sys::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_sys::Win32::System::SystemInformation::{
    GetPhysicallyInstalledSystemMemory, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

const CPU_POWER_PATH: &str = r"\Energy Meter(*)\Power";
const CPU_FREQ_PATH: &str = r"\Processor Information(*)\Actual Frequency";
const CPU_PERF_PATH: &str = r"\Processor Information(*)\% Processor Performance";
const DISK_READ_PATH: &str = r"\LogicalDisk(*)\Disk Read Bytes/sec";
const DISK_WRITE_PATH: &str = r"\LogicalDisk(*)\Disk Write Bytes/sec";
const THERMAL_PRECISE_PATH: &str = r"\Thermal Zone Information(*)\High Precision Temperature";
const THERMAL_PATH: &str = r"\Thermal Zone Information(*)\Temperature";

struct PdhQuery {
    query: isize,
}

impl PdhQuery {
    fn open() -> Option<Self> {
        let mut query = 0isize;
        if unsafe { PdhOpenQueryW(ptr::null(), 0, &mut query) } != 0 {
            return None;
        }
        Some(Self { query })
    }

    fn add(&self, path: &str) -> Option<isize> {
        add_counter(self.query, path)
    }

    fn collect(&self) -> bool {
        (unsafe { PdhCollectQueryData(self.query) }) == 0
    }
}

impl Drop for PdhQuery {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

// PDH 句柄是进程级资源；同一查询同一时刻只允许一个线程使用。
unsafe impl Send for PdhQuery {}

fn add_counter(query: isize, path: &str) -> Option<isize> {
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    let mut counter = 0isize;
    let status = unsafe { PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut counter) };
    (status == 0).then_some(counter)
}

/// 读取通配计数器，返回 `(实例名, 格式化值)`；实例名保留 PDH 原始大小写。
fn read_array(counter: isize, format: PDH_FMT) -> Vec<(String, f64)> {
    let mut bytes = 0u32;
    let mut count = 0u32;
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            format,
            &mut bytes,
            &mut count,
            ptr::null_mut(),
        )
    };
    if status != PDH_MORE_DATA || bytes == 0 || count == 0 {
        return Vec::new();
    }

    // PDH 返回的是字节数；用 u64 槽位保证指针按 8 字节对齐。
    let words = (bytes as usize).div_ceil(size_of::<u64>());
    let mut buffer = Vec::<MaybeUninit<u64>>::with_capacity(words);
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            format,
            &mut bytes,
            &mut count,
            buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
        )
    };
    if status != 0 {
        return Vec::new();
    }
    unsafe { buffer.set_len(words) };
    let items = unsafe {
        slice::from_raw_parts(
            buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
            count as usize,
        )
    };

    let mut values = Vec::with_capacity(count as usize);
    for item in items {
        if item.szName.is_null() || item.FmtValue.CStatus > 1 {
            continue;
        }
        let mut len = 0usize;
        unsafe {
            while *item.szName.add(len) != 0 {
                len += 1;
            }
        }
        let name =
            String::from_utf16_lossy(unsafe { slice::from_raw_parts(item.szName, len) });
        let value = if format == PDH_FMT_LARGE {
            unsafe { item.FmtValue.Anonymous.largeValue as f64 }
        } else {
            unsafe { item.FmtValue.Anonymous.doubleValue }
        };
        if value.is_finite() {
            values.push((name, value));
        }
    }
    values
}

fn total_or_first(values: &[(String, f64)]) -> Option<f64> {
    values
        .iter()
        .find(|(name, _)| name == "_Total")
        .or_else(|| values.first())
        .map(|(_, value)| *value)
}

struct CpuCounters {
    query: PdhQuery,
    energy: Option<isize>,
    actual_freq: Option<isize>,
    perf_pct: Option<isize>,
    last_collect: Instant,
    sampled_once: bool,
}

impl CpuCounters {
    fn open() -> Option<Self> {
        let query = PdhQuery::open()?;
        let energy = query.add(CPU_POWER_PATH);
        let actual_freq = query.add(CPU_FREQ_PATH);
        let perf_pct = query.add(CPU_PERF_PATH);
        // 速率计数器要先有一次基线采样。
        query.collect();
        Some(Self {
            query,
            energy,
            actual_freq,
            perf_pct,
            last_collect: Instant::now(),
            sampled_once: false,
        })
    }

    /// 功耗与主频共用同一个查询；同一次 `/system/info` 里只收集一次，
    /// 否则紧挨着的两次采集会让速率计数器除出一个近乎零的时间窗。
    fn collect_once_per_sample(&mut self) -> bool {
        if self.sampled_once && self.last_collect.elapsed() < Duration::from_millis(50) {
            return true;
        }
        if !self.query.collect() {
            return false;
        }
        self.sampled_once = true;
        self.last_collect = Instant::now();
        true
    }
}

static CPU_COUNTERS: OnceLock<Mutex<Option<CpuCounters>>> = OnceLock::new();

fn cpu_counters() -> Option<std::sync::MutexGuard<'static, Option<CpuCounters>>> {
    let lock = CPU_COUNTERS.get_or_init(|| Mutex::new(CpuCounters::open()));
    Some(lock.lock().unwrap_or_else(|poison| poison.into_inner()))
}

/// `\Energy Meter(*)\Power` 的 mW 读数 → 瓦。
///
/// 与 Argus 一致：优先 RAPL `_PKG`（封装），其次 `_PP0`（核心）；同一域的
/// 多个插槽累加。`_Total`、负值和非有限值一律跳过。
fn cpu_power_from_meters(meters: &[(String, f64)]) -> Option<f64> {
    let mut package = 0.0;
    let mut cores = 0.0;
    let mut rails = 0.0;
    let mut has_package = false;
    let mut has_cores = false;
    let mut has_rails = false;

    for (name, milliwatts) in meters {
        if name == "_Total" || !milliwatts.is_finite() || *milliwatts < 0.0 {
            continue;
        }
        let upper = name.to_ascii_uppercase();
        if upper == "CPU" || upper.starts_with("CPU_") {
            rails += milliwatts / 1000.0;
            has_rails = true;
            continue;
        }
        match upper.rsplit('_').next() {
            Some("PKG") => {
                package += milliwatts / 1000.0;
                has_package = true;
            }
            Some("PP0") => {
                cores += milliwatts / 1000.0;
                has_cores = true;
            }
            // PP1（核显）与 DRAM 不属于 CPU 封装口径，不并入本字段。
            _ => {}
        }
    }

    if has_package {
        Some(package)
    } else if has_cores {
        Some(cores)
    } else if has_rails {
        Some(rails)
    } else {
        None
    }
}

pub(super) fn sample_cpu_power() -> Option<f64> {
    let mut guard = cpu_counters()?;
    let counters = guard.as_mut()?;
    if !counters.collect_once_per_sample() {
        return None;
    }
    let meters = counters
        .energy
        .map(|counter| read_array(counter, PDH_FMT_DOUBLE))
        .unwrap_or_default();
    cpu_power_from_meters(&meters)
}

/// 当前主频（MHz）：优先 `Actual Frequency`，退回 `% Processor Performance × 标频`。
pub(super) fn sample_cpu_frequency(base_mhz: Option<u64>) -> Option<u64> {
    let mut guard = cpu_counters()?;
    let counters = guard.as_mut()?;
    if !counters.collect_once_per_sample() {
        return None;
    }
    if let Some(counter) = counters.actual_freq {
        if let Some(mhz) = total_or_first(&read_array(counter, PDH_FMT_DOUBLE)) {
            if mhz.is_finite() && (1.0..100_000.0).contains(&mhz) {
                return Some(mhz.round() as u64);
            }
        }
    }
    let base = base_mhz?;
    if let Some(counter) = counters.perf_pct {
        if let Some(percent) = total_or_first(&read_array(counter, PDH_FMT_DOUBLE)) {
            if percent.is_finite() && (0.0..10_000.0).contains(&percent) {
                let mhz = (base as f64 * percent / 100.0).round() as u64;
                if mhz > 0 {
                    return Some(mhz);
                }
            }
        }
    }
    None
}

struct DiskCounters {
    query: PdhQuery,
    read: Option<isize>,
    write: Option<isize>,
}

impl DiskCounters {
    fn open() -> Option<Self> {
        let query = PdhQuery::open()?;
        let read = query.add(DISK_READ_PATH);
        let write = query.add(DISK_WRITE_PATH);
        query.collect();
        Some(Self { query, read, write })
    }
}

/// 逻辑盘读写速率，键为 PDH 实例名的小写形式（例如 `c:`）。
pub(super) fn sample_disk_io() -> HashMap<String, (u64, u64)> {
    static DISK_COUNTERS: OnceLock<Mutex<Option<DiskCounters>>> = OnceLock::new();
    let lock = DISK_COUNTERS.get_or_init(|| Mutex::new(DiskCounters::open()));
    let guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(counters) = guard.as_ref() else {
        return HashMap::new();
    };
    if !counters.query.collect() {
        return HashMap::new();
    }

    let reads = counters
        .read
        .map(|counter| read_array(counter, PDH_FMT_LARGE))
        .unwrap_or_default();
    let writes = counters
        .write
        .map(|counter| read_array(counter, PDH_FMT_LARGE))
        .unwrap_or_default();
    let mut result: HashMap<String, (u64, u64)> = HashMap::new();
    for (name, value) in reads {
        if value >= 0.0 {
            let slot = result.entry(name.to_ascii_lowercase()).or_default();
            slot.0 = value as u64;
        }
    }
    for (name, value) in writes {
        if value >= 0.0 {
            let slot = result.entry(name.to_ascii_lowercase()).or_default();
            slot.1 = value as u64;
        }
    }
    result.remove("_total");
    result
}

/// 物理盘符 → PDH 实例名，例如 `C:\` / `C:` / `C` → `c:`。
pub(super) fn disk_instance_key(mount_point: &str, name: &str) -> String {
    let raw = if !mount_point.trim().is_empty() {
        mount_point
    } else {
        name
    };
    let trimmed = raw.trim().trim_end_matches(['\\', '/']);
    let drive = trimmed.get(..2).filter(|_| {
        trimmed
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && trimmed.as_bytes().get(1) == Some(&b':')
    });
    drive.unwrap_or(trimmed).to_ascii_lowercase()
}

fn hypervisor_present() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        // 0x40000000 返回 hypervisor 支持的最大叶子号；
        // 0x40000001 的 EAX 才是中性接口版本号 "Hv#1"，不是厂商签名串。
        if __cpuid(0x4000_0000).eax < 0x4000_0001 {
            return false;
        }
        is_hypervisor_interface(__cpuid(0x4000_0001).eax)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Microsoft 规定 `CPUID.40000001H:EAX` 为 "Hv#1"（小端 0x3123_7648）。
fn is_hypervisor_interface(eax: u32) -> bool {
    eax.to_le_bytes() == *b"Hv#1"
}

/// `IsProcessorFeaturePresent` 在 Hyper-V 占用 VT-x 时会返回 false；此时用
/// CPUID `0x40000001 == "Hv#1"` 认定虚拟化确实启用。返回 None 表示交给 WMI 兜底。
pub(super) fn virtualization_enabled() -> Option<bool> {
    let enabled = unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) } != 0;
    (enabled || hypervisor_present()).then_some(true)
}

fn hardware_reserved(installed_kib: u64, visible_bytes: u64) -> Option<u64> {
    let reserved = installed_kib.saturating_mul(1024).saturating_sub(visible_bytes);
    (reserved > 0).then_some(reserved)
}

/// 为硬件保留 = 已安装物理内存 − 系统可用物理内存；为 0 时保持 None。
pub(super) fn sample_hardware_reserved() -> Option<u64> {
    let mut installed_kib = 0u64;
    if unsafe { GetPhysicallyInstalledSystemMemory(&mut installed_kib) } == 0
        || installed_kib == 0
    {
        return None;
    }
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return None;
    }
    hardware_reserved(installed_kib, status.ullTotalPhys)
}

pub(super) struct PerformanceCounts {
    pub cached: u64,
    pub paged: u64,
    pub non_paged: u64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u64,
}

/// `GetPerformanceInfo` 交叉校验 WMI 的进程/线程/句柄与内存池统计。
pub(super) fn sample_performance_counts() -> Option<PerformanceCounts> {
    let mut info: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
    info.cb = size_of::<PERFORMANCE_INFORMATION>() as u32;
    let ok: BOOL = unsafe { GetPerformanceInfo(&mut info, info.cb) };
    if ok == 0 || info.PageSize == 0 {
        return None;
    }
    let page = info.PageSize as u64;
    Some(PerformanceCounts {
        cached: (info.SystemCache as u64).saturating_mul(page),
        paged: (info.KernelPaged as u64).saturating_mul(page),
        non_paged: (info.KernelNonpaged as u64).saturating_mul(page),
        processes: info.ProcessCount,
        threads: info.ThreadCount,
        handles: info.HandleCount as u64,
    })
}

struct ThermalCounters {
    query: PdhQuery,
    counter: isize,
    precise: bool,
}

impl ThermalCounters {
    fn open() -> Option<Self> {
        let query = PdhQuery::open()?;
        if let Some(counter) = query.add(THERMAL_PRECISE_PATH) {
            return Some(Self {
                query,
                counter,
                precise: true,
            });
        }
        let counter = query.add(THERMAL_PATH)?;
        Some(Self {
            query,
            counter,
            precise: false,
        })
    }
}

static THERMAL_COUNTERS: OnceLock<Mutex<Option<ThermalCounters>>> = OnceLock::new();

fn thermal_to_celsius(raw: f64, precise: bool) -> f64 {
    let kelvin = if precise { raw / 10.0 } else { raw };
    kelvin - 273.15
}

/// ACPI 热区温度（°C）。**默认不调用**：`OPX_ENABLE_ACPI_THERMAL=1` 才进入采样。
pub(super) fn sample_thermal_zones() -> Vec<(String, f64)> {
    let lock = THERMAL_COUNTERS.get_or_init(|| Mutex::new(ThermalCounters::open()));
    let guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(counters) = guard.as_ref() else {
        return Vec::new();
    };
    if !counters.query.collect() {
        return Vec::new();
    }
    read_array(counters.counter, PDH_FMT_DOUBLE)
        .into_iter()
        .filter_map(|(name, raw)| {
            let celsius = thermal_to_celsius(raw, counters.precise);
            // 0 K / 0 °C 表示未报告；闲置热区可能恒定 -40 °C。
            if !celsius.is_finite() || !(1.0..150.0).contains(&celsius) {
                return None;
            }
            Some((name.trim_start_matches(r"\_TZ.").to_string(), celsius))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_meter_prefers_package_then_cores() {
        let meters = vec![
            ("_Total".into(), 9999.0),
            ("CPU Package 0_PKG".into(), 12_000.0),
            ("CPU Package 1_PKG".into(), 9_000.0),
            ("CPU Package 0_PP0".into(), 3_000.0),
            ("bad_NAN".into(), f64::NAN),
            ("bad_NEG".into(), -5.0),
        ];
        assert_eq!(cpu_power_from_meters(&meters), Some(21.0));
        let cores_only = vec![("DTS Package_PP0".into(), 7_500.0)];
        assert_eq!(cpu_power_from_meters(&cores_only), Some(7.5));
        let rails = vec![("CPU_Rail_0".into(), 5_000.0)];
        assert_eq!(cpu_power_from_meters(&rails), Some(5.0));
        assert_eq!(cpu_power_from_meters(&[("_Total".into(), 1.0)]), None);
    }

    #[test]
    fn thermal_zones_use_kelvin_and_reject_not_reported() {
        assert!((thermal_to_celsius(3_031.5, true) - 30.0).abs() < 0.01);
        assert!((thermal_to_celsius(303.15, false) - 30.0).abs() < 0.01);
        assert!(thermal_to_celsius(0.0, true) < 1.0);
    }

    /// 0x3123_7648 小端即 "Hv#1"；曾有实现误读 EBX/ECX/EDX，导致 Hyper-V 机器恒判「未启用」。
    #[test]
    fn hypervisor_interface_signature_is_read_from_eax() {
        assert!(is_hypervisor_interface(0x3123_7648));
        // 厂商签名 "Micr" 之类不是接口版本号。
        assert!(!is_hypervisor_interface(u32::from_le_bytes(*b"Micr")));
        assert!(!is_hypervisor_interface(0));
    }

    #[test]
    fn disk_instance_key_accepts_mount_point_and_name() {
        assert_eq!(disk_instance_key(r"C:\", "Local Disk"), "c:");
        assert_eq!(disk_instance_key("C:", "Local Disk"), "c:");
        assert_eq!(disk_instance_key("", "D:"), "d:");
        assert_eq!(disk_instance_key("", "HarddiskVolume3"), "harddiskvolume3");
    }

    #[test]
    fn hardware_reserved_is_positive_only() {
        assert_eq!(hardware_reserved(15_625_000, 15_000_000_000), Some(1_000_000_000));
        assert_eq!(hardware_reserved(15_625_000, 16_000_000_000), None);
        assert_eq!(hardware_reserved(15_625_000, 20_000_000_000), None);
    }

    #[test]
    fn pdh_query_can_be_opened_and_known_counter_added() {
        let query = PdhQuery::open().expect("PdhOpenQueryW must succeed on Windows");
        assert!(query.add(CPU_POWER_PATH).is_some());
        assert!(query.add(DISK_READ_PATH).is_some());
    }

    #[test]
    fn win32_memory_and_performance_apis_report_sane_values() {
        assert!(sample_hardware_reserved().is_none_or(|v| v < u64::MAX));
        if let Some(counts) = sample_performance_counts() {
            assert!(counts.threads > 0);
            assert!(counts.handles > 0);
        }
    }

    /// 人工核对本机实际采集结果；不使用硬件相关断言。
    #[test]
    fn smoke_report_live_counter_availability() {
        // 第一次调用建立 PDH 基线；速率计数器在第二次采样后才有真值。
        let _ = sample_cpu_power();
        let _ = sample_cpu_frequency(Some(3000));
        let _ = sample_disk_io();
        std::thread::sleep(Duration::from_millis(1_200));
        eprintln!("cpu power W: {:?}", sample_cpu_power());
        eprintln!("cpu freq MHz: {:?}", sample_cpu_frequency(Some(3000)));
        eprintln!("disk io: {:?}", sample_disk_io());
        eprintln!("hardware reserved: {:?}", sample_hardware_reserved());
        eprintln!("virtualization: {:?}", virtualization_enabled());
        eprintln!("perf counts present: {:?}", sample_performance_counts().is_some());
    }
}
