//! Linux 采集：全部走 procfs / sysfs，不需要额外依赖，也不需要 root。
//!
//! 需要 root 才能读的东西（SMBIOS：内存插槽、外形规格、DDR 类型、颗粒速度）一律留空，
//! 按项目约定「不提权、显示不可用」，不在采集层偷偷降级成估算值。

use std::fs;
use std::path::Path;

use crate::models::system::SystemSpecs;

pub(super) fn collect(specs: &mut SystemSpecs) {
    let cpuinfo = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();

    collect_cpu(&cpuinfo, specs);
    collect_memory(&meminfo, specs);
}

fn collect_cpu(cpuinfo: &str, specs: &mut SystemSpecs) {
    let cpu = &mut specs.cpu;

    cpu.virtualization = if cpuinfo.contains(" vmx") || cpuinfo.contains(" svm") {
        Some(true)
    } else if cpuinfo.is_empty() {
        None
    } else {
        Some(false)
    };

    // 物理核：每个 package 的 "cpu cores" × socket（"physical id" 去重）数。
    let cores_per_socket = cpuinfo
        .lines()
        .find_map(|line| cpuinfo_value(line, "cpu cores"))
        .and_then(|v| v.parse::<u32>().ok());
    let mut sockets: Vec<&str> = cpuinfo
        .lines()
        .filter_map(|line| cpuinfo_value(line, "physical id"))
        .collect();
    sockets.sort_unstable();
    sockets.dedup();
    let socket_count = sockets.len().max(1) as u32;
    if let Some(cores) = cores_per_socket {
        cpu.physical_cores = Some(cores.saturating_mul(socket_count));
    }

    // 基准主频：内核 5.15+ 的 cpufreq 直接给出 base_frequency（kHz）。
    if let Some(khz) = read_trim("/sys/devices/system/cpu/cpu0/cpufreq/base_frequency")
        .and_then(|v| v.parse::<u64>().ok())
    {
        cpu.base_frequency_mhz = Some(khz / 1000);
    }

    let (l1, l2, l3) = read_caches();
    cpu.l1_cache_kb = l1;
    cpu.l2_cache_kb = l2;
    cpu.l3_cache_kb = l3;

    cpu.temperature_celsius = read_cpu_temperature();
    cpu.processes = count_processes();
    cpu.threads = read_threads();
    // handles / power_watts 在 Linux 上没有等价且免提权的口径，保持 None。
}

fn collect_memory(meminfo: &str, specs: &mut SystemSpecs) {
    let mem = &mut specs.memory;

    mem.available = meminfo_kb(meminfo, "MemAvailable");
    mem.cached = {
        let cached = meminfo_kb(meminfo, "Cached");
        let reclaimable = meminfo_kb(meminfo, "SReclaimable");
        match (cached, reclaimable) {
            (Some(c), Some(r)) => Some(c.saturating_add(r)),
            (Some(c), None) => Some(c),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        }
    };
    mem.committed_used = meminfo_kb(meminfo, "Committed_AS");
    mem.committed_total = meminfo_kb(meminfo, "CommitLimit");
    // 分页池 / 非分页池是 Windows 专有概念。
}

/// 读取某个 CPU 的缓存层级；返回 (L1, L2, L3) 的 KB 合计。
/// L1 通常拆成 data / instruction 两个 index，按层级求和。
fn read_caches() -> (Option<u64>, Option<u64>, Option<u64>) {
    let base = Path::new("/sys/devices/system/cpu/cpu0/cache");
    let Ok(entries) = fs::read_dir(base) else {
        return (None, None, None);
    };
    let mut totals: [u64; 4] = [0; 4];
    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(level) = read_trim(&dir.join("level")).and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        let Some(size) = read_trim(&dir.join("size")).and_then(|v| parse_cache_size_kb(&v)) else {
            continue;
        };
        if (1..=3).contains(&level) {
            totals[level as usize] = totals[level as usize].saturating_add(size);
        }
    }
    (
        (totals[1] > 0).then_some(totals[1]),
        (totals[2] > 0).then_some(totals[2]),
        (totals[3] > 0).then_some(totals[3]),
    )
}

/// `size` 形如 `384K` / `1536K` / `2M`。
fn parse_cache_size_kb(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let (digits, multiplier) = match raw.chars().last()? {
        'K' | 'k' => (&raw[..raw.len() - 1], 1u64),
        'M' | 'm' => (&raw[..raw.len() - 1], 1024u64),
        _ => (raw, 1u64),
    };
    digits.trim().parse::<u64>().ok().map(|v| v.saturating_mul(multiplier))
}

