use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};

use chrono::Utc;
use rand::RngCore;
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

use crate::easytier::discover_easytier_binaries;
use crate::models::DiagnosticReport;

const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_SERVERS: &[&str] = &[
    "stun.miwifi.com:3478",
    "stun.chat.bilibili.com:3478",
    "stun.cloudflare.com:3478",
];

/// Build an RFC 5389 STUN Binding Request with a random 12-byte transaction ID.
pub fn build_stun_binding_request() -> ([u8; 20], [u8; 12]) {
    let mut tx_id = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut tx_id);

    let mut req = [0u8; 20];
    // Binding Request (0x0001), length 0 (0x0000)
    req[0] = 0x00;
    req[1] = 0x01;
    req[2] = 0x00;
    req[3] = 0x00;
    req[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    req[8..20].copy_from_slice(&tx_id);
    (req, tx_id)
}

/// Parse XOR-MAPPED-ADDRESS (0x0020) or MAPPED-ADDRESS (0x0001) from a STUN Binding Response.
pub fn parse_stun_binding_response(buf: &[u8], expected_tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([buf[0], buf[1]]);
    if msg_type != 0x0101 {
        return None;
    }
    let cookie = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if cookie != STUN_MAGIC_COOKIE || &buf[8..20] != expected_tx_id {
        return None;
    }

    let msg_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let end = (20 + msg_len).min(buf.len());
    let mut offset = 20;

    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([buf[offset], buf[offset + 1]]);
        let attr_len = u16::from_be_bytes([buf[offset + 2], buf[offset + 3]]) as usize;
        offset += 4;
        if offset + attr_len > end {
            break;
        }
        let val = &buf[offset..offset + attr_len];

        if attr_type == 0x0020 && attr_len >= 8 {
            // XOR-MAPPED-ADDRESS
            let family = val[1];
            let xport = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            if family == 0x01 && attr_len >= 8 {
                let xip = u32::from_be_bytes([val[4], val[5], val[6], val[7]]) ^ STUN_MAGIC_COOKIE;
                return Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(xip)), xport));
            } else if family == 0x02 && attr_len >= 20 {
                let mut ip_bytes = [0u8; 16];
                let mut mask = [0u8; 16];
                mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
                mask[4..16].copy_from_slice(expected_tx_id);
                for i in 0..16 {
                    ip_bytes[i] = val[4 + i] ^ mask[i];
                }
                return Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip_bytes)), xport));
            }
        } else if attr_type == 0x0001 && attr_len >= 8 {
            // MAPPED-ADDRESS
            let family = val[1];
            let port = u16::from_be_bytes([val[2], val[3]]);
            if family == 0x01 {
                let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
                return Some(SocketAddr::new(IpAddr::V4(ip), port));
            }
        }

        // Attributes are 4-byte aligned
        offset += (attr_len + 3) & !3;
    }

    None
}

/// Probe public IPv4 mapping using STUN servers and estimate NAT behavior.
pub async fn probe_stun_nat() -> (Option<String>, String) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return (None, "无法绑定本地 UDP 端口".to_string());
    };

    let mut observed: Vec<SocketAddr> = Vec::new();
    for server in STUN_SERVERS {
        let Ok(mut addrs) = server.to_socket_addrs() else {
            continue;
        };
        let Some(target) = addrs.find(|a| a.is_ipv4()) else {
            continue;
        };
        let (req, tx_id) = build_stun_binding_request();
        if sock.send_to(&req, target).await.is_err() {
            continue;
        }
        let mut buf = [0u8; 512];
        if let Ok(Ok((n, _))) = timeout(Duration::from_millis(1200), sock.recv_from(&mut buf)).await
        {
            if let Some(mapped) = parse_stun_binding_response(&buf[..n], &tx_id) {
                observed.push(mapped);
            }
        }
    }

    if observed.is_empty() {
        return (
            None,
            "STUN 探测无响应（可能受防火墙限制，建议使用自建 VPS 中继）".to_string(),
        );
    }

    let first = observed[0];
    let nat_hint = if observed.len() >= 2 {
        let all_same_port = observed.iter().all(|a| a.port() == first.port());
        if all_same_port {
            "Cone NAT（P2P 直连打洞成功率高）".to_string()
        } else {
            "对称型 NAT（P2P 打洞较难，EasyTier 将自动无缝切换至 VPS 中继）".to_string()
        }
    } else {
        "已获取公网映射（单 STUN 响应）".to_string()
    };

    (Some(first.to_string()), nat_hint)
}

