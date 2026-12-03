//! Windows GPU static metadata: driver version/date from PnP and the highest
//! validated Direct3D API/feature level from DXGI. Collected once per process
//! because these values only change when the driver is updated.
use std::collections::HashMap;
use std::mem::size_of;
use std::ptr;
use std::sync::OnceLock;

use windows::core::GUID;
use windows::Wdk::Graphics::Direct3D::{
    D3DKMTQueryStatistics, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER,
};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CR_SUCCESS, DIGCF_PRESENT, GUID_DEVCLASS_DISPLAY, HDEVINFO,
    SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
};
use windows::Win32::Devices::Display::DEVPKEY_Device_AdapterLuid;
use windows::Win32::Devices::Properties::{
    DEVPROP_TYPE_BINARY, DEVPROP_TYPE_FILETIME, DEVPROP_TYPE_INT64, DEVPROP_TYPE_STRING,
    DEVPROP_TYPE_UINT64, DEVPKEY_Device_DriverDate, DEVPKEY_Device_DriverVersion, DEVPROPTYPE,
};
use windows::Win32::Foundation::{
    DEVPROPKEY, FILETIME, HMODULE, LUID, SYSTEMTIME,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_9_1, D3D_FEATURE_LEVEL_9_2, D3D_FEATURE_LEVEL_9_3,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_12_0, D3D_FEATURE_LEVEL_12_1,
    D3D_FEATURE_LEVEL_12_2, D3D_DRIVER_TYPE_UNKNOWN,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12Device};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4,
};
use windows::Win32::System::Time::FileTimeToSystemTime;

/// Native display-node LUID property used by DXGI diagnostic tools. Some
/// drivers expose this one, others expose `DEVPKEY_Device_AdapterLuid`.
const DISPLAY_ADAPTER_LUID: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x60b193cb_5276_4d0f_96fc_f173abad3ec6),
    pid: 2,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct DriverMetadata {
    pub(super) version: Option<String>,
    pub(super) date: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct GpuMetadata {
    drivers: HashMap<u64, DriverMetadata>,
    factory: Option<IDXGIFactory4>,
}

struct DeviceSet(HDEVINFO);

impl Drop for DeviceSet {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

static METADATA: OnceLock<GpuMetadata> = OnceLock::new();

pub(super) fn metadata() -> &'static GpuMetadata {
    METADATA.get_or_init(GpuMetadata::new)
}

impl GpuMetadata {
    fn new() -> Self {
        Self {
            drivers: drivers(),
            factory: unsafe { CreateDXGIFactory1::<IDXGIFactory4>() }.ok(),
        }
    }

    pub(super) fn driver(&self, luid: LUID) -> DriverMetadata {
        self.drivers.get(&luid_bits(luid)).cloned().unwrap_or_default()
    }

    /// Highest Direct3D API that can actually be created on this adapter,
    /// with the hardware feature level that succeeded.
    pub(super) fn directx_version(&self, luid: LUID) -> Option<String> {
        let adapter: IDXGIAdapter = unsafe { self.factory.as_ref()?.EnumAdapterByLuid(luid) }.ok()?;

        for level in [
            D3D_FEATURE_LEVEL_12_2,
            D3D_FEATURE_LEVEL_12_1,
            D3D_FEATURE_LEVEL_12_0,
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
        ] {
            // A null output only tests capability; no device is retained.
            if unsafe { D3D12CreateDevice::<_, ID3D12Device>(&adapter, level, ptr::null_mut()) }
                .is_ok()
            {
                return format_capability(12, level);
            }
        }

        let levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
            D3D_FEATURE_LEVEL_9_3,
            D3D_FEATURE_LEVEL_9_2,
            D3D_FEATURE_LEVEL_9_1,
        ];
        let mut level = D3D_FEATURE_LEVEL::default();
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&levels),
                D3D11_SDK_VERSION,
                None,
                Some(&mut level),
                None,
            )
        }
        .ok()?;
        format_capability(11, level)
    }
}

/// Number of GPU engine nodes exposed by the WDDM adapter. This is the same
/// count Argus shows as "引擎"; it comes from the kernel adapter statistics,
/// not from an inferred extrapolation.
pub(super) fn engine_count(luid: LUID) -> Option<u32> {
    let mut query = D3DKMT_QUERYSTATISTICS::default();
    query.Type = D3DKMT_QUERYSTATISTICS_ADAPTER;
    query.AdapterLuid = luid;
    let status = unsafe { D3DKMTQueryStatistics(&query) };
    if status.0 < 0 {
        return None;
    }
    let nodes = unsafe { query.QueryResult.AdapterInformation }.NodeCount;
    (nodes > 0).then_some(nodes)
}

pub(super) fn luid(high: i32, low: u32) -> LUID {
    LUID {
        HighPart: high,
        LowPart: low,
    }
}

pub(super) fn luid_bits(luid: LUID) -> u64 {
    (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart)
}

fn drivers() -> HashMap<u64, DriverMetadata> {
    let mut drivers = HashMap::new();
    let set = unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVCLASS_DISPLAY),
            None::<&windows::core::PCWSTR>,
            None,
            DIGCF_PRESENT,
        )
    };
    let Ok(set) = set else {
        return drivers;
    };
    let set = DeviceSet(set);

    for index in 0..256 {
        let mut device = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut device) }.is_err() {
            break;
        }
        let Some(id) = [&DISPLAY_ADAPTER_LUID, &DEVPKEY_Device_AdapterLuid]
            .into_iter()
            .find_map(|key| property(device.DevInst, key))
            .and_then(|(kind, bytes)| adapter_luid(kind, &bytes))
        else {
            continue;
        };
        let version = property(device.DevInst, &DEVPKEY_Device_DriverVersion)
            .filter(|(kind, _)| *kind == DEVPROP_TYPE_STRING)
            .and_then(|(_, bytes)| decode_string(&bytes));
        let date = property(device.DevInst, &DEVPKEY_Device_DriverDate)
            .filter(|(kind, _)| *kind == DEVPROP_TYPE_FILETIME)
            .and_then(|(_, bytes)| decode_driver_date(&bytes));
        drivers.entry(id).or_insert(DriverMetadata { version, date });
    }
    drivers
}

