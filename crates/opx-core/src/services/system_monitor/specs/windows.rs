//! Windows 采集：WMI（Win32_Processor / Win32_PhysicalMemory / 性能类）。
//!
//! 约定：
//! - 静态信息（插槽、缓存、内存条规格）进程内只查一次并缓存；
//! - 会变的 WMI 计数（进程 / 线程 / 句柄 / 已提交 / 分页池）按 TTL 缓存；
//! - WMI 不可用（COM 初始化失败、被裁剪的精简系统）时全部留空，不影响其它采样。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use wmi::{COMLibrary, Variant, WMIConnection, WMIError};

use crate::models::system::{CpuSpec, MemorySpec, SystemSpecs};

/// 静态规格：整机不变，进程内查一次。
#[derive(Debug, Clone, Default)]
struct StaticSpecs {
    cpu: CpuSpec,
    memory: MemorySpec,
}

/// 前端默认 1000ms 采样；动态字段不进折线图，2s（两个采样周期）让 WMI 建连 +
/// 4 条查询减半。最坏新鲜度损失 1s，换来的是每秒少一次数百毫秒的系统级查询。
const DYNAMIC_TTL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct DynamicSpecsCache {
    refreshed_at: Option<Instant>,
    specs: SystemSpecs,
}

impl DynamicSpecsCache {
    /// `now` 由调用方传入，便于用固定时钟验证 TTL 边界。
    fn get(&mut self, now: Instant, refresh: impl FnOnce() -> SystemSpecs) -> SystemSpecs {
        let stale = self
            .refreshed_at
            .is_none_or(|at| now.duration_since(at) >= DYNAMIC_TTL);
        if stale {
            self.specs = refresh();
            self.refreshed_at = Some(now);
        }
        self.specs.clone()
    }
}

static DYNAMIC_CACHE: OnceLock<Mutex<DynamicSpecsCache>> = OnceLock::new();

fn dynamic_specs() -> SystemSpecs {
    let mut cache = DYNAMIC_CACHE
        .get_or_init(|| Mutex::new(DynamicSpecsCache::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache.get(Instant::now(), || {
        let mut fresh = SystemSpecs::default();
        if let Some(conn) = connect() {
            collect_dynamic(&conn, &mut fresh);
        }
        fresh
    })
}

pub(super) fn collect(specs: &mut SystemSpecs) {
    let cached = static_specs();
    specs.cpu = cached.cpu;
    specs.memory = cached.memory;

    let dynamic = dynamic_specs();
    specs.cpu.processes = dynamic.cpu.processes;
    specs.cpu.threads = dynamic.cpu.threads;
    specs.cpu.handles = dynamic.cpu.handles;
    specs.memory.available = dynamic.memory.available;
    specs.memory.committed_total = dynamic.memory.committed_total;
    specs.memory.committed_used = dynamic.memory.committed_used;
    specs.memory.cached = dynamic.memory.cached;
    specs.memory.paged_pool = dynamic.memory.paged_pool;
    specs.memory.non_paged_pool = dynamic.memory.non_paged_pool;

    // 免提权 Win32/PDH 补齐 WMI 缺失或误报的字段：这些值优先于 WMI。
    if let Some(counts) = super::super::windows_telemetry::sample_performance_counts() {
        specs.cpu.processes = Some(counts.processes);
        specs.cpu.threads = Some(counts.threads);
        specs.cpu.handles = Some(counts.handles);
        specs.memory.cached = Some(counts.cached);
        specs.memory.paged_pool = Some(counts.paged);
        specs.memory.non_paged_pool = Some(counts.non_paged);
    }
    if let Some(enabled) = super::super::windows_telemetry::virtualization_enabled() {
        specs.cpu.virtualization = Some(enabled);
    }
    if let Some(reserved) = super::super::windows_telemetry::sample_hardware_reserved() {
        specs.memory.hardware_reserved = Some(reserved);
    }
    specs.cpu.power_watts = super::super::windows_telemetry::sample_cpu_power();

    // Windows 不采集 CPU 温度：免驱动的 PDH 只有 ACPI 热区（主板固件给的静态值，
    // 全核负载时仍恒定不变），不是 CPU DTS 核心温度。真实核心温度需要内核驱动
    //（PawnIO / WinRing0）或外部软件（LibreHardwareMonitor / HWiNFO）常驻，
    // 与本项目「不提权、不依赖外部组件」的约定冲突。字段保持 None → 前端显示「不可用」。
    // Linux 分支仍从 sysfs 读真实 CPU 温度。
}

fn static_specs() -> StaticSpecs {
    /// 不完整时最多重查这么多次：够覆盖启动期的瞬时失败，又不至于在
    /// 确实没有 SMBIOS 数据的机器（精简系统 / 虚拟机）上每秒重查一遍。
    const MAX_ATTEMPTS: u32 = 5;

    static CACHE: OnceLock<StaticSpecs> = OnceLock::new();
    static ATTEMPTS: AtomicU32 = AtomicU32::new(0);
    if let Some(cached) = CACHE.get() {
        return cached.clone();
    }
    let mut fresh = StaticSpecs::default();
    // 连不上 WMI 时不要写缓存：否则一次失败会让静态规格在整个进程生命周期内永久为空
    //（历史 bug：主线程首次采样恰好吃到 COM 单元冲突，之后即便换成可用线程也救不回来）。
    let Some(conn) = connect() else { return fresh };
    collect_static(&conn, &mut fresh);
    if !is_usable(&fresh) && ATTEMPTS.fetch_add(1, Ordering::Relaxed) + 1 < MAX_ATTEMPTS {
        return fresh;
    }
    let _ = CACHE.set(fresh.clone());
    fresh
}

/// 只有拿到关键规格才算「查成功」，否则下次采样继续重试。
fn is_usable(specs: &StaticSpecs) -> bool {
    specs.cpu.physical_cores.is_some() && specs.memory.slots_used.is_some()
}

/// 采样线程的 COM 单元不一定是 MTA：Tauri 的同步命令跑在主线程（STA），
/// 而 `COMLibrary::new()` 固定按 MTA 初始化，会拿到 `RPC_E_CHANGED_MODE`。
/// 此时线程的 COM 其实已经初始化好了，直接用当前单元即可（本地 WMI 不需要代理）。
fn connect() -> Option<WMIConnection> {
    match COMLibrary::new() {
        Ok(com) => WMIConnection::new(com)
            .map_err(|err| warn_once(&format!("WMI 连接失败：{err}")))
            .ok(),
        Err(WMIError::HResultError { hres }) if hres == RPC_E_CHANGED_MODE.0 => {
            // SAFETY: 返回 RPC_E_CHANGED_MODE 说明本线程已初始化 COM（只是单元模型不同），
            // 且本函数不做任何 CoUninitialize，单元在调用期间始终有效。
            let com = unsafe { COMLibrary::assume_initialized() };
            WMIConnection::new(com)
                .map(|conn| {
                    tracing::debug!("WMI 复用调用线程已有的 COM 单元（STA）连接成功");
                    conn
                })
                .map_err(|err| warn_once(&format!("WMI 连接失败（STA 单元）：{err}")))
                .ok()
        }
        Err(err) => {
            warn_once(&format!("WMI COM 初始化失败：{err}"));
            None
        }
    }
}

/// 采样每秒一次，失败日志只留第一条，避免刷屏盖掉有用信息。
fn warn_once(message: &str) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!("{message}（同类失败后续不再重复记录）");
    }
}

