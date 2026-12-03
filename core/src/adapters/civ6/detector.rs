use std::collections::HashMap;

pub const CIV6_DISCOVERY_PORT: u16 = 62900;
pub const CIV6_SESSION_PORT: u16 = 62056;
pub const CIV6_DISCOVERY_PAYLOAD: [u8; 4] = [0x8d, 0xe8, 0xfc, 0x70];
#[allow(dead_code)]
pub const WINDOWS_DYNAMIC_PORT_MIN: u16 = 49152;
#[allow(dead_code)]
pub const WINDOWS_DYNAMIC_PORT_MAX: u16 = 65535;
#[allow(dead_code)]
pub const CIV6_PROCESS_NAMES: &[&str] = &["civilizationvi_dx12.exe", "civilizationvi.exe"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpEndpoint {
    pub local_addr: String,
    pub local_port: u16,
    pub pid: u32,
    pub process_name: String,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct Civ6LocalInspection {
    pub running: bool,
    pub processes: HashMap<u32, String>,
    pub has_discovery_port: bool,
    pub discovery_bind_addr: String,
    pub has_session_port: bool,
    pub session_bind_addr: String,
    pub candidates: HashMap<(u32, u16), UdpEndpoint>,
}

/// Returns true if a UDP endpoint owned by Civ VI looks like a freshly opened LAN discovery port.
#[allow(dead_code)]
pub fn is_discovery_candidate(local_addr: &str, local_port: u16) -> bool {
    if local_addr != "0.0.0.0" {
        return false;
    }
    if local_port == CIV6_DISCOVERY_PORT || local_port == CIV6_SESSION_PORT {
        return false;
    }
    (WINDOWS_DYNAMIC_PORT_MIN..=WINDOWS_DYNAMIC_PORT_MAX).contains(&local_port)
}

pub fn inspect_local_civ6() -> Civ6LocalInspection {
    #[cfg(windows)]
    {
        inspect_local_civ6_windows()
    }
    #[cfg(not(windows))]
    {
        Civ6LocalInspection {
            discovery_bind_addr: "127.0.0.1".to_string(),
            session_bind_addr: "127.0.0.1".to_string(),
            ..Default::default()
        }
    }
}

#[cfg(windows)]
fn inspect_local_civ6_windows() -> Civ6LocalInspection {
    use std::net::Ipv4Addr;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedUdpTable, MIB_UDPROW_OWNER_PID, UDP_TABLE_OWNER_PID,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut result = Civ6LocalInspection {
        discovery_bind_addr: "127.0.0.1".to_string(),
        session_bind_addr: "127.0.0.1".to_string(),
        ..Default::default()
    };

    // 1. Enumerate processes via CreateToolhelp32Snapshot
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    let lower = name.to_ascii_lowercase();
                    if CIV6_PROCESS_NAMES.contains(&lower.as_str()) {
                        result.processes.insert(entry.th32ProcessID, name);
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
    }

    if result.processes.is_empty() {
        return result;
    }
    result.running = true;

    // 2. Query IPv4 UDP table with owning PID
    unsafe {
        let mut size: u32 = 0;
        let _ = GetExtendedUdpTable(
            std::ptr::null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            UDP_TABLE_OWNER_PID,
            0,
        );
        if size < 4 {
            return result;
        }
        let mut buf = vec![0u8; size as usize];
        let ret = GetExtendedUdpTable(
            buf.as_mut_ptr().cast(),
            &mut size,
            0,
            AF_INET as u32,
            UDP_TABLE_OWNER_PID,
            0,
        );
        if ret != 0 {
            return result;
        }

        let count = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let row_size = std::mem::size_of::<MIB_UDPROW_OWNER_PID>();
        let mut offset = 4usize;

        for _ in 0..count {
            if offset + row_size > buf.len() {
                break;
            }
            let row: MIB_UDPROW_OWNER_PID =
                std::ptr::read_unaligned(buf.as_ptr().add(offset).cast());
            offset += row_size;

            let Some(proc_name) = result.processes.get(&row.dwOwningPid) else {
                continue;
            };
            let ip = Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string();
            let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);

            if port == CIV6_DISCOVERY_PORT {
                result.has_discovery_port = true;
                result.discovery_bind_addr = if ip == "0.0.0.0" {
                    "127.0.0.1".to_string()
                } else {
                    ip
                };
            } else if port == CIV6_SESSION_PORT {
                result.has_session_port = true;
                result.session_bind_addr = if ip == "0.0.0.0" {
                    "127.0.0.1".to_string()
                } else {
                    ip
                };
            } else if is_discovery_candidate(&ip, port) {
                result.candidates.insert(
                    (row.dwOwningPid, port),
                    UdpEndpoint {
                        local_addr: ip,
                        local_port: port,
                        pid: row.dwOwningPid,
                        process_name: proc_name.clone(),
                    },
                );
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_candidate_port_heuristics() {
        assert!(is_discovery_candidate("0.0.0.0", 51234));
        assert!(!is_discovery_candidate("0.0.0.0", CIV6_DISCOVERY_PORT));
        assert!(!is_discovery_candidate("0.0.0.0", CIV6_SESSION_PORT));
        assert!(!is_discovery_candidate("127.0.0.1", 51234));
        assert!(!is_discovery_candidate("0.0.0.0", 12345));
    }
}