fn read_cpu_temperature() -> Option<f64> {
    let entries = fs::read_dir("/sys/class/thermal").ok()?;
    let mut best: Option<(u8, f64)> = None;
    for entry in entries.flatten() {
        let dir = entry.path();
        let name = dir.file_name()?.to_string_lossy().to_string();
        if !name.starts_with("thermal_zone") {
            continue;
        }
        let kind = read_trim(&dir.join("type")).unwrap_or_default().to_lowercase();
        // 只信 CPU 相关的 thermal zone，避免把主板/硬盘温度当成 CPU。
        let priority = if kind.contains("x86_pkg_temp") {
            3
        } else if kind.contains("cpu") {
            2
        } else if kind.contains("soc") || kind.contains("acpitz") {
            1
        } else {
            continue;
        };
        let Some(raw) = read_trim(&dir.join("temp")).and_then(|v| v.parse::<f64>().ok()) else {
            continue;
        };
        let celsius = raw / 1000.0;
        if best.is_none_or(|(p, _)| priority > p) {
            best = Some((priority, celsius));
        }
    }
    best.map(|(_, value)| value)
}

fn count_processes() -> Option<u32> {
    let entries = fs::read_dir("/proc").ok()?;
    let count = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .chars()
                .all(|c| c.is_ascii_digit())
        })
        .count();
    (count > 0).then_some(count as u32)
}

/// `/proc/loadavg` 最后一个字段形如 `3/1234`，其中 1234 是总线程数。
fn read_threads() -> Option<u32> {
    let raw = read_trim("/proc/loadavg")?;
    let last = raw.split_whitespace().last()?;
    let total = last.split('/').nth(1)?;
    total.parse::<u32>().ok()
}

fn meminfo_kb(meminfo: &str, key: &str) -> Option<u64> {
    let value = meminfo
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':')?.trim().split_whitespace().next())?;
    value.parse::<u64>().ok().map(super::kb_to_bytes)
}

fn cpuinfo_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (name, value) = line.split_once(':')?;
    (name.trim() == key).then(|| value.trim())
}

fn read_trim(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|v| v.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CPUINFO: &str = "processor\t: 0\nphysical id\t: 0\ncpu cores\t: 6\n\n\
processor\t: 1\nphysical id\t: 0\ncpu cores\t: 6\n";

    #[test]
    fn physical_cores_multiplies_sockets() {
        let mut specs = SystemSpecs::default();
        collect_cpu(CPUINFO, &mut specs);
        assert_eq!(specs.cpu.physical_cores, Some(6));
        assert_eq!(specs.cpu.virtualization, Some(false));
    }

    #[test]
    fn virtualization_flag_is_detected() {
        let mut specs = SystemSpecs::default();
        collect_cpu("processor\t: 0\nflags\t\t: fpu vmx sse\n", &mut specs);
        assert_eq!(specs.cpu.virtualization, Some(true));
    }

    #[test]
    fn cache_size_units_are_kb() {
        assert_eq!(parse_cache_size_kb("384K"), Some(384));
        assert_eq!(parse_cache_size_kb("2M"), Some(2048));
        assert_eq!(parse_cache_size_kb("1536K\n"), Some(1536));
        assert_eq!(parse_cache_size_kb(""), None);
    }

    #[test]
    fn meminfo_values_become_bytes() {
        let meminfo = "MemTotal:       31925564 kB\nMemAvailable:   16000000 kB\n\
Cached:          8000000 kB\nSReclaimable:    500000 kB\n\
Committed_AS:   17000000 kB\nCommitLimit:    35000000 kB\n";
        let mut specs = SystemSpecs::default();
        collect_memory(meminfo, &mut specs);
        assert_eq!(specs.memory.available, Some(16_000_000 * 1024));
        assert_eq!(specs.memory.cached, Some(8_500_000 * 1024));
        assert_eq!(specs.memory.committed_used, Some(17_000_000 * 1024));
        // 分页池是 Windows 概念，Linux 必须留空而不是 0。
        assert_eq!(specs.memory.paged_pool, None);
    }

    #[test]
    fn missing_meminfo_key_stays_none() {
        let mut specs = SystemSpecs::default();
        collect_memory("MemTotal: 1024 kB\n", &mut specs);
        assert_eq!(specs.memory.available, None);
        assert_eq!(specs.memory.cached, None);
    }
}
