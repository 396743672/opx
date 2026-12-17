//! Windows-only per-interface metadata: link speed, MAC, addresses and
//! connection type. Byte counters stay owned by sysinfo in `info.rs`.
use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::models::system::NetworkInterfaceInfo;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    GetAdaptersAddresses, GetIfTable2, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, MediaConnectStateDisconnected};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC};

const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_WIFI: u32 = 71;
const IF_TYPE_LOOPBACK: u32 = 24;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const ADDRESS_REFRESH: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default)]
struct InterfaceMetadata {
    link_speed_bps: Option<u64>,
    ipv4: Vec<String>,
    ipv6: Vec<String>,
    mac_address: Option<String>,
    connection_type: Option<String>,
}

static CACHE: OnceLock<Mutex<(Instant, HashMap<String, InterfaceMetadata>)>> = OnceLock::new();

pub(super) fn apply_metadata(interfaces: &mut [NetworkInterfaceInfo]) {
    let cache = CACHE.get_or_init(|| Mutex::new((Instant::now() - ADDRESS_REFRESH, HashMap::new())));
    let metadata = {
        let mut guard = cache.lock().unwrap_or_else(|poison| poison.into_inner());
        if guard.0.elapsed() >= ADDRESS_REFRESH {
            guard.1 = collect();
            guard.0 = Instant::now();
        }
        guard.1.clone()
    };

    for interface in interfaces {
        let Some(found) = metadata
            .get(&interface.name)
            .or_else(|| metadata.get(&interface.name.to_lowercase()))
        else {
            append_reason(interface, "Windows 未上报该接口的链路层元数据");
            continue;
        };
        interface.link_speed_bps = found.link_speed_bps;
        interface.ipv4 = found.ipv4.clone();
        interface.ipv6 = found.ipv6.clone();
        interface.mac_address = found.mac_address.clone();
        interface.connection_type = found.connection_type.clone();

        let mut missing = Vec::new();
        if interface.link_speed_bps.is_none() {
            missing.push("链路速度未上报");
        }
        if interface.mac_address.is_none() {
            missing.push("MAC 地址未上报");
        }
        if interface.ipv4.is_empty() && interface.ipv6.is_empty() {
            missing.push("IP 地址未上报");
        }
        if interface.connection_type.is_none() {
            missing.push("连接类型未上报");
        }
        if !missing.is_empty() {
            append_reason(interface, &missing.join("；"));
        }
    }
}

fn append_reason(interface: &mut NetworkInterfaceInfo, reason: &str) {
    match interface.availability.reason.as_mut() {
        Some(existing) => {
            existing.push_str("；");
            existing.push_str(reason);
        }
        None => interface.availability.reason = Some(reason.to_string()),
    }
}

fn collect() -> HashMap<String, InterfaceMetadata> {
    let mut result = HashMap::new();
    let addresses = adapter_addresses();

    let mut table: *mut MIB_IF_TABLE2 = ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
        return result;
    }
    let rows = unsafe {
        std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
    };
    for row in rows {
        if !wanted(row) {
            continue;
        }
        let name = wide(&row.Alias);
        if name.is_empty() {
            continue;
        }
        let luid = unsafe { row.InterfaceLuid.Value };
        let (ipv4, ipv6) = addresses.get(&luid).cloned().unwrap_or_default();
        let metadata = InterfaceMetadata {
            link_speed_bps: nonzero(row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed)),
            ipv4,
            ipv6,
            mac_address: format_mac(row),
            connection_type: connection_type(row),
        };
        result.entry(name).or_insert(metadata);
    }
    unsafe { FreeMibTable(table.cast()) };
    result
}

fn wanted(row: &MIB_IF_ROW2) -> bool {
    let flags = row.InterfaceAndOperStatusFlags._bitfield;
    if flags & 0x02 != 0 || row.Type == IF_TYPE_LOOPBACK {
        return false;
    }
    if row.OperStatus != IfOperStatusUp || row.MediaConnectState == MediaConnectStateDisconnected {
        return false;
    }
    let hardware = flags & 0x01 != 0;
    hardware || row.InOctets + row.OutOctets > 0
}

fn nonzero(value: u64) -> Option<u64> {
    (value > 0).then_some(value)
}

fn format_mac(row: &MIB_IF_ROW2) -> Option<String> {
    let len = (row.PhysicalAddressLength as usize).min(row.PhysicalAddress.len());
    if len != 6 {
        return None;
    }
    Some(
        row.PhysicalAddress[..len]
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join("-"),
    )
}

