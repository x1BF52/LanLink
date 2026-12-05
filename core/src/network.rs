use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::Utc;
use rand::RngCore;
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

use crate::easytier::discover_easytier_binaries;
use crate::models::{DiagnosticReport, PortProtocol, PortTestResponse};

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

/// Probe public IPv4 mapping using STUN servers concurrently and estimate NAT behavior.
pub async fn probe_stun_nat() -> (Option<String>, String) {
    let mut join_set = tokio::task::JoinSet::new();
    for &server in STUN_SERVERS {
        join_set.spawn(async move {
            let sock = UdpSocket::bind("0.0.0.0:0").await.ok()?;
            let addrs = timeout(Duration::from_millis(1800), tokio::net::lookup_host(server))
                .await
                .ok()?
                .ok()?;
            let target = addrs.into_iter().find(|a| a.is_ipv4())?;
            let (req, tx_id) = build_stun_binding_request();
            sock.send_to(&req, target).await.ok()?;
            let deadline = Instant::now() + Duration::from_millis(1200);
            let mut buf = [0u8; 512];
            while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
                if remaining.is_zero() {
                    break;
                }
                match timeout(remaining, sock.recv_from(&mut buf)).await {
                    Ok(Ok((n, src))) => {
                        if src != target {
                            continue;
                        }
                        if let Some(mapped) = parse_stun_binding_response(&buf[..n], &tx_id) {
                            return Some(mapped);
                        }
                    }
                    _ => break,
                }
            }
            None
        });
    }

    let mut observed: Vec<SocketAddr> = Vec::new();
    let _ = timeout(Duration::from_millis(3200), async {
        while let Some(res) = join_set.join_next().await {
            if let Ok(Some(mapped)) = res {
                observed.push(mapped);
            }
        }
    })
    .await;
    join_set.abort_all();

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
    let Some((scheme, rest)) = uri.split_once("://") else {
        return (false, None);
    };
    let scheme = scheme.to_ascii_lowercase();
    let host_port = rest.split('/').next().unwrap_or(rest);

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

/// Represents an active IPv4 interface address together with its true subnet mask (CIDR).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ipv4Network {
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
}

impl Ipv4Network {
    pub fn from_prefix(ip: Ipv4Addr, prefix_len: u8) -> Self {
        let mask_u32 = if prefix_len == 0 {
            0
        } else if prefix_len >= 32 {
            u32::MAX
        } else {
            u32::MAX << (32 - prefix_len)
        };
        Self {
            ip,
            mask: Ipv4Addr::from(mask_u32),
        }
    }

    pub fn prefix_len(&self) -> u8 {
        u32::from(self.mask).count_ones() as u8
    }

    pub fn network_addr(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.ip) & u32::from(self.mask))
    }

    /// True if this CIDR overlaps with another CIDR (handles /8, /16, /24, /32 accurately).
    pub fn overlaps(&self, other: &Self) -> bool {
        let a_mask = u32::from(self.mask);
        let b_mask = u32::from(other.mask);
        // Ignore degenerate 0.0.0.0/0 default route masks if ever encountered
        if a_mask == 0 || b_mask == 0 {
            return false;
        }
        let common_mask = a_mask & b_mask;
        (u32::from(self.ip) & common_mask) == (u32::from(other.ip) & common_mask)
    }

    pub fn to_cidr_string(self) -> String {
        format!("{}/{}", self.network_addr(), self.prefix_len())
    }
}