/// Detect local outbound IPv4 and global IPv6 without transmitting any packets.
pub async fn detect_local_ips() -> (Vec<String>, Vec<String>, bool) {
    let mut v4 = Vec::new();
    let mut v6 = Vec::new();

    if let Ok(s) = UdpSocket::bind("0.0.0.0:0").await {
        if s.connect("223.5.5.5:53").await.is_ok() {
            if let Ok(local) = s.local_addr() {
                if !local.ip().is_unspecified() && !local.ip().is_loopback() {
                    v4.push(local.ip().to_string());
                }
            }
        }
    }

    let mut has_public_v6 = false;
    if let Ok(s) = UdpSocket::bind("[::]:0").await {
        if s.connect("[2400:3200::1]:53").await.is_ok() {
            if let Ok(local) = s.local_addr() {
                if let IpAddr::V6(ip6) = local.ip() {
                    let seg0 = ip6.segments()[0];
                    // Global unicast IPv6: 2000::/3
                    if (seg0 & 0xe000) == 0x2000 {
                        has_public_v6 = true;
                        v6.push(ip6.to_string());
                    }
                }
            }
        }
    }

    (v4, v6, has_public_v6)
}

/// Probe reachability and real RTT (in ms) of an EasyTier relay URI.
/// - Separates DNS resolution from transport handshake timing.
/// - For TCP/WS/WSS: takes the median of up to 3 TCP handshakes to the resolved endpoint to eliminate jitter.
/// - For UDP/WG/QUIC: verifies DNS resolution cleanly without reporting a fake 0ms local `connect()` latency.
pub async fn ping_relay_uri(uri: &str) -> (bool, Option<f64>) {
    let Some((scheme, host_port)) = uri.split_once("://") else {
        return (false, None);
    };
    let scheme = scheme.to_ascii_lowercase();

    // 1. Resolve DNS asynchronously first so lookup time never pollutes handshake RTT
    let addrs: Vec<SocketAddr> =
        match timeout(Duration::from_secs(3), tokio::net::lookup_host(host_port)).await {
            Ok(Ok(iter)) => iter.collect(),
            _ => return (false, None),
        };
    if addrs.is_empty() {
        return (false, None);
    }

    if matches!(scheme.as_str(), "tcp" | "ws" | "wss") {
        // Prefer first reachable address (try IPv4 first when dual-stack so RTT reflects common route)
        let mut ordered = addrs;
        ordered.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });

        let mut target: Option<SocketAddr> = None;
        let mut samples = Vec::with_capacity(3);

        for addr in &ordered {
            let start = Instant::now();
            if let Ok(Ok(stream)) =
                timeout(Duration::from_millis(2500), TcpStream::connect(addr)).await
            {
                let rtt = start.elapsed().as_secs_f64() * 1000.0;
                drop(stream);
                target = Some(*addr);
                samples.push(rtt);
                break;
            }
        }

        let Some(chosen) = target else {
            return (false, None);
        };

        // Take 2 more quick samples against the winning address and return the median
        for _ in 0..2 {
            let start = Instant::now();
            if let Ok(Ok(stream)) =
                timeout(Duration::from_millis(2000), TcpStream::connect(chosen)).await
            {
                let rtt = start.elapsed().as_secs_f64() * 1000.0;
                drop(stream);
                samples.push(rtt);
            }
        }

        samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = samples[samples.len() / 2];
        // Guard against rounded 0.0ms display for real remote hops
        let rounded = (median * 10.0).round() / 10.0;
        let clean = if !chosen.ip().is_loopback() && rounded < 1.0 {
            1.0
        } else {
            rounded
        };
        (true, Some(clean))
    } else {
        // UDP/WG/QUIC cannot be accurately RTT-probed via UdpSocket::connect (sends zero packets).
        // Mark as resolved/ready with `None` RTT so UI shows "UDP 就绪" instead of a fake 0ms reading.
        (true, None)
    }
}