fn property(node: u32, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut bytes = vec![0u8; 4096];
    let mut size = bytes.len() as u32;
    let mut kind = DEVPROPTYPE::default();
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            key,
            &mut kind,
            Some(bytes.as_mut_ptr()),
            &mut size,
            0,
        )
    };
    if status != CR_SUCCESS || size as usize > bytes.len() {
        return None;
    }
    bytes.truncate(size as usize);
    Some((kind, bytes))
}

fn adapter_luid(kind: DEVPROPTYPE, bytes: &[u8]) -> Option<u64> {
    if !matches!(
        kind,
        DEVPROP_TYPE_BINARY | DEVPROP_TYPE_INT64 | DEVPROP_TYPE_UINT64
    ) {
        return None;
    }
    let value = u64::from_le_bytes(bytes.try_into().ok()?);
    (value != 0).then_some(value)
}

fn decode_string(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 || bytes.len() % 2 != 0 {
        return None;
    }
    let words = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    let end = words.iter().position(|word| *word == 0).unwrap_or(words.len());
    let value = String::from_utf16(&words[..end]).ok()?.trim().to_owned();
    (!value.is_empty()).then_some(value)
}

fn decode_driver_date(bytes: &[u8]) -> Option<String> {
    let ticks = u64::from_le_bytes(bytes.try_into().ok()?);
    if ticks == 0 || ticks == u64::MAX {
        return None;
    }
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut date = SYSTEMTIME::default();
    // Driver INF dates are calendar dates in UTC, never shifted to local time.
    unsafe { FileTimeToSystemTime(&filetime, &mut date) }.ok()?;
    Some(format!(
        "{:04}-{:02}-{:02}",
        date.wYear, date.wMonth, date.wDay
    ))
}

fn feature_level_label(level: D3D_FEATURE_LEVEL) -> Option<&'static str> {
    match level {
        D3D_FEATURE_LEVEL_12_2 => Some("12.2"),
        D3D_FEATURE_LEVEL_12_1 => Some("12.1"),
        D3D_FEATURE_LEVEL_12_0 => Some("12.0"),
        D3D_FEATURE_LEVEL_11_1 => Some("11.1"),
        D3D_FEATURE_LEVEL_11_0 => Some("11.0"),
        D3D_FEATURE_LEVEL_10_1 => Some("10.1"),
        D3D_FEATURE_LEVEL_10_0 => Some("10.0"),
        D3D_FEATURE_LEVEL_9_3 => Some("9.3"),
        D3D_FEATURE_LEVEL_9_2 => Some("9.2"),
        D3D_FEATURE_LEVEL_9_1 => Some("9.1"),
        _ => None,
    }
}

fn format_capability(version: u8, level: D3D_FEATURE_LEVEL) -> Option<String> {
    Some(format!(
        "{version} (FL {})",
        feature_level_label(level)?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    // 仅测试用到：DXGI 探测的泛型参数类型（生产路径直接用 IDXGIFactory4）。
    use windows::Win32::Graphics::Dxgi::IDXGIFactory1;

    #[test]
    fn driver_properties_are_decoded_without_inventing_values() {
        let encoded = "32.0.15.9999\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(decode_string(&encoded).as_deref(), Some("32.0.15.9999"));
        // A buffer without a NUL terminator still decodes to the full string:
        // the decoder falls back to the whole word slice when no NUL is found.
        assert_eq!(
            decode_string(&encoded[..encoded.len() - 2]).as_deref(),
            Some("32.0.15.9999")
        );
        // What matters for "without inventing values": an embedded NUL cuts
        // the value, and trailing bytes from the fixed-width slot never leak.
        let padded = "32.0.15.9999\0garbage\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(decode_string(&padded).as_deref(), Some("32.0.15.9999"));
        assert_eq!(
            decode_driver_date(&116444736000000000u64.to_le_bytes()).as_deref(),
            Some("1970-01-01")
        );
        assert_eq!(decode_driver_date(&[0; 8]), None);
    }

    #[test]
    fn adapter_luid_accepts_only_native_integer_or_binary_properties() {
        let bits = 0x0000_0001_0000_00aau64;
        assert_eq!(
            adapter_luid(DEVPROP_TYPE_UINT64, &bits.to_le_bytes()),
            Some(bits)
        );
        assert_eq!(adapter_luid(DEVPROP_TYPE_STRING, &bits.to_le_bytes()), None);
    }

    #[test]
    fn directx_capability_keeps_api_and_feature_level_distinct() {
        assert_eq!(
            format_capability(12, D3D_FEATURE_LEVEL_12_1).as_deref(),
            Some("12 (FL 12.1)")
        );
        assert_eq!(
            format_capability(12, D3D_FEATURE_LEVEL(0)),
            None
        );
    }

    #[test]
    fn windows_gpu_metadata_collection_does_not_panic() {
        let metadata = metadata();
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return;
        };
        let mut index = 0;
        loop {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            index += 1;
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let luid = luid(desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart);
            let _ = metadata.driver(luid);
            let _ = metadata.directx_version(luid);
            let _ = engine_count(luid);
        }
    }
}
