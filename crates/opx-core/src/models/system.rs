use serde::{Deserialize, Serialize};

/// Availability is explicit so consumers can distinguish a supported zero from
/// a metric that the current platform/API cannot provide.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Availability {
    pub state: String,
    #[serde(default)]
    pub reason: Option<String>,
}

impl Availability {
    pub fn available() -> Self {
        Self {
            state: "available".to_string(),
            reason: None,
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            state: "unavailable".to_string(),
            reason: Some(reason.into()),
        }
    }
}

impl Default for Availability {
    fn default() -> Self {
        Self::unavailable("Metric availability was not reported")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemInfo {
    /// Unix epoch milliseconds for the actual OS sample.
    #[serde(default)]
    pub sampled_at: u64,    pub cpu_usage: f64,
    pub memory_used: u64,
    pub memory_total: u64,
    pub memory_usage: f64,
    #[serde(default)]
    pub cpu_model: String,
    #[serde(default)]
    pub cpu_count: usize,
    #[serde(default)]
    pub cpu_frequency_mhz: Option<u64>,
    pub disks: Vec<DiskInfo>,
    pub network: NetworkInfo,
    #[serde(default)]
    pub gpus: Vec<GpuInfo>,
    #[serde(default)]
    pub gpu_availability: Availability,
    #[serde(default)]
    pub availability: Availability,
    pub os_name: String,
    pub os_version: String,
    pub hostname: String,
    pub boot_time: u64,
    /// 硬件规格（Argus 性能页那一组字段）。按平台可能大面积留空。
    #[serde(default)]
    pub specs: SystemSpecs,
}

/// CPU 规格：平台相关的静态信息 + 每秒可采的动态计数。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CpuSpec {
    #[serde(default)]
    pub temperature_celsius: Option<f64>,
    /// 基准（额定）主频，不是当前主频。
    #[serde(default)]
    pub base_frequency_mhz: Option<u64>,
    #[serde(default)]
    pub socket: Option<String>,
    /// 物理核数；`SystemInfo::cpu_count` 是逻辑处理器数。
    #[serde(default)]
    pub physical_cores: Option<u32>,
    #[serde(default)]
    pub virtualization: Option<bool>,
    #[serde(default)]
    pub l1_cache_kb: Option<u64>,
    #[serde(default)]
    pub l2_cache_kb: Option<u64>,
    #[serde(default)]
    pub l3_cache_kb: Option<u64>,
    #[serde(default)]
    pub processes: Option<u32>,
    #[serde(default)]
    pub threads: Option<u32>,
    /// Windows 专有概念，其他平台恒为 None。
    #[serde(default)]
    pub handles: Option<u64>,
    #[serde(default)]
    pub power_watts: Option<f64>,
}

/// 内存规格与构成。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemorySpec {
    /// 真正「可用」的内存（Linux 为 MemAvailable，Windows 为 FreePhysicalMemory）。
    #[serde(default)]
    pub available: Option<u64>,
    #[serde(default)]
    pub committed_used: Option<u64>,
    #[serde(default)]
    pub committed_total: Option<u64>,
    #[serde(default)]
    pub speed_mts: Option<u32>,
    #[serde(default)]
    pub slots_used: Option<u32>,
    #[serde(default)]
    pub slots_total: Option<u32>,
    #[serde(default)]
    pub form_factor: Option<String>,
    /// DDR3 / DDR4 / DDR5 …
    #[serde(default)]
    pub memory_type: Option<String>,
    #[serde(default)]
    pub hardware_reserved: Option<u64>,
    #[serde(default)]
    pub cached: Option<u64>,
    /// Windows 专有概念，其他平台恒为 None。
    #[serde(default)]
    pub paged_pool: Option<u64>,
    #[serde(default)]
    pub non_paged_pool: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SystemSpecs {
    #[serde(default)]
    pub cpu: CpuSpec,
    #[serde(default)]
    pub memory: MemorySpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    /// Stable across list reordering and safe to use as a UI key.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub mount_point: String,
    #[serde(default)]
    pub file_system: String,
    pub total: u64,
    pub used: u64,
    pub usage: f64,
    #[serde(default)]
    pub availability: Availability,
    /// sysinfo 0.31 exposes capacity but not per-disk I/O counters.
    #[serde(default)]
    pub read_bytes_per_sec: Option<u64>,
    #[serde(default)]
    pub write_bytes_per_sec: Option<u64>,
    #[serde(default)]
    pub io_availability: Availability,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInfo {
    /// Compatibility aggregate retained for existing dashboard consumers.
    pub bytes_sent: u64,
    pub bytes_recv: u64,
    #[serde(default)]
    pub interfaces: Vec<NetworkInterfaceInfo>,
    #[serde(default)]
    pub availability: Availability,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInterfaceInfo {
    /// Stable within the host; it is not the display label alone.
    pub id: String,
    pub name: String,
    pub bytes_sent: u64,
    pub bytes_recv: u64,
    /// Link speed in bits per second (max of receive/transmit on Windows).
    #[serde(default)]
    pub link_speed_bps: Option<u64>,
    #[serde(default)]
    pub ipv4: Vec<String>,
    #[serde(default)]
    pub ipv6: Vec<String>,
    /// MAC address in uppercase hyphenated form, e.g. `00-11-22-33-44-55`.
    #[serde(default)]
    pub mac_address: Option<String>,
    /// User-facing connection kind, e.g. `以太网` / `Wi-Fi`.
    #[serde(default)]
    pub connection_type: Option<String>,
    #[serde(default)]
    pub availability: Availability,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub utilization_percent: Option<f64>,
    #[serde(default)]
    pub memory_used: Option<u64>,
    #[serde(default)]
    pub memory_total: Option<u64>,
    #[serde(default)]
    pub temperature_celsius: Option<f64>,
    #[serde(default)]
    pub power_watts: Option<f64>,
    #[serde(default)]
    pub driver_version: Option<String>,
    /// 专用（独显）显存占用与容量。
    #[serde(default)]
    pub dedicated_memory_used: Option<u64>,
    #[serde(default)]
    pub dedicated_memory_total: Option<u64>,
    /// 共享（系统内存）显存占用与容量。
    #[serde(default)]
    pub shared_memory_used: Option<u64>,
    #[serde(default)]
    pub shared_memory_total: Option<u64>,
    #[serde(default)]
    pub driver_date: Option<String>,
    #[serde(default)]
    pub directx_version: Option<String>,
    #[serde(default)]
    pub power_source: Option<String>,
    /// 该适配器暴露的引擎节点数（Argus 的「引擎」）。
    #[serde(default)]
    pub engine_count: Option<u32>,
    #[serde(default)]
    pub availability: Availability,
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_system_json_remains_readable() {
        let json = r#"{
            "cpu_usage": 12.5,
            "memory_used": 100,
            "memory_total": 200,
            "memory_usage": 50,
            "disks": [{"mount_point":"C:\\\\","total":1000,"used":400,"usage":40}],
            "network": {"bytes_sent": 10, "bytes_recv": 20},
            "os_name":"Windows","os_version":"11","hostname":"host","boot_time":1
        }"#;
        let info: SystemInfo = serde_json::from_str(json).expect("legacy system JSON must load");
        assert_eq!(info.network.bytes_recv, 20);
        assert!(info.network.interfaces.is_empty());
        assert_eq!(info.sampled_at, 0);
        assert_eq!(info.disks[0].id, "");
    }
}
