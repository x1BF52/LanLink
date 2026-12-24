use std::collections::HashMap;

pub const CIV6_DISCOVERY_PORT: u16 = 62900;
pub const CIV6_DISCOVERY_PORT_START: u16 = 62900;
pub const CIV6_DISCOVERY_PORT_END: u16 = 62903;
pub const CIV6_SESSION_PORT: u16 = 62056;
pub const CIV6_DISCOVERY_PAYLOAD: [u8; 4] = [0x8d, 0xe8, 0xfc, 0x70];
/// Civ VI `FLANLobby` discovery response magic bytes (first 4 bytes).
pub const CIV6_DISCOVERY_RESPONSE_MAGIC: [u8; 4] = [0x59, 0x60, 0x69, 0x9b];
#[allow(dead_code)]
pub const WINDOWS_DYNAMIC_PORT_MIN: u16 = 49152;
#[allow(dead_code)]
pub const WINDOWS_DYNAMIC_PORT_MAX: u16 = 65535;
#[allow(dead_code)]
pub const CIV6_PROCESS_NAMES: &[&str] = &["civilizationvi_dx12.exe", "civilizationvi.exe"];

/// Returns true if `port` falls within Civ VI's LAN lobby discovery port range (`62900..=62903`).
pub fn is_civ6_discovery_port(port: u16) -> bool {
    (CIV6_DISCOVERY_PORT_START..=CIV6_DISCOVERY_PORT_END).contains(&port)
}

/// Returns true if `port` is a Civ VI host/session service port (`62900..=62903` or `62056`).
pub fn is_civ6_service_port(port: u16) -> bool {
    is_civ6_discovery_port(port) || port == CIV6_SESSION_PORT
}

/// Returns true if `payload` starts with Civ VI's `FLANLobby` discovery response magic (`59 60 69 9B`).
pub fn is_civ6_discovery_response(payload: &[u8]) -> bool {
    payload.len() >= CIV6_DISCOVERY_RESPONSE_MAGIC.len()
        && payload[..CIV6_DISCOVERY_RESPONSE_MAGIC.len()] == CIV6_DISCOVERY_RESPONSE_MAGIC
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpEndpoint {
    pub local_addr: String,
    pub local_port: u16,
    pub pid: u32,
    pub process_name: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Civ6LocalInspection {
    pub running: bool,
    /// True when OS process/UDP-table sampling failed (distinct from game actually exiting).
    pub inspection_failed: bool,
    pub processes: HashMap<u32, String>,
    pub has_discovery_port: bool,
    pub discovery_port: u16,
    pub discovery_bind_addr: String,
    pub has_session_port: bool,
    pub session_bind_addr: String,
    pub candidates: HashMap<(u32, u16), UdpEndpoint>,
}

impl Default for Civ6LocalInspection {
    fn default() -> Self {
        Self {
            running: false,
            inspection_failed: false,
            processes: HashMap::new(),
            has_discovery_port: false,
            discovery_port: CIV6_DISCOVERY_PORT,
            discovery_bind_addr: "127.0.0.1".to_string(),
            has_session_port: false,
            session_bind_addr: "127.0.0.1".to_string(),
            candidates: HashMap::new(),
        }
    }
}

/// Returns true if a UDP endpoint owned by Civ VI looks like a freshly opened LAN discovery port.
#[allow(dead_code)]
pub fn is_discovery_candidate(local_addr: &str, local_port: u16) -> bool {
    if local_addr != "0.0.0.0" {
        return false;
    }
    if is_civ6_service_port(local_port) {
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
        Civ6LocalInspection::default()
    }
}

#[cfg(windows)]
fn inspect_local_civ6_windows() -> Civ6LocalInspection {
    use std::net::Ipv4Addr;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedUdpTable, MIB_UDPROW_OWNER_PID, UDP_TABLE_OWNER_PID,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    const ERROR_NO_MORE_FILES: u32 = 18;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    let mut result = Civ6LocalInspection::default();

    // 1. Enumerate processes via CreateToolhelp32Snapshot
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            result.inspection_failed = true;
            return result;
        }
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
                    let err = GetLastError();
                    if err != ERROR_NO_MORE_FILES {
                        result.inspection_failed = true;
                    }
                    break;
                }
            }
        } else {
            let err = GetLastError();
            if err != ERROR_NO_MORE_FILES {
                result.inspection_failed = true;
            }
        }
        CloseHandle(snap);
    }

    if result.inspection_failed || result.processes.is_empty() {
        return result;
    }
    result.running = true;

    // 2. Query IPv4 UDP table with owning PID, retrying on ERROR_INSUFFICIENT_BUFFER
    // when the system UDP table grows between the sizing call and the read call.
    unsafe {
        let mut size: u32 = 0;
        let first_ret = GetExtendedUdpTable(
            std::ptr::null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            UDP_TABLE_OWNER_PID,
            0,
        );
        if first_ret != ERROR_INSUFFICIENT_BUFFER || size < 4 {
            result.inspection_failed = true;
            return result;
        }

        let mut buf: Vec<u8> = Vec::new();
        let mut ok = false;
        for _ in 0..4 {
            let alloc_len = (size as usize).saturating_add(4096);
            buf.resize(alloc_len, 0);
            let Ok(mut req_size) = u32::try_from(buf.len()) else {
                result.inspection_failed = true;
                return result;
            };
            let ret = GetExtendedUdpTable(
                buf.as_mut_ptr().cast(),
                &mut req_size,
                0,
                AF_INET as u32,
                UDP_TABLE_OWNER_PID,
                0,
            );
            if ret == 0 {
                ok = true;
                break;
            }
            if ret == ERROR_INSUFFICIENT_BUFFER {
                size = req_size.max(size.saturating_mul(2));
                continue;
            }
            break;
        }

        if !ok || buf.len() < 4 {
            result.inspection_failed = true;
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

            if is_civ6_discovery_port(port) {
                if !result.has_discovery_port || port < result.discovery_port {
                    result.discovery_port = port;
                    result.discovery_bind_addr = if ip == "0.0.0.0" {
                        "127.0.0.1".to_string()
                    } else {
                        ip
                    };
                }
                result.has_discovery_port = true;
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
        assert!(!is_discovery_candidate("0.0.0.0", 62901));
        assert!(!is_discovery_candidate("0.0.0.0", 62902));
        assert!(!is_discovery_candidate("0.0.0.0", 62903));
        assert!(is_discovery_candidate("0.0.0.0", 62904));
        assert!(!is_discovery_candidate("0.0.0.0", CIV6_SESSION_PORT));
        assert!(!is_discovery_candidate("127.0.0.1", 51234));
        assert!(!is_discovery_candidate("0.0.0.0", 12345));
    }

    #[test]
    fn test_civ6_discovery_response_magic() {
        assert!(is_civ6_discovery_response(&[0x59, 0x60, 0x69, 0x9b, 0x01]));
        assert!(!is_civ6_discovery_response(&[0x59, 0x60, 0x69]));
        assert!(!is_civ6_discovery_response(&[0x8d, 0xe8, 0xfc, 0x70]));
        assert!(!is_civ6_discovery_response(b"random-noise"));
    }
}