/// Enumerate active non-loopback local IPv4 networks (address + true subnet mask).
pub fn enumerate_local_ipv4_networks() -> Vec<Ipv4Network> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
        use windows_sys::Win32::NetworkManagement::IpHelper::{GetIpAddrTable, MIB_IPADDRTABLE};

        let mut size: u32 = 0;
        let first = unsafe { GetIpAddrTable(std::ptr::null_mut(), &mut size, 0) };
        if first != ERROR_INSUFFICIENT_BUFFER || size == 0 {
            return Vec::new();
        }

        // Retry up to 3 times if adapters are hot-plugged between sizing and reading
        let mut buf: Vec<u32> = Vec::new();
        let mut ok = ERROR_INSUFFICIENT_BUFFER;
        for _ in 0..3 {
            let word_len = (size as usize).div_ceil(std::mem::size_of::<u32>());
            buf.resize(word_len.max(16), 0);
            let table_ptr = buf.as_mut_ptr() as *mut MIB_IPADDRTABLE;
            ok = unsafe { GetIpAddrTable(table_ptr, &mut size, 0) };
            if ok != ERROR_INSUFFICIENT_BUFFER {
                break;
            }
        }
        if ok != 0 {
            return Vec::new();
        }

        let table_ptr = buf.as_ptr() as *const MIB_IPADDRTABLE;
        let mut out = BTreeSet::new();
        unsafe {
            let count = (*table_ptr).dwNumEntries as usize;
            let first_row = (*table_ptr).table.as_ptr();
            for i in 0..count {
                let row = &*first_row.add(i);
                // Ignore disconnected/deleting Windows interfaces (MIB_IPADDR_DISCONNECTED=0x0008,
                // MIB_IPADDR_DELETED=0x0040) so draining Wintun/VPN NICs don't trigger false conflicts.
                const MIB_IPADDR_DISCONNECTED: u16 = 0x0008;
                const MIB_IPADDR_DELETED: u16 = 0x0040;
                if (row.wType & (MIB_IPADDR_DISCONNECTED | MIB_IPADDR_DELETED)) != 0 {
                    continue;
                }
                // dwAddr and dwMask are in network byte order (big-endian bytes in memory)
                let ip = Ipv4Addr::from(row.dwAddr.to_ne_bytes());
                let raw_mask = Ipv4Addr::from(row.dwMask.to_ne_bytes());
                let mask = if u32::from(raw_mask) == 0 {
                    Ipv4Addr::new(255, 255, 255, 0)
                } else {
                    raw_mask
                };
                if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                    out.insert(Ipv4Network { ip, mask });
                }
            }
        }
        out.into_iter().collect()
    }

    #[cfg(not(windows))]
    {
        let mut out = BTreeSet::new();
        if let Ok(content) = std::fs::read_to_string("/proc/net/fib_trie") {
            let mut prev_ip: Option<Ipv4Addr> = None;
            for line in content.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed
                    .strip_prefix("|-- ")
                    .or_else(|| trimmed.strip_prefix("+-- "))
                {
                    prev_ip = rest
                        .split('/')
                        .next()
                        .and_then(|s| s.parse::<Ipv4Addr>().ok());
                } else if trimmed.contains("host LOCAL") {
                    if let Some(ip) = prev_ip {
                        if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                            out.insert(Ipv4Network::from_prefix(ip, 24));
                        }
                    }
                }
            }
        }
        out.into_iter().collect()
    }
}

/// Enumerate active non-loopback local IPv4 addresses on all network adapters.
pub fn enumerate_local_ipv4_addrs() -> Vec<Ipv4Addr> {
    enumerate_local_ipv4_networks()
        .into_iter()
        .map(|n| n.ip)
        .collect()
}

/// Return all occupied local IPv4 networks with real CIDR masks (e.g. `/8`, `/16`, `/24`).
pub fn detect_occupied_ipv4_networks() -> Vec<Ipv4Network> {
    enumerate_local_ipv4_networks()
}

/// Detect whether a proxy TUN adapter (e.g., Clash/FlClash/Mihomo Fake-IP `198.18.0.0/15`) is active.
pub fn detect_proxy_tun_from_ips(ips: &[Ipv4Addr]) -> bool {
    ips.iter().any(|ip| {
        let o = ip.octets();
        o[0] == 198 && (o[1] == 18 || o[1] == 19)
    })
}

