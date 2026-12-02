use once_cell::sync::Lazy;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, Networks, RefreshKind, System};

use crate::models::system::{
    Availability, DiskInfo, NetworkInfo, NetworkInterfaceInfo, SystemInfo,
};

/// Keep the OS handles alive between samples. sysinfo computes some values from
/// deltas and its list refresh methods also let us notice hot-plugged devices.
struct CollectorState {
    system: System,
    disks: Disks,
    networks: Networks,
}

fn new_cpu_mem_system() -> System {
    let mut system = System::new_with_specifics(
        RefreshKind::new()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything()),
    );
    // sysinfo CPU usage is a delta between two refreshes. Keep the initial
    // probe separate so the first user-visible sample is meaningful.
    thread::sleep(Duration::from_millis(200));
    system.refresh_cpu_usage();
    system.refresh_memory();
    system
}

fn new_collector_state() -> CollectorState {
    CollectorState {
        system: new_cpu_mem_system(),
        disks: Disks::new_with_refreshed_list(),
        networks: Networks::new_with_refreshed_list(),
    }
}

/// Fast foreground path. It is deliberately separate from the recorder path
/// so CPU deltas keep their own sampling window.
static FAST: Lazy<Mutex<CollectorState>> = Lazy::new(|| Mutex::new(new_collector_state()));

/// Slow recorder/alert path. Do not share this System with FAST: the 30-second
/// recorder semantics depend on an uninterrupted CPU delta window.
static SLOW: Lazy<Mutex<CollectorState>> = Lazy::new(|| Mutex::new(new_collector_state()));

/// Compatibility path for callers that still pass their own System instance.
static COMPAT_DEVICES: Lazy<Mutex<(Disks, Networks)>> = Lazy::new(|| {
    Mutex::new((
        Disks::new_with_refreshed_list(),
        Networks::new_with_refreshed_list(),
    ))
});

/// 实时采样（前台目标间隔由前端协调器决定）。
pub fn sample_system() -> SystemInfo {
    let mut state = FAST.lock().unwrap_or_else(|e| e.into_inner());
    get_system_info_from_state(&mut state)
}

/// 低频采样（真实 30s 窗口，recorder 落盘 / 告警判定用）。
pub fn sample_system_slow() -> SystemInfo {
    let mut state = SLOW.lock().unwrap_or_else(|e| e.into_inner());
    get_system_info_from_state(&mut state)
}

/// Backwards-compatible helper for tests and older internal callers.
pub fn get_system_info(system: &mut System) -> SystemInfo {
    let mut devices = COMPAT_DEVICES.lock().unwrap_or_else(|e| e.into_inner());
    let (disks, networks) = &mut *devices;
    collect_system_info(system, disks, networks)
}

fn unix_epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn stable_disk_id(name: &str, mount_point: &str) -> String {
    format!("disk:{}:{}", name, mount_point)
}

fn stable_network_id(name: &str) -> String {
    format!("network:{}", name)
}

fn get_system_info_from_state(state: &mut CollectorState) -> SystemInfo {
    collect_system_info(&mut state.system, &mut state.disks, &mut state.networks)
}