fn rows(conn: &WMIConnection, query: &str) -> Vec<HashMap<String, Variant>> {
    match conn.raw_query::<HashMap<String, Variant>>(query) {
        Ok(rows) => rows,
        Err(err) => {
            warn_once(&format!("WMI 查询失败：{query} → {err}"));
            Vec::new()
        }
    }
}

fn collect_static(conn: &WMIConnection, cached: &mut StaticSpecs) {
    if let Some(row) = rows(
        conn,
        "SELECT NumberOfCores, MaxClockSpeed, SocketDesignation, L2CacheSize, L3CacheSize \
         FROM Win32_Processor",
    )
    .into_iter()
    .next()
    {
        cached.cpu.physical_cores = num(&row, "NumberOfCores").map(|v| v as u32);
        cached.cpu.base_frequency_mhz = num(&row, "MaxClockSpeed");
        cached.cpu.socket = text(&row, "SocketDesignation");
        cached.cpu.l2_cache_kb = num(&row, "L2CacheSize");
        cached.cpu.l3_cache_kb = num(&row, "L3CacheSize");
    }

    // Win32_CacheMemory 的 Level 采用 SMBIOS 编码：3 = L1、4 = L2、5 = L3。
    let l1: u64 = rows(conn, "SELECT Level, MaxCacheSize FROM Win32_CacheMemory")
        .iter()
        .filter(|row| num(row, "Level") == Some(3))
        .filter_map(|row| num(row, "MaxCacheSize"))
        .sum();
    if l1 > 0 {
        cached.cpu.l1_cache_kb = Some(l1);
    }

    if let Some(row) = rows(conn, "SELECT VirtualizationFirmwareEnabled FROM Win32_Processor")
        .into_iter()
        .next()
    {
        cached.cpu.virtualization = flag(&row, "VirtualizationFirmwareEnabled");
    }

    let modules = rows(
        conn,
        "SELECT Capacity, Speed, ConfiguredClockSpeed, SMBIOSMemoryType, FormFactor \
         FROM Win32_PhysicalMemory",
    );
    if !modules.is_empty() {
        cached.memory.slots_used = Some(modules.len() as u32);
        cached.memory.speed_mts = modules
            .iter()
            .filter_map(|row| num(row, "ConfiguredClockSpeed").or_else(|| num(row, "Speed")))
            .max()
            .map(|v| v as u32);
        cached.memory.memory_type = modules
            .iter()
            .find_map(|row| num(row, "SMBIOSMemoryType"))
            .map(memory_type_name)
            .map(str::to_string);
        cached.memory.form_factor = modules
            .iter()
            .find_map(|row| num(row, "FormFactor"))
            .map(form_factor_name)
            .map(str::to_string);
    }

    if let Some(row) = rows(conn, "SELECT MemoryDevices FROM Win32_PhysicalMemoryArray")
        .into_iter()
        .next()
    {
        cached.memory.slots_total = num(&row, "MemoryDevices").map(|v| v as u32);
    }

    // 为硬件保留 = 已安装物理内存 − 操作系统可见内存（两个类分别查，WQL 不支持联表）。
    let installed = rows(conn, "SELECT TotalPhysicalMemory FROM Win32_ComputerSystem")
        .into_iter()
        .next()
        .and_then(|row| num(&row, "TotalPhysicalMemory"));
    let visible = rows(conn, "SELECT TotalVisibleMemorySize FROM Win32_OperatingSystem")
        .into_iter()
        .next()
        .and_then(|row| num(&row, "TotalVisibleMemorySize"))
        .map(super::kb_to_bytes);
    if let (Some(installed), Some(visible)) = (installed, visible) {
        cached.memory.hardware_reserved = Some(installed.saturating_sub(visible));
    }
}