/// Pick a non-conflicting Host virtual IP (`a.b.c.1`) whose `/24` does not overlap ANY occupied
/// local CIDR (including `/8` corporate VPNs, `/16` ZeroTier networks, or `/24` LANs).
/// Returns `(host_virtual_ip, did_avoid_conflict)`.
pub fn pick_non_conflicting_host_vip_cidr(
    preferred_host_ip: Option<&str>,
    occupied_networks: &[Ipv4Network],
) -> (String, bool) {
    let conflicts = |candidate_ip: Ipv4Addr| -> bool {
        let cand_net = Ipv4Network::from_prefix(candidate_ip, 24);
        occupied_networks.iter().any(|occ| occ.overlaps(&cand_net))
    };

    if let Some(pref) = preferred_host_ip {
        if let Ok(ip) = pref.trim().parse::<Ipv4Addr>() {
            if ip.is_private() && !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() {
                // Always normalize host virtual IP to `.1` on its /24 subnet so EasyTier Host VIP
                // (`assign_virtual_ip`) matches invite links and No-TUN port-forward targets.
                let o = ip.octets();
                let normalized_host = Ipv4Addr::new(o[0], o[1], o[2], 1);
                if !conflicts(normalized_host) {
                    return (normalized_host.to_string(), false);
                }
            }
        }
    }

    let default_ip = Ipv4Addr::new(10, 144, 144, 1);
    if !conflicts(default_ip) {
        return (default_ip.to_string(), false);
    }

    // 1. Try clean cold RFC1918 /24 blocks inside 10.x.144.0/24
    for second in 145u8..=220u8 {
        let cand = Ipv4Addr::new(10, second, 144, 1);
        if !conflicts(cand) {
            return (cand.to_string(), true);
        }
    }
    // 2. If entire 10.0.0.0/8 is occupied (e.g. corporate VPN), fall back to 172.24..31.144.0/24
    for second in 24u8..=31u8 {
        for third in [144u8, 145, 146, 147, 148] {
            let cand = Ipv4Addr::new(172, second, third, 1);
            if !conflicts(cand) {
                return (cand.to_string(), true);
            }
        }
    }
    // 3. Final RFC1918 fallback: 192.168.144..220.0/24
    for third in 144u8..=220u8 {
        let cand = Ipv4Addr::new(192, 168, third, 1);
        if !conflicts(cand) {
            return (cand.to_string(), true);
        }
    }
    (default_ip.to_string(), false)
}

#[cfg(test)]
pub fn pick_non_conflicting_host_vip(
    preferred_host_ip: Option<&str>,
    occupied_subnets: &[(u8, u8, u8)],
) -> (String, bool) {
    let nets: Vec<Ipv4Network> = occupied_subnets
        .iter()
        .map(|&(a, b, c)| Ipv4Network::from_prefix(Ipv4Addr::new(a, b, c, 1), 24))
        .collect();
    pick_non_conflicting_host_vip_cidr(preferred_host_ip, &nets)
}

fn is_allowed_port_test_target(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() || v4.is_private() || v4.is_link_local() {
                return true;
            }
            // CGNAT 100.64.0.0/10 (Tailscale / carrier virtual nets)
            let o = v4.octets();
            o[0] == 100 && (64..=127).contains(&o[1])
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // Link-local fe80::/10
        }
    }
}

async fn probe_tcp_port(addr: SocketAddr) -> PortTestResponse {
    let start = Instant::now();
    match timeout(Duration::from_secs(3), TcpStream::connect(addr)).await {
        Ok(Ok(_)) => {
            let rtt = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
            PortTestResponse {
                reachable: true,
                latency_ms: Some(rtt),
                detail: format!("TCP {addr} 连接成功（{rtt:.1} ms）！网络与房主游戏端口均畅通。"),
            }
        }
        Ok(Err(e)) => PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: format!(
                "TCP {addr} 被拒绝或不可达（{e}）：请确认房主已在游戏内开启房间，或检查房主 Windows 防火墙是否拦截。"
            ),
        },
        Err(_) => PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: format!(
                "TCP {addr} 连接超时（3s）：常见原因是房主防火墙拦截了虚拟网卡入站，建议房主在「设置 → 一键修复防火墙」。"
            ),
        },
    }
}

async fn probe_udp_port(addr: SocketAddr) -> PortTestResponse {
    let bind_addr = if addr.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let Ok(sock) = UdpSocket::bind(bind_addr).await else {
        return PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: "无法绑定本机 UDP 测试端口".to_string(),
        };
    };
    if let Err(e) = sock.connect(addr).await {
        return PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: format!("UDP 路由不可达（{e}）：请确认双方已进入 TUN 虚拟局域网"),
        };
    }
    let start = Instant::now();
    let _ = sock.send(&[0u8; 4]).await;
    let mut buf = [0u8; 256];
    match timeout(Duration::from_millis(800), sock.recv(&mut buf)).await {
        Ok(Ok(_)) => {
            let rtt = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
            PortTestResponse {
                reachable: true,
                latency_ms: Some(rtt),
                detail: format!("UDP {addr} 收到远端响应（{rtt:.1} ms），通路畅通！"),
            }
        }
        Ok(Err(e)) => PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: format!(
                "UDP {addr} 返回端口不可达（{e}）：房主游戏可能尚未在该端口开房。"
            ),
        },
        Err(_) => PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: format!(
                "UDP {addr} 在 800ms 内未收到回包（可能是防火墙拦截，或该游戏服务端会静默丢弃空探测包；若游戏内连不上请房主点「一键修复防火墙」）。"
            ),
        },
    }
}

