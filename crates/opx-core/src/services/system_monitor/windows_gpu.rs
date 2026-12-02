//! Windows GPU telemetry via DXGI adapter identity and system-wide PDH counters.
use std::collections::HashMap;
use std::ptr;
use std::sync::{Mutex, OnceLock};

use crate::models::system::{Availability, GpuInfo};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE,
    DXGI_ERROR_NOT_FOUND,
};
use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_FMT_LARGE, PDH_MORE_DATA,
};

struct GpuCounters {
    query: isize,
    engine: isize,
    dedicated_memory: Option<isize>,
    shared_memory: Option<isize>,
}

impl GpuCounters {
    fn open() -> Result<Self, String> {
        let mut query = 0;
        let status = unsafe { PdhOpenQueryW(ptr::null(), 0, &mut query) };
        if status != 0 {
            return Err(format!("PDH query initialization failed ({status:#x})"));
        }

        let engine = match add_counter(query, r"\GPU Engine(*)\Utilization Percentage") {
            Ok(counter) => counter,
            Err(error) => {
                unsafe { PdhCloseQuery(query) };
                return Err(error);
            }
        };
        Ok(Self {
            query,
            engine,
            dedicated_memory: add_counter(query, r"\GPU Adapter Memory(*)\Dedicated Usage").ok(),
            shared_memory: add_counter(query, r"\GPU Adapter Memory(*)\Shared Usage").ok(),
        })
    }

    fn sample(
        &self,
    ) -> (
        Result<HashMap<String, f64>, String>,
        HashMap<String, f64>,
        HashMap<String, f64>,
    ) {
        let status = unsafe { PdhCollectQueryData(self.query) };
        if status != 0 {
            return (
                Err(format!("GPU counter sample failed ({status:#x})")),
                HashMap::new(),
                HashMap::new(),
            );
        }

        let engine_values = read_counter(self.engine, PDH_FMT_DOUBLE, true);
        let utilization = engine_values.and_then(aggregate_engines);
        let dedicated = self
            .dedicated_memory
            .and_then(|counter| read_counter(counter, PDH_FMT_LARGE, false).ok())
            .unwrap_or_default();
        let shared = self
            .shared_memory
            .and_then(|counter| read_counter(counter, PDH_FMT_LARGE, false).ok())
            .unwrap_or_default();
        (utilization, dedicated, shared)
    }
}

impl Drop for GpuCounters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

static GPU_COUNTERS: OnceLock<Mutex<Result<GpuCounters, String>>> = OnceLock::new();

fn add_counter(query: isize, path: &str) -> Result<isize, String> {
    let mut path: Vec<u16> = path.encode_utf16().collect();
    path.push(0);
    let mut counter = 0;
    let status = unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) };
    if status == 0 {
        Ok(counter)
    } else {
        Err(format!("GPU counter is unavailable ({status:#x})"))
    }
}

/// Read one PDH wildcard counter and map its instance names to values.
fn read_counter(
    counter: isize,
    format: u32,
    as_double: bool,
) -> Result<HashMap<String, f64>, String> {
    let mut bytes = 0u32;
    let mut count = 0u32;
    let status = unsafe {
        PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, ptr::null_mut())
    };
    if status != PDH_MORE_DATA || bytes == 0 || count == 0 {
        return Err("Windows has not reported GPU counter samples yet".into());
    }

    // PDH reports a byte length. MaybeUninit keeps the backing storage aligned
    // without claiming that padding bytes written by PDH are initialized u64s.
    let words = (bytes as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buffer = Vec::<std::mem::MaybeUninit<u64>>::with_capacity(words);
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
        return Err(format!(
            "GPU counter values could not be read ({status:#x})"
        ));
    }
    unsafe { buffer.set_len(words) };
    let items = unsafe {
        std::slice::from_raw_parts(
            buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
            count as usize,
        )
    };

    let mut values = HashMap::new();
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
        let instance =
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(item.szName, len) })
                .to_lowercase();
        let value = if as_double {
            unsafe { item.FmtValue.Anonymous.doubleValue }
        } else {
            unsafe { item.FmtValue.Anonymous.largeValue as f64 }
        };
        if value.is_finite() && value >= 0.0 {
            values.insert(instance, value);
        }
    }
    Ok(values)
}