fn collect_dynamic(conn: &WMIConnection, specs: &mut SystemSpecs) {
    if let Some(row) = rows(conn, "SELECT Processes, Threads FROM Win32_PerfFormattedData_PerfOS_System")
        .into_iter()
        .next()
    {
        specs.cpu.processes = num(&row, "Processes").map(|v| v as u32);
        specs.cpu.threads = num(&row, "Threads").map(|v| v as u32);
    }

    if let Some(row) = rows(
        conn,
        "SELECT HandleCount, ThreadCount FROM Win32_PerfFormattedData_PerfProc_Process \
         WHERE Name='_Total'",
    )
    .into_iter()
    .next()
    {
        specs.cpu.handles = num(&row, "HandleCount");
        if specs.cpu.threads.is_none() {
            specs.cpu.threads = num(&row, "ThreadCount").map(|v| v as u32);
        }
    }

    if let Some(row) = rows(
        conn,
        "SELECT TotalVisibleMemorySize, FreePhysicalMemory, TotalVirtualMemorySize, \
         FreeVirtualMemory FROM Win32_OperatingSystem",
    )
    .into_iter()
    .next()
    {
        specs.memory.available = num(&row, "FreePhysicalMemory").map(super::kb_to_bytes);
        if let (Some(total), Some(free)) = (
            num(&row, "TotalVirtualMemorySize"),
            num(&row, "FreeVirtualMemory"),
        ) {
            let (total, free) = (super::kb_to_bytes(total), super::kb_to_bytes(free));
            specs.memory.committed_total = Some(total);
            specs.memory.committed_used = Some(total.saturating_sub(free));
        }
    }

    if let Some(row) = rows(
        conn,
        "SELECT CacheBytes, PoolPagedBytes, PoolNonpagedBytes \
         FROM Win32_PerfRawData_PerfOS_Memory",
    )
    .into_iter()
    .next()
    {
        specs.memory.cached = num(&row, "CacheBytes");
        specs.memory.paged_pool = num(&row, "PoolPagedBytes");
        specs.memory.non_paged_pool = num(&row, "PoolNonpagedBytes");
    }
}