/// Test reachability to a specific game port on a virtual LAN / local peer (RFC1918/CGNAT/loopback only).
pub async fn test_remote_port(
    target_ip: &str,
    port: u16,
    protocol: PortProtocol,
) -> PortTestResponse {
    if port == 0 {
        return PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: "端口号必须在 1~65535 之间".to_string(),
        };
    }
    let Ok(ip) = target_ip.trim().parse::<IpAddr>() else {
        return PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: format!("无效目标 IP: {target_ip}"),
        };
    };
    if !is_allowed_port_test_target(ip) {
        return PortTestResponse {
            reachable: false,
            latency_ms: None,
            detail: format!("出于安全限制，端口测试仅允许探测本机或内网/虚拟局域网 IP（拒绝公网地址 {ip}）"),
        };
    }
    let addr = SocketAddr::new(ip, port);

    match protocol {
        PortProtocol::Tcp => probe_tcp_port(addr).await,
        PortProtocol::Udp => probe_udp_port(addr).await,
        PortProtocol::Both => {
            let (tcp_res, udp_res) = tokio::join!(probe_tcp_port(addr), probe_udp_port(addr));
            PortTestResponse {
                reachable: tcp_res.reachable || udp_res.reachable,
                latency_ms: tcp_res.latency_ms.or(udp_res.latency_ms),
                detail: format!("TCP: {} | UDP: {}", tcp_res.detail, udp_res.detail),
            }
        }
    }
}

/// Validates that a virtual subnet CIDR string is a safe RFC1918 private `/24` network (e.g. `10.144.144.0/24`).
pub fn sanitize_private_virtual_subnet_cidr(raw: Option<&str>) -> String {
    if let Some(s) = raw {
        if let Some((ip_part, prefix_part)) = s.trim().split_once('/') {
            if prefix_part == "24" {
                if let Ok(ip) = ip_part.parse::<Ipv4Addr>() {
                    if ip.is_private() {
                        let o = ip.octets();
                        return format!("{}.{}.{}.0/24", o[0], o[1], o[2]);
                    }
                }
            }
        }
    }
    "10.144.144.0/24".to_string()
}