fn adapter_luid(desc: &DXGI_ADAPTER_DESC1) -> String {
    format!(
        "{:08x}_{:08x}",
        desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
    )
}

fn luid_from_instance(instance: &str) -> Option<String> {
    let fields: Vec<&str> = instance.split('_').collect();
    let index = fields.iter().position(|part| *part == "luid")?;
    let high = fields.get(index + 1)?.trim_start_matches("0x");
    let low = fields.get(index + 2)?.trim_start_matches("0x");
    Some(format!(
        "{:08x}_{:08x}",
        u32::from_str_radix(high, 16).ok()?,
        u32::from_str_radix(low, 16).ok()?,
    ))
}

fn instance_field<'a>(fields: &[&'a str], key: &str) -> Option<&'a str> {
    fields
        .windows(2)
        .find_map(|pair| (pair[0] == key).then_some(pair[1]))
}

fn aggregate_engines(instances: HashMap<String, f64>) -> Result<HashMap<String, f64>, String> {
    // Task Manager reports the busiest engine: sum process instances for one
    // physical engine node, then take the maximum node per adapter.
    let mut by_engine: HashMap<(String, String), f64> = HashMap::new();
    for (instance, value) in instances {
        let Some(luid) = luid_from_instance(&instance) else {
            continue;
        };
        let fields: Vec<&str> = instance.split('_').collect();
        let Some(engine_type) = instance_field(&fields, "engtype") else {
            continue;
        };
        let physical = instance_field(&fields, "phys").unwrap_or("0");
        let engine = instance_field(&fields, "eng")
            .map(|index| format!("phys{physical}:eng{index}"))
            .unwrap_or_else(|| format!("phys{physical}:type:{engine_type}"));
        *by_engine.entry((luid, engine)).or_default() += value;
    }
    let mut by_adapter = HashMap::new();
    for ((luid, _), value) in by_engine {
        let usage = by_adapter.entry(luid).or_insert(0.0_f64);
        *usage = usage.max(value.min(100.0));
    }
    if by_adapter.is_empty() {
        Err("No matching Windows GPU engine samples are available yet".into())
    } else {
        Ok(by_adapter)
    }
}
fn aggregate_memory(instances: HashMap<String, f64>) -> HashMap<String, f64> {
    let mut by_adapter = HashMap::new();
    for (instance, value) in instances {
        if let Some(luid) = luid_from_instance(&instance) {
            *by_adapter.entry(luid).or_insert(0.0) += value;
        }
    }
    by_adapter
}