fn connection_type(row: &MIB_IF_ROW2) -> Option<String> {
    match row.Type {
        IF_TYPE_ETHERNET => Some("以太网".to_string()),
        IF_TYPE_WIFI => Some("Wi-Fi".to_string()),
        _ => None,
    }
}

fn wide(value: &[u16]) -> String {
    let end = value.iter().position(|unit| *unit == 0).unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

fn adapter_addresses() -> HashMap<u64, (Vec<String>, Vec<String>)> {
    let mut result = HashMap::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    // IP_ADAPTER_ADDRESSES_LH needs pointer/u64 alignment; u64 backing storage
    // keeps every field naturally aligned without an extra dependency.
    let mut buffer = vec![0u64; (size as usize).div_ceil(std::mem::size_of::<u64>())];
    let mut completed = false;
    for _ in 0..3 {
        let status = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                flags,
                None,
                Some(buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()),
                &mut size,
            )
        };
        match status {
            0 => {
                completed = true;
                break;
            }
            ERROR_BUFFER_OVERFLOW => {
                buffer.resize(size as usize / std::mem::size_of::<u64>() + 1, 0);
            }
            _ => return result,
        }
    }
    if !completed {
        return result;
    }

    let mut current = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    for _ in 0..256 {
        if current.is_null() {
            break;
        }
        let adapter = unsafe { &*current };
        let (mut ipv4, mut ipv6) = (Vec::new(), Vec::new());
        let mut unicast = adapter.FirstUnicastAddress;
        for _ in 0..256 {
            if unicast.is_null() {
                break;
            }
            let entry = unsafe { &*unicast };
            let address = entry.Address;
            if !address.lpSockaddr.is_null() && address.iSockaddrLength >= 8 {
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        address.lpSockaddr.cast::<u8>(),
                        address.iSockaddrLength as usize,
                    )
                };
                let family = u16::from_le_bytes([bytes[0], bytes[1]]);
                if family == AF_INET.0 && bytes.len() >= 8 {
                    ipv4.push(Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7]).to_string());
                } else if family == AF_INET6.0 && bytes.len() >= 24 {
                    let mut octets = [0u8; 16];
                    octets.copy_from_slice(&bytes[8..24]);
                    let ip = Ipv6Addr::from(octets);
                    // Link-local addresses are noise for most users.
                    if !ip.is_unicast_link_local() {
                        ipv6.push(ip.to_string());
                    }
                }
            }
            unicast = entry.Next;
        }
        result.insert(unsafe { adapter.Luid.Value }, (ipv4, ipv6));
        current = adapter.Next;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    // 仅测试用到：构造 NetworkInterfaceInfo 时需要该枚举。
    use crate::models::system::Availability;

    #[test]
    fn mac_requires_exactly_six_bytes() {
        let mut row = MIB_IF_ROW2::default();
        row.PhysicalAddressLength = 6;
        row.PhysicalAddress[..6].copy_from_slice(&[0x00, 0x11, 0x22, 0x33, 0x44, 0xAA]);
        assert_eq!(format_mac(&row).as_deref(), Some("00-11-22-33-44-AA"));
        row.PhysicalAddressLength = 8;
        assert_eq!(format_mac(&row), None);
    }

    #[test]
    fn only_known_windows_interface_types_are_named() {
        let mut row = MIB_IF_ROW2::default();
        row.Type = IF_TYPE_ETHERNET;
        assert_eq!(connection_type(&row).as_deref(), Some("以太网"));
        row.Type = IF_TYPE_WIFI;
        assert_eq!(connection_type(&row).as_deref(), Some("Wi-Fi"));
        row.Type = 999;
        assert_eq!(connection_type(&row), None);
    }

    #[test]
    fn windows_network_metadata_collection_does_not_panic() {
        let mut interfaces = vec![NetworkInterfaceInfo {
            id: "network:test".into(),
            name: "__opx_missing_interface__".into(),
            bytes_sent: 0,
            bytes_recv: 0,
            link_speed_bps: None,
            ipv4: Vec::new(),
            ipv6: Vec::new(),
            mac_address: None,
            connection_type: None,
            availability: Availability::available(),
        }];
        apply_metadata(&mut interfaces);
        assert!(interfaces[0].availability.reason.is_some());
    }
}