/// Check if current process has elevated/administrator privileges (needed for TUN virtual adapter).
pub fn is_elevated_admin() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                (&mut elev as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            );
            CloseHandle(token);
            ok != 0 && elev.TokenIsElevated != 0
        }
    }
    #[cfg(unix)]
    {
        std::env::var("USER").is_ok_and(|u| u == "root")
            || std::fs::read_to_string("/proc/self/status")
                .map(|s| s.lines().any(|l| l.starts_with("Uid:\t0\t")))
                .unwrap_or(false)
    }
}

/// Run a complete network & environment self-check.
pub async fn run_diagnostics(custom_easytier_dir: Option<&std::path::Path>) -> DiagnosticReport {
    let (local_ipv4s, local_ipv6s, has_public_ipv6) = detect_local_ips().await;
    let (stun_public_addr, nat_hint) = probe_stun_nat().await;
    let bins = discover_easytier_binaries(custom_easytier_dir);
    let admin = is_elevated_admin();

    let mut notes = Vec::new();
    if bins.core_path.is_none() {
        notes.push("未检测到 easytier-core 二进制文件，请将 easytier-core.exe 放入 bin/ 目录或运行 scripts/download-easytier.ps1。".to_string());
    }
    if !admin {
        notes.push("当前为标准权限：免权限模式可直接使用；如需「虚拟局域网 (TUN)」模式，在联机页打开 TUN 开关并确认授权即可。".to_string());
    }
    if has_public_ipv6 {
        notes.push("检测到公网 IPv6，EasyTier 将优先尝试超低延迟 IPv6 直连。".to_string());
    }

    DiagnosticReport {
        checked_at: Some(Utc::now()),
        has_public_ipv6,
        local_ipv4s,
        local_ipv6s,
        stun_public_addr,
        nat_hint,
        easytier_found: bins.core_path.is_some(),
        easytier_path: bins.core_path.map(|p| p.display().to_string()),
        easytier_cli_found: bins.cli_path.is_some(),
        is_elevated_admin: admin,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stun_xor_mapped_ipv4_parsing() {
        let tx_id = [1u8; 12];
        let mut resp = vec![0u8; 32];
        resp[0..2].copy_from_slice(&0x0101u16.to_be_bytes()); // Binding Success
        resp[2..4].copy_from_slice(&12u16.to_be_bytes()); // 12 bytes payload
        resp[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        resp[8..20].copy_from_slice(&tx_id);

        // Attribute: XOR-MAPPED-ADDRESS (0x0020), len 8
        resp[20..22].copy_from_slice(&0x0020u16.to_be_bytes());
        resp[22..24].copy_from_slice(&8u16.to_be_bytes());
        resp[24] = 0;
        resp[25] = 0x01; // IPv4
        let port: u16 = 54321;
        let xport = port ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
        resp[26..28].copy_from_slice(&xport.to_be_bytes());
        let ip = u32::from(Ipv4Addr::new(114, 114, 114, 114));
        let xip = ip ^ STUN_MAGIC_COOKIE;
        resp[28..32].copy_from_slice(&xip.to_be_bytes());

        let parsed = parse_stun_binding_response(&resp, &tx_id).unwrap();
        assert_eq!(parsed, "114.114.114.114:54321".parse().unwrap());
    }
}