fn num(row: &HashMap<String, Variant>, key: &str) -> Option<u64> {
    match row.get(key)? {
        Variant::UI8(value) => Some(*value),
        Variant::UI4(value) => Some(*value as u64),
        Variant::UI2(value) => Some(*value as u64),
        Variant::UI1(value) => Some(*value as u64),
        Variant::I8(value) => (*value >= 0).then_some(*value as u64),
        Variant::I4(value) => (*value >= 0).then_some(*value as u64),
        Variant::I2(value) => (*value >= 0).then_some(*value as u64),
        Variant::R8(value) => (*value >= 0.0).then_some(*value as u64),
        Variant::String(value) => value.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn text(row: &HashMap<String, Variant>, key: &str) -> Option<String> {
    match row.get(key)? {
        Variant::String(value) => {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        _ => None,
    }
}

fn flag(row: &HashMap<String, Variant>, key: &str) -> Option<bool> {
    match row.get(key)? {
        Variant::Bool(value) => Some(*value),
        _ => None,
    }
}

/// SMBIOS 内存类型编码 → 可读名称（只列实际见过的代际）。
fn memory_type_name(code: u64) -> &'static str {
    match code {
        20 => "DDR",
        21 => "DDR2",
        24 => "DDR3",
        26 => "DDR4",
        27 => "LPDDR",
        28 => "LPDDR2",
        29 => "LPDDR3",
        30 => "LPDDR4",
        34 => "DDR5",
        35 => "LPDDR5",
        _ => "Unknown",
    }
}

/// SMBIOS 外形规格编码 → 可读名称。
fn form_factor_name(code: u64) -> &'static str {
    match code {
        8 => "DIMM",
        12 => "SODIMM",
        13 => "SRIMM",
        7 => "SIMM",
        11 => "RIMM",
        23 => "LGA",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 回归：TTL 内复用缓存，到期才重查 WMI（用注入时钟，不依赖真实等待）。
    #[test]
    fn dynamic_specs_cache_refreshes_only_after_ttl() {
        let mut cache = DynamicSpecsCache::default();
        let base = Instant::now();
        let fetches = AtomicU32::new(0);
        let mut refresh = || {
            let n = fetches.fetch_add(1, Ordering::Relaxed) + 1;
            let mut specs = SystemSpecs::default();
            specs.cpu.processes = Some(n);
            specs
        };

        assert_eq!(cache.get(base, &mut refresh).cpu.processes, Some(1));
        assert_eq!(
            cache
                .get(base + Duration::from_millis(1_999), &mut refresh)
                .cpu
                .processes,
            Some(1)
        );
        assert_eq!(fetches.load(Ordering::Relaxed), 1, "TTL 内不应重查 WMI 动态字段");
        assert_eq!(
            cache.get(base + DYNAMIC_TTL, &mut refresh).cpu.processes,
            Some(2)
        );
        assert_eq!(fetches.load(Ordering::Relaxed), 2, "TTL 到期必须重查一次");
    }

    #[test]
    fn memory_type_codes_match_smbios() {
        assert_eq!(memory_type_name(26), "DDR4");
        assert_eq!(memory_type_name(34), "DDR5");
        assert_eq!(memory_type_name(9999), "Unknown");
    }

    #[test]
    fn form_factor_codes_match_smbios() {
        assert_eq!(form_factor_name(8), "DIMM");
        assert_eq!(form_factor_name(12), "SODIMM");
    }

    #[test]
    fn numeric_variants_are_read_across_widths() {
        let mut row: HashMap<String, Variant> = HashMap::new();
        row.insert("a".into(), Variant::UI4(7));
        row.insert("b".into(), Variant::UI8(9));
        row.insert("c".into(), Variant::String("11".into()));
        row.insert("d".into(), Variant::Bool(true));
        assert_eq!(num(&row, "a"), Some(7));
        assert_eq!(num(&row, "b"), Some(9));
        assert_eq!(num(&row, "c"), Some(11));
        assert_eq!(num(&row, "d"), None);
        assert_eq!(num(&row, "missing"), None);
    }

    #[test]
    fn empty_strings_are_not_text() {
        let mut row: HashMap<String, Variant> = HashMap::new();
        row.insert("blank".into(), Variant::String("   ".into()));
        assert_eq!(text(&row, "blank"), None);
    }

    /// 实机核对：`cargo test --lib live_specs_dump -- --ignored --nocapture`
    ///
    /// 性能页出现「不可用」时先跑这个：字段在这里为空，说明采集侧没拿到；
    /// 这里不为空而界面仍为空，说明问题在前端映射。
    #[test]
    #[ignore = "实机采集：打印本机规格 JSON"]
    fn live_specs_dump() {
        let specs = crate::services::system_monitor::specs::collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&specs).expect("serialize specs")
        );
    }

    /// 实机核对：调用方线程是 STA（Tauri 主线程就是）时也必须采到规格。
    ///
    /// 回归用：`cargo test --lib live_specs_on_sta_thread -- --ignored --nocapture`
    #[test]
    #[ignore = "实机采集：在 STA 单元上验证 WMI 兜底路径"]
    fn live_specs_on_sta_thread() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .expect("本线程应能初始化为 STA");
        let specs = crate::services::system_monitor::specs::collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&specs).expect("serialize specs")
        );
        assert!(
            specs.cpu.physical_cores.is_some(),
            "STA 线程上 WMI 未生效：CPU 规格为空（connect 的 RPC_E_CHANGED_MODE 兜底没走到）"
        );
        assert!(specs.memory.slots_used.is_some(), "STA 线程上内存条规格为空");
    }
}