fn collect_system_info(
    system: &mut System,
    disks_data: &mut Disks,
    networks: &mut Networks,
) -> SystemInfo {
    system.refresh_cpu_usage();
    system.refresh_memory();

    // Refresh the existing collections instead of allocating new enumerators.
    // refresh_list is intentional: adapters and mount points may appear or
    // disappear while OPX is running.
    disks_data.refresh_list();
    disks_data.refresh();
    networks.refresh_list();
    networks.refresh();

    let sampled_at = unix_epoch_millis();
    let cpu_usage = system.global_cpu_usage() as f64;
    let memory_used = system.used_memory();
    let memory_total = system.total_memory();
    let memory_usage = if memory_total > 0 {
        (memory_used as f64 / memory_total as f64) * 100.0
    } else {
        0.0
    };

    let cpu_model = system
        .cpus()
        .first()
        .map(|cpu| cpu.brand().trim().to_string())
        .unwrap_or_else(|| "Unknown".to_string());
    let cpu_count = system.cpus().len();
    let cpu_frequency_mhz = system.cpus().first().map(|cpu| cpu.frequency());

    let disks = disks_data
        .list()
        .iter()
        .map(|disk| {
            let name = disk.name().to_string_lossy().to_string();
            let mount_point = disk.mount_point().to_string_lossy().to_string();
            let file_system = disk.file_system().to_string_lossy().to_string();
            let total = disk.total_space();
            let available_space = disk.available_space().min(total);
            let used = total.saturating_sub(available_space);
            let usage = if total > 0 {
                (used as f64 / total as f64) * 100.0
            } else {
                0.0
            };
            DiskInfo {
                id: stable_disk_id(&name, &mount_point),
                name,
                mount_point,
                file_system,
                total,
                used,
                usage,
                availability: Availability::available(),
                read_bytes_per_sec: None,
                write_bytes_per_sec: None,
                io_availability: Availability::unavailable(
                    "Per-disk I/O counters are not exposed by sysinfo 0.31",
                ),
            }
        })
        .collect::<Vec<_>>();

    let mut bytes_sent = 0u64;
    let mut bytes_recv = 0u64;
    let interfaces = networks
        .iter()
        .map(|(name, network)| {
            let sent = network.total_transmitted();
            let recv = network.total_received();
            bytes_sent = bytes_sent.saturating_add(sent);
            bytes_recv = bytes_recv.saturating_add(recv);
            NetworkInterfaceInfo {
                id: stable_network_id(name),
                name: name.clone(),
                bytes_sent: sent,
                bytes_recv: recv,
                availability: Availability::available(),
            }
        })
        .collect::<Vec<_>>();
    let network_availability = if interfaces.is_empty() {
        Availability::unavailable("No network interfaces were reported by the OS")
    } else {
        Availability::available()
    };

    #[cfg(windows)]
    let (gpus, gpu_availability) = super::windows_gpu::sample_gpus();
    #[cfg(not(windows))]
    let (gpus, gpu_availability) = (
        Vec::<GpuInfo>::new(),
        Availability::unavailable("GPU telemetry is not implemented for this platform"),
    );

    let availability = Availability::available();
    SystemInfo {
        sampled_at,
        cpu_usage,
        memory_used,
        memory_total,
        memory_usage,
        cpu_model,
        cpu_count,
        cpu_frequency_mhz,
        disks,
        network: NetworkInfo {
            bytes_sent,
            bytes_recv,
            interfaces,
            availability: network_availability,
        },
        gpus,
        gpu_availability,
        availability,
        os_name: System::name().unwrap_or_else(|| "Unknown".to_string()),
        os_version: System::os_version().unwrap_or_else(|| "Unknown".to_string()),
        hostname: System::host_name().unwrap_or_else(|| "Unknown".to_string()),
        boot_time: System::boot_time(),
        specs: super::specs::collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_device_keys_include_kind_and_identity() {
        assert_eq!(stable_disk_id("C:", "C:\\"), "disk:C::C:\\");
        assert_eq!(stable_network_id("Ethernet"), "network:Ethernet");
    }

    #[test]
    fn counter_delta_rejects_reset_and_zero_duration() {
        assert_eq!(safe_rate(100, 200, 1_000), Some(100));
        assert_eq!(safe_rate(200, 100, 1_000), None);
        assert_eq!(safe_rate(100, 200, 0), None);
    }

    fn safe_rate(previous: u64, current: u64, elapsed_ms: u64) -> Option<u64> {
        if elapsed_ms == 0 || current < previous {
            return None;
        }
        Some(((current - previous) as u128 * 1_000 / elapsed_ms as u128) as u64)
    }
}