pub(super) fn sample_gpus() -> (Vec<GpuInfo>, Availability) {
    let factory = match unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
        Ok(factory) => factory,
        Err(error) => {
            return (
                Vec::new(),
                Availability::unavailable(format!("DXGI adapter enumeration failed: {error}")),
            )
        }
    };

    let counters = GPU_COUNTERS.get_or_init(|| Mutex::new(GpuCounters::open()));
    let (utilization, dedicated_memory, shared_memory, utilization_error) = {
        let guard = counters.lock().unwrap_or_else(|poison| poison.into_inner());
        match guard.as_ref() {
            Ok(counters) => {
                let (utilization, dedicated, shared) = counters.sample();
                (
                    utilization.as_ref().ok().cloned(),
                    aggregate_memory(dedicated),
                    aggregate_memory(shared),
                    utilization
                        .err()
                        .unwrap_or_else(|| "GPU utilization is unavailable".into()),
                )
            }
            Err(error) => (None, HashMap::new(), HashMap::new(), error.clone()),
        }
    };

    let mut gpus = Vec::new();
    let mut index = 0;
    loop {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(_) => break,
        };
        index += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }

        let id = adapter_luid(&desc);
        let dedicated_used = dedicated_memory.get(&id).copied();
        let shared_used = shared_memory.get(&id).copied();
        let (memory_used, memory_total) = if desc.DedicatedVideoMemory > 0
            && dedicated_used.unwrap_or(0.0) >= shared_used.unwrap_or(0.0)
        {
            (
                dedicated_used.map(|value| value as u64),
                Some(desc.DedicatedVideoMemory as u64),
            )
        } else if desc.SharedSystemMemory > 0 {
            (
                shared_used.map(|value| value as u64),
                Some(desc.SharedSystemMemory as u64),
            )
        } else {
            (
                dedicated_used.map(|value| value as u64),
                (desc.DedicatedVideoMemory > 0).then_some(desc.DedicatedVideoMemory as u64),
            )
        };
        let engine_usage = utilization
            .as_ref()
            .and_then(|samples| samples.get(&id))
            .copied();
        let memory_available = memory_used.is_some();
        gpus.push(GpuInfo {
            id,
            name: {
                let end = desc
                    .Description
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(desc.Description.len());
                String::from_utf16_lossy(&desc.Description[..end])
            },
            utilization_percent: engine_usage,
            memory_used,
            memory_total,
            temperature_celsius: None,
            power_watts: None,
            driver_version: None,
            dedicated_memory_used: dedicated_used.map(|value| value as u64),
            dedicated_memory_total: (desc.DedicatedVideoMemory > 0)
                .then_some(desc.DedicatedVideoMemory as u64),
            shared_memory_used: shared_used.map(|value| value as u64),
            shared_memory_total: (desc.SharedSystemMemory > 0)
                .then_some(desc.SharedSystemMemory as u64),
            driver_date: None,
            directx_version: None,
            power_source: None,
            engine_count: None,
            availability: if engine_usage.is_some() || memory_available {
                Availability::available()
            } else {
                Availability::unavailable(utilization_error.clone())
            },
        });
    }

    if gpus.is_empty() {
        return (
            gpus,
            Availability::unavailable(
                "Windows did not report a physical or integrated GPU adapter",
            ),
        );
    }
    (gpus, Availability::available())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luid_is_parsed_from_engine_and_memory_instances() {
        assert_eq!(
            luid_from_instance("pid_0_luid_0x00000000_0x0000d0e9_phys_0_engtype_3d"),
            Some("00000000_0000d0e9".into())
        );
    }

    #[test]
    fn same_type_engine_nodes_are_not_summed_together() {
        let samples = HashMap::from([
            (
                "pid_1_luid_0x00000000_0x00000001_phys_0_eng_0_engtype_3d".into(),
                20.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00000001_phys_0_eng_0_engtype_3d".into(),
                30.0,
            ),
            (
                "pid_1_luid_0x00000000_0x00000001_phys_0_eng_1_engtype_3d".into(),
                40.0,
            ),
            (
                "pid_1_luid_0x00000000_0x00000001_phys_0_eng_2_engtype_copy".into(),
                60.0,
            ),
        ]);
        assert_eq!(
            aggregate_engines(samples).unwrap().get("00000000_00000001"),
            Some(&60.0)
        );
    }
    #[test]
    fn engine_instances_sum_per_type_then_select_busiest_type() {
        let samples = HashMap::from([
            (
                "pid_1_luid_0x00000000_0x00000001_phys_0_engtype_3d".into(),
                20.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00000001_phys_0_engtype_3d".into(),
                30.0,
            ),
            (
                "pid_1_luid_0x00000000_0x00000001_phys_0_engtype_copy".into(),
                60.0,
            ),
        ]);
        assert_eq!(
            aggregate_engines(samples).unwrap().get("00000000_00000001"),
            Some(&60.0)
        );
    }
}
