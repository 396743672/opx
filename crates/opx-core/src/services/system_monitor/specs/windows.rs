//! Windows 采集：WMI（Win32_Processor / Win32_PhysicalMemory / 性能类）。
//!
//! 约定：
//! - 静态信息（插槽、缓存、内存条规格）进程内只查一次并缓存；
//! - 每次采样只查会变的计数（进程 / 线程 / 句柄 / 已提交 / 分页池）；
//! - WMI 不可用（COM 初始化失败、被裁剪的精简系统）时全部留空，不影响其它采样。

use std::collections::HashMap;
use std::sync::OnceLock;

use wmi::{COMLibrary, Variant, WMIConnection};

use crate::models::system::{CpuSpec, MemorySpec, SystemSpecs};

/// 静态规格：整机不变，进程内查一次。
#[derive(Debug, Clone, Default)]
struct StaticSpecs {
    cpu: CpuSpec,
    memory: MemorySpec,
}

pub(super) fn collect(specs: &mut SystemSpecs) {
    let cached = static_specs();
    specs.cpu = cached.cpu.clone();
    specs.memory = cached.memory.clone();

    if let Some(conn) = connect() {
        collect_dynamic(&conn, specs);
    }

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

    // 默认不采样 ACPI 热区：评估 _TMP 可能触发部分笔记本固件被动限频。
    // 需要核对温度时显式设置 OPX_ENABLE_ACPI_THERMAL=1。
    if std::env::var_os("OPX_ENABLE_ACPI_THERMAL").is_some_and(|v| v.to_str() == Some("1")) {
        let hottest = super::super::windows_telemetry::sample_thermal_zones()
            .into_iter()
            .map(|(_, celsius)| celsius)
            .fold(f64::NAN, f64::max);
        if hottest.is_finite() {
            specs.cpu.temperature_celsius = Some(hottest);
        }
    }
}

fn static_specs() -> &'static StaticSpecs {
    static CACHE: OnceLock<StaticSpecs> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut cached = StaticSpecs::default();
        let Some(conn) = connect() else { return cached };
        collect_static(&conn, &mut cached);
        cached
    })
}

fn connect() -> Option<WMIConnection> {
    let com = COMLibrary::new().ok()?;
    WMIConnection::new(com).ok()
}

fn rows(conn: &WMIConnection, query: &str) -> Vec<HashMap<String, Variant>> {
    conn.raw_query::<HashMap<String, Variant>>(query)
        .unwrap_or_default()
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
}