/// On Windows (when elevated), sets ONLY LanLink/EasyTier virtual adapters to `Private` profile,
/// creates scoped Windows Firewall allow rules for `easytier-core.exe`, AND allows inbound
/// traffic (ICMPv4 ping + TCP/UDP game servers) strictly within the encrypted virtual `/24` subnet
/// so teammates can ping & join any hosted game without exposing the physical LAN/WAN.
pub async fn fix_windows_firewall_for_lanlink(
    easytier_core_path: Option<&Path>,
    virtual_subnet_cidr: Option<&str>,
) -> Result<String, String> {
    let subnet_cidr = sanitize_private_virtual_subnet_cidr(virtual_subnet_cidr);
    #[cfg(not(windows))]
    {
        let _ = (easytier_core_path, subnet_cidr);
        Ok("非 Windows 系统无需配置 Windows 防火墙。".to_string())
    }

    #[cfg(windows)]
    {
        if !is_elevated_admin() {
            return Err(
                "修复 Windows 防火墙需要管理员权限（请先开启一次 TUN 授权或点「授权 TUN 权限」）。"
                    .to_string(),
            );
        }

        let core_path_owned = easytier_core_path.map(|p| p.to_path_buf());
        tokio::task::spawn_blocking(move || {
            use std::os::windows::process::CommandExt;
            use std::process::Command;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;

            let mut actions = Vec::new();

            // 1. Set ONLY LanLink/EasyTier virtual adapters to Private network category and raise
            //    InterfaceMetric to 200 so Windows / FlClash auto-detect-interface never mistakes
            //    the 10Gbps Wintun NIC for the primary Internet interface (10.144.144.0/24 still
            //    matches unconditionally via longest-prefix routing).
            //    Poll up to 3 times (600ms apart) in case Windows NLA is slow registering Wintun.
            let ps_script = "$matched = @(); \
                for ($i = 0; $i -lt 3; $i++) { \
                    Set-NetIPInterface -InterfaceAlias 'LanLink' -InterfaceMetric 200 -ErrorAction SilentlyContinue; \
                    $p = Get-NetConnectionProfile -ErrorAction SilentlyContinue | \
                        Where-Object { $_.InterfaceAlias -match '^(LanLink|EasyTier|et_)' -or $_.Name -match '^(LanLink|EasyTier)' }; \
                    if ($p) { \
                        foreach ($item in $p) { \
                            Set-NetConnectionProfile -InterfaceIndex $item.InterfaceIndex -NetworkCategory Private -ErrorAction SilentlyContinue; \
                            Set-NetIPInterface -InterfaceIndex $item.InterfaceIndex -InterfaceMetric 200 -ErrorAction SilentlyContinue; \
                            $matched += $item.InterfaceAlias \
                        }; \
                        break \
                    }; \
                    if ($i -lt 2) { Start-Sleep -Milliseconds 600 } \
                }; \
                $matched | Select-Object -Unique";
            if let Ok(out) = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps_script])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
            {
                let changed = String::from_utf8_lossy(&out.stdout);
                if out.status.success() && !changed.trim().is_empty() {
                    actions.push("已将虚拟网卡设为「专用网络」".to_string());
                }
            }

            // 2. Allow easytier-core.exe outer tunnel traffic on all profiles (required for public-IP P2P hole-punching)
            if let Some(ref exe) = core_path_owned {
                if exe.is_file() {
                    let exe_str = exe.to_string_lossy().to_string();
                    let _ = Command::new("netsh")
                        .args(["advfirewall", "firewall", "delete", "rule", "name=LanLink EasyTier"])
                        .creation_flags(CREATE_NO_WINDOW)
                        .status();
                    if let Ok(st) = Command::new("netsh")
                        .args([
                            "advfirewall",
                            "firewall",
                            "add",
                            "rule",
                            "name=LanLink EasyTier",
                            "dir=in",
                            "action=allow",
                            &format!("program={exe_str}"),
                            "enable=yes",
                            "profile=any",
                        ])
                        .creation_flags(CREATE_NO_WINDOW)
                        .status()
                    {
                        if st.success() {
                            actions.push("已放行 easytier-core 隧道入站".to_string());
                        }
                    }
                }
            }

            // 3. Strictly allow inner virtual-subnet peer traffic (ICMP ping + all game ports)
            //    ONLY when both localip AND remoteip belong to the encrypted LanLink /24 subnet.
            //    This fixes asymmetric ping & game-join failures caused by Windows Firewall blocking
            //    System ICMP / third-party game EXEs on Wintun, while keeping physical NICs untouched.
            let _ = Command::new("netsh")
                .args(["advfirewall", "firewall", "delete", "rule", "name=LanLink Virtual LAN"])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            if let Ok(st) = Command::new("netsh")
                .args([
                    "advfirewall",
                    "firewall",
                    "add",
                    "rule",
                    "name=LanLink Virtual LAN",
                    "dir=in",
                    "action=allow",
                    "protocol=any",
                    "enable=yes",
                    "profile=any",
                    &format!("localip={subnet_cidr}"),
                    &format!("remoteip={subnet_cidr}"),
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
            {
                if st.success() {
                    actions.push(format!("已放行虚拟网段 {subnet_cidr} 内互通与 Ping"));
                }
            }

            if actions.is_empty() {
                Err("防火墙规则未成功应用（未匹配到虚拟网卡且 netsh 规则添加失败，请检查安全软件拦截）".to_string())
            } else {
                Ok(actions.join("，"))
            }
        })
        .await
        .map_err(|e| format!("防火墙修复任务异常: {e}"))?
    }
}

/// Best-effort removal of LanLink's ephemeral virtual-subnet inbound firewall rule when a TUN
/// session disconnects or the daemon shuts down, leaving zero subnet-wide rules behind on the host.
pub async fn cleanup_windows_virtual_lan_firewall_rule() {
    #[cfg(windows)]
    {
        if !is_elevated_admin() {
            return;
        }
        let _ = tokio::time::timeout(
            Duration::from_millis(1200),
            tokio::task::spawn_blocking(|| {
                use std::os::windows::process::CommandExt;
                use std::process::Command;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let _ = Command::new("netsh")
                    .args([
                        "advfirewall",
                        "firewall",
                        "delete",
                        "rule",
                        "name=LanLink Virtual LAN",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status();
            }),
        )
        .await;
    }
}

/// Run a complete network & environment self-check.
pub async fn run_diagnostics(custom_easytier_dir: Option<&std::path::Path>) -> DiagnosticReport {
    let (local_ipv4s, local_ipv6s, has_public_ipv6) = detect_local_ips().await;
    let all_nets = detect_occupied_ipv4_networks();
    let all_v4: Vec<Ipv4Addr> = all_nets.iter().map(|n| n.ip).collect();
    let proxy_tun_detected = detect_proxy_tun_from_ips(&all_v4);
    let occupied_subnets: Vec<String> = all_nets
        .iter()
        .copied()
        .map(Ipv4Network::to_cidr_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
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
    if proxy_tun_detected {
        notes.push("检测到本机存在代理 TUN 网卡（如 FlClash / Clash 198.18.x.x）：规则模式下通常可直接联机；若房间成员持续显示「中继」或延迟偏高，可切回「规则模式」或临时关闭代理 TUN（无需修改机场订阅文件）。".to_string());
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
        proxy_tun_detected,
        occupied_subnets,
        log_file_path: None,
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

    #[test]
    fn test_sanitize_private_virtual_subnet_cidr() {
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("10.145.144.1/24")),
            "10.145.144.0/24"
        );
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("172.24.144.0/24")),
            "172.24.144.0/24"
        );
        // Public IP or non-/24 prefix must fall back safely to default private /24
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("8.8.8.0/24")),
            "10.144.144.0/24"
        );
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("10.0.0.0/8")),
            "10.144.144.0/24"
        );
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(None),
            "10.144.144.0/24"
        );
    }

    #[test]
    fn test_subnet_conflict_avoidance_and_proxy_tun_detection() {
        let occupied = vec![(192, 168, 1), (10, 144, 144), (10, 145, 144)];
        let (vip, avoided) = pick_non_conflicting_host_vip(None, &occupied);
        assert!(avoided);
        assert_eq!(vip, "10.146.144.1");

        let clean = vec![(192, 168, 1)];
        let (vip2, avoided2) = pick_non_conflicting_host_vip(None, &clean);
        assert!(!avoided2);
        assert_eq!(vip2, "10.144.144.1");

        assert!(detect_proxy_tun_from_ips(&[Ipv4Addr::new(198, 18, 0, 1)]));
        assert!(!detect_proxy_tun_from_ips(&[Ipv4Addr::new(192, 168, 1, 5)]));
    }

    #[test]
    fn test_cidr_slash8_and_slash16_conflict_avoidance() {
        // /16 ZeroTier on 10.144.0.0/16 must force avoidance out of 10.144.144.0/24
        let zt16 = vec![Ipv4Network::from_prefix(Ipv4Addr::new(10, 144, 5, 9), 16)];
        let (vip1, avoided1) = pick_non_conflicting_host_vip_cidr(None, &zt16);
        assert!(avoided1);
        assert_eq!(vip1, "10.145.144.1");

        // Corporate VPN on 10.0.0.0/8 must fall back into 172.24.144.1
        let corp8 = vec![Ipv4Network::from_prefix(Ipv4Addr::new(10, 1, 2, 3), 8)];
        let (vip2, avoided2) = pick_non_conflicting_host_vip_cidr(None, &corp8);
        assert!(avoided2);
        assert_eq!(vip2, "172.24.144.1");
    }

    #[tokio::test]
    async fn test_port_tester_rejects_public_ips() {
        let resp = test_remote_port("8.8.8.8", 53, PortProtocol::Tcp).await;
        assert!(!resp.reachable);
        assert!(resp.detail.contains("拒绝公网地址"));
    }
}
