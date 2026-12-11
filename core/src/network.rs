use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use rand::RngCore;
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

use crate::easytier::discover_easytier_binaries;
use crate::models::{DiagnosticReport, PortProtocol, PortTestResponse};

const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
/// Domestic-first STUN servers so router rule-mode proxies never mix a DIRECT domestic IP with a
/// PROXIED overseas IP and falsely report Symmetric NAT.
const DOMESTIC_STUN_SERVERS: &[&str] = &[
    "stun.chat.bilibili.com:3478",
    "stun.hitv.com:3478",
    "stun.miwifi.com:3478",
];
/// Overseas fallback STUN server used only when domestic STUN servers yield < 2 replies.
const FALLBACK_STUN_SERVERS: &[&str] = &["stun.cloudflare.com:3478"];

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

/// Probe public IPv4 mapping using STUN servers concurrently from ONE shared local UDP socket
/// and accurately classify NAT behavior (same mapped port across distinct servers => Cone NAT,
/// different mapped ports on same IP => Symmetric NAT, different public IPs => multi-exit / proxy routing).
/// Queries domestic STUN servers first to avoid false Symmetric NAT under router rule-mode proxies.
pub async fn probe_stun_nat() -> (Option<String>, String) {
    let phys_if = find_physical_ipv4_ifindex_if_proxy_tun().await;

    // 1. Resolve domestic STUN endpoints concurrently first; only pre-include overseas fallback
    // if domestic DNS returned zero targets at all.
    let mut targets = resolve_stun_batch(DOMESTIC_STUN_SERVERS, phys_if).await;
    if targets.is_empty() {
        for addr in resolve_stun_batch(FALLBACK_STUN_SERVERS, phys_if).await {
            if !targets.contains(&addr) {
                targets.push(addr);
            }
        }
    }

    if targets.is_empty() {
        return (
            None,
            "公网探测无响应（可能受防火墙或 DNS 限制，建议使用自建 VPS 中继）".to_string(),
        );
    }

    // CRITICAL: Share ONE single local UDP socket across all STUN servers!
    // Binding separate sockets would always produce different mapped ports and falsely report Symmetric NAT.
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return (None, "无法创建本地公网探测端口".to_string());
    };
    if let Some(if_idx) = phys_if {
        bind_udp_ipv4_if(&sock, if_idx);
    }

    let mut observed = send_and_collect_stun(&sock, &targets, Duration::from_millis(1600)).await;
    // Only fall back to overseas STUN if domestic STUN produced < 2 responses (e.g. overseas users)
    if observed.len() < 2 {
        let fallback_targets = resolve_stun_batch(FALLBACK_STUN_SERVERS, phys_if).await;
        let extra: Vec<SocketAddr> = fallback_targets
            .into_iter()
            .filter(|a| !targets.contains(a))
            .collect();
        if !extra.is_empty() {
            let more = send_and_collect_stun(&sock, &extra, Duration::from_millis(1200)).await;
            observed.extend(more);
        }
    }

    if observed.is_empty() {
        return (
            None,
            "公网探测无响应（将自动走节点中继）".to_string(),
        );
    }

    let first = observed[0];
    let nat_hint = classify_stun_observations(&observed);
    (Some(first.to_string()), nat_hint)
}

async fn resolve_stun_batch(servers: &[&'static str], phys_if: Option<u32>) -> Vec<SocketAddr> {
    let mut resolve_set = tokio::task::JoinSet::new();
    for &server in servers {
        resolve_set.spawn(async move { resolve_host_port_ipv4(server, phys_if).await });
    }
    let mut targets: Vec<SocketAddr> = Vec::new();
    let _ = timeout(Duration::from_millis(2000), async {
        while let Some(res) = resolve_set.join_next().await {
            if let Ok(Some(addr)) = res {
                if !targets.contains(&addr) {
                    targets.push(addr);
                }
            }
        }
    })
    .await;
    resolve_set.abort_all();
    targets
}

async fn send_and_collect_stun(
    sock: &UdpSocket,
    targets: &[SocketAddr],
    wait_budget: Duration,
) -> Vec<SocketAddr> {
    let mut pending_tx_ids: Vec<[u8; 12]> = Vec::with_capacity(targets.len());
    for &target in targets {
        let (req, tx_id) = build_stun_binding_request();
        if sock.send_to(&req, target).await.is_ok() {
            pending_tx_ids.push(tx_id);
        }
    }

    let mut observed: Vec<SocketAddr> = Vec::new();
    let deadline = Instant::now() + wait_budget;
    let mut buf = [0u8; 512];
    let mut transient_errors: u8 = 0;
    while !pending_tx_ids.is_empty() {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        match timeout(remaining, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _src))) => {
                if let Some((pos, mapped)) = pending_tx_ids
                    .iter()
                    .enumerate()
                    .find_map(|(i, tx_id)| {
                        parse_stun_binding_response(&buf[..n], tx_id).map(|m| (i, m))
                    })
                {
                    observed.push(mapped);
                    pending_tx_ids.remove(pos);
                }
            }
            Ok(Err(_)) => {
                transient_errors = transient_errors.saturating_add(1);
                if transient_errors >= 16 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    observed
}

pub fn classify_stun_observations(observed: &[SocketAddr]) -> String {
    if observed.is_empty() {
        return "公网探测无响应（将自动走节点中继）".to_string();
    }
    if observed.len() == 1 {
        return "已获取公网映射（单点响应）".to_string();
    }
    let first = observed[0];
    if observed.iter().all(|a| *a == first) {
        "锥型 NAT（支持 P2P 直连）".to_string()
    } else if observed.iter().any(|a| a.ip() != first.ip()) {
        "多出口 / 路由代理分流（建议路由器放行 UDP 3478/11010 直连）".to_string()
    } else {
        "对称型 NAT（自动走节点中继）".to_string()
    }
}

/// True if an IPv6 address is a real public global unicast address (`2000::/3`),
/// excluding Teredo (`2001:0000::/32`) and RFC 3849 documentation (`2001:0db8::/32`).
pub fn is_public_global_ipv6(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    if (seg[0] & 0xe000) != 0x2000 {
        return false;
    }
    // Exclude Teredo (2001:0000::/32) and documentation (2001:0db8::/32)
    if seg[0] == 0x2001 && (seg[1] == 0x0000 || seg[1] == 0x0db8) {
        return false;
    }
    true
}

/// True if an IPv4 address belongs to the `198.18.0.0/15` proxy Fake-IP / benchmark range.
pub fn is_proxy_fake_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 198 && (o[1] == 18 || o[1] == 19)
}

#[cfg(windows)]
fn utf16_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while len < 260 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

#[cfg(windows)]
fn is_virtual_or_proxy_adapter_name(friendly: &str, desc: &str) -> bool {
    let f = friendly.to_ascii_lowercase();
    let d = desc.to_ascii_lowercase();
    const KEYWORDS: &[&str] = &[
        "lanlink",
        "easytier",
        "flclash",
        "clash",
        "mihomo",
        "wintun",
        "wireguard",
        "zerotier",
        "tailscale",
        "sing-box",
        "v2ray",
        "nekoray",
        "tun2socks",
        "hyper-v",
        "vmware",
        "virtualbox",
        "loopback",
        "wsl",
    ];
    KEYWORDS.iter().any(|k| f.contains(k) || d.contains(k))
}

/// Enumerate real public global IPv6 addresses directly from UP physical adapters so
/// FlClash/Clash TUN's ULA (`fdfe::`) default route never hides the host's real ISP IPv6.
pub fn enumerate_global_ipv6_addrs() -> Vec<Ipv6Addr> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
            GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
        };
        use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
        use windows_sys::Win32::Networking::WinSock::{AF_INET6, SOCKADDR_IN6};

        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 16384;
        let mut buf: Vec<u64> = vec![0u64; (size as usize).div_ceil(8)];
        let mut ret = ERROR_BUFFER_OVERFLOW;
        for _ in 0..3 {
            buf.resize((size.max(4096) as usize).div_ceil(8), 0);
            size = (buf.len() * 8) as u32;
            ret = unsafe {
                GetAdaptersAddresses(
                    AF_INET6 as u32,
                    flags,
                    std::ptr::null(),
                    buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                    &mut size,
                )
            };
            if ret != ERROR_BUFFER_OVERFLOW {
                break;
            }
        }
        if ret != 0 {
            return Vec::new();
        }

        let mut out = BTreeSet::new();
        let mut ptr = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !ptr.is_null() {
            let adapter = unsafe { &*ptr };
            // Skip non-UP adapters, software loopback (IfType == 24), and virtual/proxy TUNs
            if adapter.OperStatus == IfOperStatusUp && adapter.IfType != 24 {
                let friendly = utf16_ptr_to_string(adapter.FriendlyName);
                let desc = utf16_ptr_to_string(adapter.Description);
                if !is_virtual_or_proxy_adapter_name(&friendly, &desc) {
                    let mut ua = adapter.FirstUnicastAddress;
                    while !ua.is_null() {
                        let unicast = unsafe { &*ua };
                        let sa = unicast.Address.lpSockaddr;
                        if !sa.is_null()
                            && unicast.Address.iSockaddrLength
                                >= std::mem::size_of::<SOCKADDR_IN6>() as i32
                        {
                            let sa6 = unsafe { &*(sa as *const SOCKADDR_IN6) };
                            if sa6.sin6_family == AF_INET6 {
                                let bytes = unsafe { sa6.sin6_addr.u.Byte };
                                let ip6 = Ipv6Addr::from(bytes);
                                if is_public_global_ipv6(ip6) {
                                    out.insert(ip6);
                                }
                            }
                        }
                        ua = unicast.Next;
                    }
                }
            }
            ptr = adapter.Next;
        }
        out.into_iter().collect()
    }

    #[cfg(not(windows))]
    {
        let mut out = BTreeSet::new();
        if let Ok(content) = std::fs::read_to_string("/proc/net/if_inet6") {
            for line in content.lines() {
                let Some(hex_str) = line.split_whitespace().next() else {
                    continue;
                };
                if hex_str.len() != 32 {
                    continue;
                }
                let mut bytes = [0u8; 16];
                let mut ok = true;
                for (i, slot) in bytes.iter_mut().enumerate() {
                    if let Ok(b) = u8::from_str_radix(&hex_str[i * 2..i * 2 + 2], 16) {
                        *slot = b;
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    let ip6 = Ipv6Addr::from(bytes);
                    if is_public_global_ipv6(ip6) {
                        out.insert(ip6);
                    }
                }
            }
        }
        out.into_iter().collect()
    }
}

/// Find the primary UP physical IPv4 interface index on Windows (excluding FlClash/Clash TUN,
/// LanLink Wintun, loopback, and APIPA), so relay pings & STUN probes can bypass Clash TUN
/// via `IP_UNICAST_IF` and measure true end-to-end physical latency.
#[cfg(windows)]
fn find_physical_ipv4_ifindex_sync() -> Option<u32> {
    use std::collections::HashMap;
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_INSUFFICIENT_BUFFER};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GetIpForwardTable, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
        GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
        MIB_IPFORWARDTABLE,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let flags = GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER
        | GAA_FLAG_INCLUDE_GATEWAYS;
    let mut size: u32 = 16384;
    let mut buf: Vec<u64> = vec![0u64; (size as usize).div_ceil(8)];
    let mut ret = ERROR_BUFFER_OVERFLOW;
    for _ in 0..3 {
        buf.resize((size.max(4096) as usize).div_ceil(8), 0);
        size = (buf.len() * 8) as u32;
        ret = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                flags,
                std::ptr::null(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            )
        };
        if ret != ERROR_BUFFER_OVERFLOW {
            break;
        }
    }
    if ret != 0 {
        return None;
    }

    // Map physical_if_index -> (has_gateway, ipv4_metric)
    let mut physical_ifs: HashMap<u32, (bool, u32)> = HashMap::new();
    let mut ptr = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !ptr.is_null() {
        let adapter = unsafe { &*ptr };
        if adapter.OperStatus == IfOperStatusUp && adapter.IfType != 24 {
            let friendly = utf16_ptr_to_string(adapter.FriendlyName);
            let desc = utf16_ptr_to_string(adapter.Description);
            if !is_virtual_or_proxy_adapter_name(&friendly, &desc) {
                let if_index = unsafe { adapter.Anonymous1.Anonymous.IfIndex };
                let mut has_valid_v4 = false;
                let mut has_fake_v4 = false;
                let mut ua = adapter.FirstUnicastAddress;
                while !ua.is_null() {
                    let unicast = unsafe { &*ua };
                    let sa = unicast.Address.lpSockaddr;
                    if !sa.is_null()
                        && unicast.Address.iSockaddrLength
                            >= std::mem::size_of::<SOCKADDR_IN>() as i32
                    {
                        let sa4 = unsafe { &*(sa as *const SOCKADDR_IN) };
                        if sa4.sin_family == AF_INET {
                            let ip = Ipv4Addr::from(unsafe { sa4.sin_addr.S_un.S_addr }.to_ne_bytes());
                            if is_proxy_fake_ipv4(ip) {
                                has_fake_v4 = true;
                            } else if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local()
                            {
                                has_valid_v4 = true;
                            }
                        }
                    }
                    ua = unicast.Next;
                }
                if if_index != 0 && has_valid_v4 && !has_fake_v4 {
                    let has_gw = !adapter.FirstGatewayAddress.is_null();
                    physical_ifs.insert(if_index, (has_gw, adapter.Ipv4Metric));
                }
            }
        }
        ptr = adapter.Next;
    }

    if physical_ifs.is_empty() {
        return None;
    }

    // Prefer the physical adapter that has a 0.0.0.0/0 default route with lowest metric
    let mut fwd_size: u32 = 4096;
    let mut fwd_buf: Vec<u32> = Vec::new();
    let mut fwd_ret = ERROR_INSUFFICIENT_BUFFER;
    for _ in 0..3 {
        let words = (fwd_size as usize).div_ceil(4).max(16);
        fwd_buf.resize(words, 0);
        fwd_ret = unsafe {
            GetIpForwardTable(
                fwd_buf.as_mut_ptr() as *mut MIB_IPFORWARDTABLE,
                &mut fwd_size,
                0,
            )
        };
        if fwd_ret != ERROR_INSUFFICIENT_BUFFER {
            break;
        }
    }
    if fwd_ret == 0 {
        let table = fwd_buf.as_ptr() as *const MIB_IPFORWARDTABLE;
        let count = unsafe { (*table).dwNumEntries as usize };
        let rows = unsafe { (*table).table.as_ptr() };
        let mut best: Option<(u32, u32)> = None; // (metric, if_index)
        for i in 0..count {
            let row = unsafe { &*rows.add(i) };
            if row.dwForwardDest == 0 && row.dwForwardMask == 0 {
                if let Some(&(has_gw, if_metric)) = physical_ifs.get(&row.dwForwardIfIndex) {
                    let score = row
                        .dwForwardMetric1
                        .saturating_add(if_metric)
                        .saturating_add(if has_gw { 0 } else { 10_000 });
                    if best.is_none_or(|(m, _)| score < m) {
                        best = Some((score, row.dwForwardIfIndex));
                    }
                }
            }
        }
        if let Some((_, if_idx)) = best {
            return Some(if_idx);
        }
    }

    // Fallback: physical adapter with a gateway & lowest metric
    physical_ifs
        .into_iter()
        .min_by_key(|(_, (has_gw, metric))| (!has_gw, *metric))
        .map(|(idx, _)| idx)
}

async fn find_physical_ipv4_ifindex_if_proxy_tun() -> Option<u32> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(|| {
            let ips = enumerate_local_ipv4_addrs();
            if detect_proxy_tun_from_ips(&ips) {
                find_physical_ipv4_ifindex_sync()
            } else {
                None
            }
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn bind_raw_socket_ipv4_if(raw_sock: usize, if_index: u32) -> bool {
    use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP, IP_UNICAST_IF, SOCKET};
    // Windows IP_UNICAST_IF expects the interface index in network byte order (big-endian).
    let if_be = if_index.to_be();
    unsafe {
        setsockopt(
            raw_sock as SOCKET,
            IPPROTO_IP,
            IP_UNICAST_IF,
            (&if_be as *const u32).cast(),
            std::mem::size_of::<u32>() as i32,
        ) == 0
    }
}

fn bind_udp_ipv4_if(_sock: &UdpSocket, _if_index: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        let _ = bind_raw_socket_ipv4_if(_sock.as_raw_socket() as usize, _if_index);
    }
}

async fn connect_tcp_for_ping(addr: SocketAddr, phys_if: Option<u32>) -> std::io::Result<TcpStream> {
    #[cfg(windows)]
    if let (SocketAddr::V4(_), Some(if_idx)) = (addr, phys_if) {
        use std::os::windows::io::AsRawSocket;
        if let Ok(sock) = tokio::net::TcpSocket::new_v4() {
            if bind_raw_socket_ipv4_if(sock.as_raw_socket() as usize, if_idx) {
                return sock.connect(addr).await;
            }
        }
    }
    let _ = phys_if;
    TcpStream::connect(addr).await
}

/// Build an RFC 1035 DNS A-record query for `domain` so we can resolve real IPs directly
/// through the physical NIC whenever Clash/FlClash Fake-IP (`198.18.0.0/15`) intercepts system DNS.
pub fn build_dns_a_query(domain: &str, tx_id: u16) -> Option<Vec<u8>> {
    let trimmed = domain.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return None;
    }
    let mut pkt = Vec::with_capacity(trimmed.len() + 18);
    pkt.extend_from_slice(&tx_id.to_be_bytes());
    pkt.extend_from_slice(&[0x01, 0x00]); // Standard recursive query (RD=1)
    pkt.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // QDCOUNT=1
    for label in trimmed.split('.') {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            return None;
        }
        pkt.push(bytes.len() as u8);
        pkt.extend_from_slice(bytes);
    }
    pkt.push(0x00); // Root label
    pkt.extend_from_slice(&[0x00, 0x01]); // QTYPE = A (1)
    pkt.extend_from_slice(&[0x00, 0x01]); // QCLASS = IN (1)
    Some(pkt)
}

fn skip_dns_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    let mut steps = 0usize;
    while pos < buf.len() && steps < 64 {
        steps += 1;
        let len = buf[pos];
        if len == 0 {
            return Some(pos + 1);
        }
        if (len & 0xC0) == 0xC0 {
            return (pos + 2 <= buf.len()).then_some(pos + 2);
        }
        pos = pos.checked_add(1 + len as usize)?;
    }
    None
}

/// Returns true only for globally routable public IPv4 addresses safe for public relay bypass
/// (strictly excludes Fake-IP `198.18.0.0/15`, RFC1918 private, loopback, link-local `169.254/16`,
/// CGNAT `100.64/10`, multicast, broadcast, unspecified, and documentation ranges to block SSRF).
fn is_valid_public_relay_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let is_cgnat = o[0] == 100 && (o[1] & 0xC0) == 64;
    !is_proxy_fake_ipv4(ip)
        && !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_private()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && !ip.is_documentation()
        && !is_cgnat
}

/// Parse IPv4 A records from an RFC 1035 DNS response packet matching `expected_tx_id`.
pub fn parse_dns_a_response(buf: &[u8], expected_tx_id: u16) -> Vec<Ipv4Addr> {
    if buf.len() < 12 {
        return Vec::new();
    }
    let tx_id = u16::from_be_bytes([buf[0], buf[1]]);
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    // Must match tx_id, QR=1 (response), RCODE=0 (no error)
    if tx_id != expected_tx_id || (flags & 0x8000) == 0 || (flags & 0x000F) != 0 {
        return Vec::new();
    }
    let qdcount = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let ancount = u16::from_be_bytes([buf[6], buf[7]]) as usize;

    let mut pos = 12usize;
    for _ in 0..qdcount {
        let Some(next) = skip_dns_name(buf, pos) else {
            return Vec::new();
        };
        if next + 4 > buf.len() {
            return Vec::new();
        }
        pos = next + 4;
    }

    let mut out = Vec::new();
    for _ in 0..ancount {
        let Some(next) = skip_dns_name(buf, pos) else {
            break;
        };
        if next + 10 > buf.len() {
            break;
        }
        let rtype = u16::from_be_bytes([buf[next], buf[next + 1]]);
        let rclass = u16::from_be_bytes([buf[next + 2], buf[next + 3]]);
        let rdlen = u16::from_be_bytes([buf[next + 8], buf[next + 9]]) as usize;
        let rdata_start = next + 10;
        let rdata_end = rdata_start.saturating_add(rdlen);
        if rdata_end > buf.len() {
            break;
        }
        if rtype == 1 && rclass == 1 && rdlen == 4 {
            let ip = Ipv4Addr::new(
                buf[rdata_start],
                buf[rdata_start + 1],
                buf[rdata_start + 2],
                buf[rdata_start + 3],
            );
            if is_valid_public_relay_ipv4(ip) && !out.contains(&ip) {
                out.push(ip);
            }
        }
        pos = rdata_end;
    }
    out
}

/// Returns true if an RFC 1035 DNS A response packet contains at least one Fake-IP (`198.18.0.0/15`),
/// indicating that UDP:53 itself is being intercepted by an upstream router/proxy.
fn dns_response_has_fake_ipv4(buf: &[u8], expected_tx_id: u16) -> bool {
    if buf.len() < 12 {
        return false;
    }
    let tx_id = u16::from_be_bytes([buf[0], buf[1]]);
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    if tx_id != expected_tx_id || (flags & 0x8000) == 0 || (flags & 0x000F) != 0 {
        return false;
    }
    let qdcount = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let ancount = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let mut pos = 12usize;
    for _ in 0..qdcount {
        let Some(next) = skip_dns_name(buf, pos) else {
            return false;
        };
        if next + 4 > buf.len() {
            return false;
        }
        pos = next + 4;
    }
    for _ in 0..ancount {
        let Some(next) = skip_dns_name(buf, pos) else {
            break;
        };
        if next + 10 > buf.len() {
            break;
        }
        let rtype = u16::from_be_bytes([buf[next], buf[next + 1]]);
        let rclass = u16::from_be_bytes([buf[next + 2], buf[next + 3]]);
        let rdlen = u16::from_be_bytes([buf[next + 8], buf[next + 9]]) as usize;
        let rdata_start = next + 10;
        let rdata_end = rdata_start.saturating_add(rdlen);
        if rdata_end > buf.len() {
            break;
        }
        if rtype == 1 && rclass == 1 && rdlen == 4 {
            let ip = Ipv4Addr::new(
                buf[rdata_start],
                buf[rdata_start + 1],
                buf[rdata_start + 2],
                buf[rdata_start + 3],
            );
            if is_proxy_fake_ipv4(ip) {
                return true;
            }
        }
        pos = rdata_end;
    }
    false
}

/// Resolve a domain's real IPv4 A records directly via AliDNS / DNSPod over UDP (bypassing Clash Fake-IP).
/// Immediately aborts if the router hijacks UDP:53 and replies with a Fake-IP so DoH runs without a 1.5s stall!
async fn resolve_ipv4_direct_dns(domain: &str, phys_if: Option<u32>) -> Vec<Ipv4Addr> {
    const DNS_SERVERS: &[SocketAddr] = &[
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(223, 5, 5, 5)), 53),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(119, 29, 29, 29)), 53),
    ];
    let tx_id: u16 = rand::random();
    let Some(query) = build_dns_a_query(domain, tx_id) else {
        return Vec::new();
    };
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return Vec::new();
    };
    if let Some(if_idx) = phys_if {
        bind_udp_ipv4_if(&sock, if_idx);
    }
    for &srv in DNS_SERVERS {
        let _ = sock.send_to(&query, srv).await;
    }
    let deadline = Instant::now() + Duration::from_millis(1200);
    let mut buf = [0u8; 512];
    while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
        if rem.is_zero() {
            break;
        }
        match timeout(rem, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, src))) if DNS_SERVERS.contains(&src) => {
                let ips = parse_dns_a_response(&buf[..n], tx_id);
                if !ips.is_empty() {
                    return ips;
                }
                if dns_response_has_fake_ipv4(&buf[..n], tx_id) {
                    // Upstream router is intercepting UDP:53 itself; remember briefly & fall back to HTTPS DoH immediately!
                    mark_udp53_hijacked();
                    break;
                }
            }
            Ok(Ok(_)) => continue,
            _ => break,
        }
    }
    Vec::new()
}

fn is_safe_dns_hostname(domain: &str) -> bool {
    let trimmed = domain.trim().trim_end_matches('.');
    !trimmed.is_empty()
        && trimmed.len() <= 253
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

/// Parse IPv4 A records from RFC 8484 JSON DoH responses (`https://223.5.5.5/resolve`, `https://1.12.12.12/resolve`).
pub fn parse_doh_json_a_records(body: &str) -> Vec<Ipv4Addr> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(answers) = val.get("Answer").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ans in answers {
        if ans.get("type").and_then(|t| t.as_u64()) != Some(1) {
            continue;
        }
        if let Some(ip_str) = ans.get("data").and_then(|d| d.as_str()) {
            if let Ok(ip) = ip_str.trim().parse::<Ipv4Addr>() {
                if is_valid_public_relay_ipv4(ip) && !out.contains(&ip) {
                    out.push(ip);
                }
            }
        }
    }
    out
}

/// Resolve a domain's real IPv4 A records via AliDNS / DNSPod DoH over HTTPS (`223.5.5.5` / `1.12.12.12`).
/// Because both endpoints are China IPv4 addresses on port 443, they bypass router UDP:53 hijacking
/// AND hit `GEOIP,CN,DIRECT` automatically on OpenClash / Mihomo / Nikki / PassWall routers!
async fn resolve_ipv4_via_doh(domain: &str) -> Vec<Ipv4Addr> {
    if !is_safe_dns_hostname(domain) {
        return Vec::new();
    }
    let clean = domain.trim().trim_end_matches('.').to_string();
    let urls = [
        format!("https://223.5.5.5/resolve?name={clean}&type=A"),
        format!("https://1.12.12.12/resolve?name={clean}&type=A"),
    ];
    let mut set = tokio::task::JoinSet::new();
    for url in urls {
        set.spawn(async move {
            let res = timeout(
                Duration::from_millis(2400),
                tokio::task::spawn_blocking(move || -> Option<Vec<Ipv4Addr>> {
                    let agent = ureq::AgentBuilder::new()
                        .timeout_connect(Duration::from_millis(1400))
                        .timeout(Duration::from_millis(2200))
                        .build();
                    let resp = agent
                        .get(&url)
                        .set("Accept", "application/dns-json")
                        .call()
                        .ok()?;
                    let text = resp.into_string().ok()?;
                    let ips = parse_doh_json_a_records(&text);
                    (!ips.is_empty()).then_some(ips)
                }),
            )
            .await;
            res.ok().and_then(|r| r.ok()).flatten()
        });
    }
    while let Some(res) = set.join_next().await {
        if let Ok(Some(ips)) = res {
            set.abort_all();
            return ips;
        }
    }
    tracing::warn!("DoH Fake-IP bypass resolution failed for domain `{clean}`");
    Vec::new()
}

/// Parse IPv6 AAAA records from RFC 8484 JSON DoH responses (`https://223.5.5.5/resolve`, `https://1.12.12.12/resolve`).
/// Filters strictly to global routable IPv6 (`2000::/3`, rejecting loopback/ULA/link-local/Teredo).
pub fn parse_doh_json_aaaa_records(body: &str) -> Vec<Ipv6Addr> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(answers) = val.get("Answer").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ans in answers {
        if ans.get("type").and_then(|t| t.as_u64()) != Some(28) {
            continue;
        }
        if let Some(ip_str) = ans.get("data").and_then(|d| d.as_str()) {
            if let Ok(ip) = ip_str.trim().parse::<Ipv6Addr>() {
                if is_public_global_ipv6(ip) && !out.contains(&ip) {
                    out.push(ip);
                }
            }
        }
    }
    out
}

/// Resolve a domain's real global IPv6 AAAA records via AliDNS / DNSPod DoH over HTTPS.
pub async fn resolve_ipv6_via_doh(domain: &str) -> Vec<Ipv6Addr> {
    if !is_safe_dns_hostname(domain) {
        return Vec::new();
    }
    let clean = domain.trim().trim_end_matches('.').to_string();
    let urls = [
        format!("https://223.5.5.5/resolve?name={clean}&type=AAAA"),
        format!("https://1.12.12.12/resolve?name={clean}&type=AAAA"),
    ];
    let mut set = tokio::task::JoinSet::new();
    for url in urls {
        set.spawn(async move {
            let res = timeout(
                Duration::from_millis(2400),
                tokio::task::spawn_blocking(move || -> Option<Vec<Ipv6Addr>> {
                    let agent = ureq::AgentBuilder::new()
                        .timeout_connect(Duration::from_millis(1400))
                        .timeout(Duration::from_millis(2200))
                        .build();
                    let resp = agent
                        .get(&url)
                        .set("Accept", "application/dns-json")
                        .call()
                        .ok()?;
                    let text = resp.into_string().ok()?;
                    let ips = parse_doh_json_aaaa_records(&text);
                    (!ips.is_empty()).then_some(ips)
                }),
            )
            .await;
            res.ok().and_then(|r| r.ok()).flatten()
        });
    }
    while let Some(res) = set.join_next().await {
        if let Ok(Some(ips)) = res {
            set.abort_all();
            return ips;
        }
    }
    Vec::new()
}

/// Lightweight, zero-packet OS routing probe returning the current default outbound IPv4 address.
/// Used by the session watchdog to detect Wi-Fi <-> Ethernet or DHCP IP transitions.
pub fn detect_default_outbound_ipv4() -> Option<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("223.5.5.5:80").ok()?;
    match sock.local_addr().ok()? {
        SocketAddr::V4(v4) if !v4.ip().is_unspecified() && !v4.ip().is_loopback() => {
            Some(*v4.ip())
        }
        _ => None,
    }
}

/// Build an RFC 9000 QUIC Version Negotiation probe (1200-byte Long Header Initial with GREASE
/// version `0x0a0a0a0a`). Any compliant QUIC server (including EasyTier's Quinn listener)
/// replies immediately with a Version Negotiation packet regardless of TLS certificate.
pub fn build_quic_version_probe(dcid: [u8; 8], scid: [u8; 8]) -> [u8; 1200] {
    let mut pkt = [0u8; 1200];
    pkt[0] = 0xC0; // Long Header (1) | Fixed Bit (1) | Initial (00)
    pkt[1..5].copy_from_slice(&[0x0a, 0x0a, 0x0a, 0x0a]); // RFC 9000 GREASE version
    pkt[5] = 8; // DCID length
    pkt[6..14].copy_from_slice(&dcid);
    pkt[14] = 8; // SCID length
    pkt[15..23].copy_from_slice(&scid);
    pkt
}

/// Verify an RFC 9000 QUIC Version Negotiation reply matching our probe's DCID/SCID.
pub fn is_valid_quic_version_negotiation(
    pkt: &[u8],
    expected_dcid: [u8; 8],
    expected_scid: [u8; 8],
) -> bool {
    if pkt.len() < 27 {
        return false;
    }
    // Long header bit set + version == 0x00000000
    if (pkt[0] & 0x80) == 0 || pkt[1..5] != [0, 0, 0, 0] {
        return false;
    }
    // Server swaps DCID/SCID: reply DCID == our SCID, reply SCID == our DCID
    let dcid_len = pkt[5] as usize;
    if dcid_len != 8 || pkt.len() < 6 + dcid_len + 1 {
        return false;
    }
    if pkt[6..14] != expected_scid {
        return false;
    }
    let scid_len = pkt[14] as usize;
    if scid_len != 8 || pkt.len() < 23 + 4 {
        return false;
    }
    pkt[15..23] == expected_dcid && (pkt.len() - 23).is_multiple_of(4)
}

async fn probe_quic_addr(addr: SocketAddr, phys_if: Option<u32>) -> Option<f64> {
    let bind_addr = match addr {
        SocketAddr::V4(_) => "0.0.0.0:0",
        SocketAddr::V6(_) => "[::]:0",
    };
    let sock = UdpSocket::bind(bind_addr).await.ok()?;
    if let (SocketAddr::V4(_), Some(if_idx)) = (addr, phys_if) {
        bind_udp_ipv4_if(&sock, if_idx);
    }
    let dcid: [u8; 8] = rand::random();
    let scid: [u8; 8] = rand::random();
    let probe = build_quic_version_probe(dcid, scid);
    let mut buf = [0u8; 1500];
    let start = Instant::now();
    sock.send_to(&probe, addr).await.ok()?;
    let deadline = Instant::now() + Duration::from_millis(1600);
    while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
        if rem.is_zero() {
            break;
        }
        match timeout(rem, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, src))) if src == addr => {
                if is_valid_quic_version_negotiation(&buf[..n], dcid, scid) {
                    return Some(start.elapsed().as_secs_f64() * 1000.0);
                }
            }
            Ok(Ok(_)) => continue,
            _ => break,
        }
    }
    None
}

const BYPASS_DNS_CACHE_TTL: Duration = Duration::from_secs(90);

type BypassDnsCacheMap = HashMap<(String, Option<u32>), (Instant, Vec<Ipv4Addr>)>;

fn bypass_dns_cache() -> &'static Mutex<BypassDnsCacheMap> {
    static CACHE: OnceLock<Mutex<BypassDnsCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn udp53_hijacked_cell() -> &'static Mutex<Option<Instant>> {
    static CELL: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

/// Clear cached Fake-IP bypass DNS entries & UDP:53 hijack hint (e.g. on network switch).
pub fn invalidate_bypass_dns_cache() {
    if let Ok(mut guard) = bypass_dns_cache().lock() {
        guard.clear();
    }
    if let Ok(mut guard) = udp53_hijacked_cell().lock() {
        *guard = None;
    }
}

fn mark_udp53_hijacked() {
    if let Ok(mut guard) = udp53_hijacked_cell().lock() {
        *guard = Some(Instant::now());
    }
}

fn is_udp53_recently_hijacked() -> bool {
    udp53_hijacked_cell()
        .lock()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|t| t.elapsed() < BYPASS_DNS_CACHE_TTL)
}

/// Resolve a domain's real IPv4 bypassing both local proxy TUNs and upstream router Fake-IP / UDP:53 hijacks.
/// Uses a short-lived 90-second in-memory cache keyed by `(domain, phys_if)` and skips redundant UDP:53 probes
/// once router UDP:53 hijacking is detected.
pub async fn resolve_ipv4_bypass_fake_ip(domain: &str, phys_if: Option<u32>) -> Vec<Ipv4Addr> {
    let key = (
        domain.trim().trim_end_matches('.').to_ascii_lowercase(),
        phys_if,
    );
    if let Ok(guard) = bypass_dns_cache().lock() {
        if let Some((ts, ips)) = guard.get(&key) {
            if ts.elapsed() < BYPASS_DNS_CACHE_TTL && !ips.is_empty() {
                return ips.clone();
            }
        }
    }

    let resolved = if is_udp53_recently_hijacked() {
        let doh = resolve_ipv4_via_doh(domain).await;
        if !doh.is_empty() {
            doh
        } else {
            resolve_ipv4_direct_dns(domain, phys_if).await
        }
    } else {
        let direct = resolve_ipv4_direct_dns(domain, phys_if).await;
        if !direct.is_empty() {
            direct
        } else {
            resolve_ipv4_via_doh(domain).await
        }
    };

    if !resolved.is_empty() {
        if let Ok(mut guard) = bypass_dns_cache().lock() {
            if guard.len() >= 64 {
                guard.retain(|_, (ts, _)| ts.elapsed() < BYPASS_DNS_CACHE_TTL);
                if guard.len() >= 64 {
                    guard.clear();
                }
            }
            guard.insert(key, (Instant::now(), resolved.clone()));
        }
    }
    resolved
}

/// Inspect EasyTier peer URIs before launching `easytier-core`:
/// For `tcp://` or `udp://` domain URIs, if system DNS returns a Clash/Mihomo Fake-IP (`198.18.0.0/15`)
/// or fails to resolve, pre-resolve the real IPv4 via direct DNS / DoH and substitute `<scheme>://<ip>:<port>`.
/// This allows domestic EasyTier relays (whose `.top`/`.net`/`.xyz` domains are missing from `geosite:cn`)
/// to bypass router Fake-IP hijacking and match `GEOIP,CN,DIRECT` automatically without manual router edits!
/// Returns `(effective_uris, Vec<(original_uri, resolved_uri)>)`.
pub async fn pre_resolve_fake_ip_peer_uris(
    uris: &[String],
) -> (Vec<String>, Vec<(String, String)>) {
    let phys_if = find_physical_ipv4_ifindex_if_proxy_tun().await;
    let mut set = tokio::task::JoinSet::new();

    for (idx, raw_uri) in uris.iter().enumerate() {
        let uri = raw_uri.trim().to_string();
        set.spawn(async move {
            let Some((scheme, rest)) = uri.split_once("://") else {
                return (idx, uri, None);
            };
            let scheme_lower = scheme.to_ascii_lowercase();
            // Only substitute IP for raw TCP/UDP (preserve hostname for WSS/WS TLS SNI & HTTP Host)
            if !matches!(scheme_lower.as_str(), "tcp" | "udp") {
                return (idx, uri, None);
            }
            let host_port = rest.split('/').next().unwrap_or(rest);
            let Some((host, port)) = split_host_and_port(host_port) else {
                return (idx, uri, None);
            };
            if host.parse::<IpAddr>().is_ok() || !is_safe_dns_hostname(host) {
                return (idx, uri, None);
            }

            let sys_addrs: Vec<SocketAddr> =
                match timeout(Duration::from_millis(1200), tokio::net::lookup_host(host_port)).await
                {
                    Ok(Ok(iter)) => iter.collect(),
                    _ => Vec::new(),
                };
            let has_fake_ip = sys_addrs
                .iter()
                .any(|a| matches!(a.ip(), IpAddr::V4(v4) if is_proxy_fake_ipv4(v4)));
            // Only bypass DNS when system DNS returned a Fake-IP (`198.18.0.0/15`) or failed completely,
            // avoiding extra latency when local/router DNS already resolves cleanly.
            let needs_bypass = has_fake_ip || sys_addrs.is_empty();

            if !needs_bypass {
                return (idx, uri, None);
            }

            let real_ips = resolve_ipv4_bypass_fake_ip(host, phys_if).await;
            if let Some(real_ip) = real_ips.into_iter().next() {
                let suffix = rest.find('/').map(|p| &rest[p..]).unwrap_or("");
                let rewritten = format!("{scheme_lower}://{real_ip}:{port}{suffix}");
                return (idx, rewritten.clone(), Some((uri, rewritten)));
            }
            (idx, uri, None)
        });
    }

    struct ResolvedPeerItem {
        idx: usize,
        effective_uri: String,
        rewritten: Option<(String, String)>,
    }

    let mut ordered: Vec<ResolvedPeerItem> = Vec::with_capacity(uris.len());
    // Hard overall budget so pre-resolution can never stall session_op_lock
    let _ = timeout(Duration::from_millis(3200), async {
        while let Some(res) = set.join_next().await {
            if let Ok((idx, effective_uri, rewritten)) = res {
                ordered.push(ResolvedPeerItem {
                    idx,
                    effective_uri,
                    rewritten,
                });
            }
        }
    })
    .await;
    set.abort_all();

    // Fill any timed-out entries with their original URI so no relay is dropped
    for (idx, raw_uri) in uris.iter().enumerate() {
        if !ordered.iter().any(|item| item.idx == idx) {
            ordered.push(ResolvedPeerItem {
                idx,
                effective_uri: raw_uri.trim().to_string(),
                rewritten: None,
            });
        }
    }
    ordered.sort_by_key(|item| item.idx);

    let mut effective = Vec::with_capacity(ordered.len());
    let mut rewritten_pairs = Vec::new();
    for item in ordered {
        if !effective.contains(&item.effective_uri) {
            effective.push(item.effective_uri);
        }
        if let Some(p) = item.rewritten {
            rewritten_pairs.push(p);
        }
    }
    (effective, rewritten_pairs)
}

/// Detect whether the upstream router is returning Clash/Mihomo/sing-box Fake-IP (`198.18.0.0/15`)
/// via system DNS even when no local proxy TUN adapter is present on the host OS.
pub async fn detect_router_fake_ip_dns() -> bool {
    const PROBE_DOMAINS: &[&str] = &["et1.fuis.top:11010", "github.com:443"];
    for target in PROBE_DOMAINS {
        if let Ok(Ok(iter)) =
            timeout(Duration::from_millis(1200), tokio::net::lookup_host(*target)).await
        {
            if iter
                .into_iter()
                .any(|a| matches!(a.ip(), IpAddr::V4(v4) if is_proxy_fake_ipv4(v4)))
            {
                return true;
            }
        }
    }
    false
}

fn split_host_and_port(host_port: &str) -> Option<(&str, u16)> {
    if let Some(rest) = host_port.strip_prefix('[') {
        let (host, port_part) = rest.split_once("]:")?;
        let port = port_part.parse::<u16>().ok()?;
        return Some((host, port));
    }
    let (host, port_str) = host_port.rsplit_once(':')?;
    let port = port_str.parse::<u16>().ok()?;
    Some((host, port))
}

async fn resolve_host_port_ipv4(host_port: &str, phys_if: Option<u32>) -> Option<SocketAddr> {
    if let Some((host, port)) = split_host_and_port(host_port) {
        if let Ok(ip) = host.parse::<Ipv4Addr>() {
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }
        if phys_if.is_some() {
            let direct = resolve_ipv4_bypass_fake_ip(host, phys_if).await;
            if let Some(ip) = direct.into_iter().next() {
                return Some(SocketAddr::new(IpAddr::V4(ip), port));
            }
        }
    }
    let addrs: Vec<SocketAddr> =
        match timeout(Duration::from_millis(1800), tokio::net::lookup_host(host_port)).await {
            Ok(Ok(iter)) => iter.collect(),
            _ => Vec::new(),
        };
    if let Some(real) = addrs
        .iter()
        .copied()
        .find(|a| matches!(a.ip(), IpAddr::V4(v4) if !is_proxy_fake_ipv4(v4)))
    {
        return Some(real);
    }
    if let Some((host, port)) = split_host_and_port(host_port) {
        if let Some(ip) = resolve_ipv4_bypass_fake_ip(host, phys_if)
            .await
            .into_iter()
            .next()
        {
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }
    }
    None
}

/// Detect local outbound IPv4 and global IPv6 without transmitting any packets.
/// Preserves the OS default outbound IPv6 FIRST in `local_ipv6s` (so desktop UI displays a single
/// canonical primary IPv6), then appends any additional UP physical adapters' global IPv6 addresses
/// so FlClash/Clash TUN ULA routes (`fdfe::`) never mask the host's real public IPv6 capability.
pub async fn detect_local_ips() -> (Vec<String>, Vec<String>, bool) {
    let mut v4 = Vec::new();
    let mut v6: Vec<String> = Vec::new();

    if let Ok(s) = UdpSocket::bind("0.0.0.0:0").await {
        if s.connect("223.5.5.5:53").await.is_ok() {
            if let Ok(local) = s.local_addr() {
                if !local.ip().is_unspecified() && !local.ip().is_loopback() {
                    v4.push(local.ip().to_string());
                }
            }
        }
    }

    if let Ok(s) = UdpSocket::bind("[::]:0").await {
        if s.connect("[2400:3200::1]:53").await.is_ok() {
            if let Ok(local) = s.local_addr() {
                if let IpAddr::V6(ip6) = local.ip() {
                    if is_public_global_ipv6(ip6) {
                        v6.push(ip6.to_string());
                    }
                }
            }
        }
    }

    if let Ok(adapter_v6s) = tokio::task::spawn_blocking(enumerate_global_ipv6_addrs).await {
        for ip6 in adapter_v6s {
            let s = ip6.to_string();
            if !v6.contains(&s) {
                v6.push(s);
            }
        }
    }

    let has_public_v6 = !v6.is_empty();
    (v4, v6, has_public_v6)
}

/// Probe reachability and real RTT (in ms) of an EasyTier relay URI.
/// - Separates DNS resolution from transport handshake timing.
/// - When FlClash/Clash TUN (`198.18.0.0/15`) is detected on Windows, resolves domains via direct
///   UDP DNS and binds TCP probes to the physical NIC via `IP_UNICAST_IF`, preventing Fake-IP /
///   local TUN SYN-ACK interception from reporting bogus `1ms` latencies!
/// - For TCP/WS/WSS: takes the median of up to 3 TCP handshakes to the resolved endpoint to eliminate jitter.
/// - For UDP/WG/QUIC: verifies DNS resolution cleanly without reporting a fake 0ms local `connect()` latency.
pub async fn ping_relay_uri(uri: &str) -> (bool, Option<f64>) {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return (false, None);
    };
    let scheme = scheme.to_ascii_lowercase();
    let host_port = rest.split('/').next().unwrap_or(rest);

    let phys_if = find_physical_ipv4_ifindex_if_proxy_tun().await;

    // 1. Resolve target addresses (bypassing local & router Fake-IP via direct DNS + DoH when needed)
    let mut addrs: Vec<SocketAddr> = Vec::new();
    if let Some((host, port)) = split_host_and_port(host_port) {
        if let Ok(ip) = host.parse::<IpAddr>() {
            addrs.push(SocketAddr::new(ip, port));
        } else if phys_if.is_some() {
            let direct_v4 = resolve_ipv4_bypass_fake_ip(host, phys_if).await;
            for ip in direct_v4 {
                addrs.push(SocketAddr::new(IpAddr::V4(ip), port));
            }
        }
    }
    if addrs.is_empty() {
        if let Ok(Ok(iter)) = timeout(Duration::from_secs(3), tokio::net::lookup_host(host_port)).await
        {
            addrs = iter.collect();
        }
        // If system DNS returned any Clash Fake-IP (`198.18.0.0/15`) or failed, bypass via direct DNS + DoH
        let has_fake = addrs.is_empty()
            || addrs
                .iter()
                .any(|a| matches!(a.ip(), IpAddr::V4(v4) if is_proxy_fake_ipv4(v4)));
        if has_fake {
            if let Some((host, port)) = split_host_and_port(host_port) {
                let (direct_v4, direct_v6) = tokio::join!(
                    resolve_ipv4_bypass_fake_ip(host, phys_if),
                    resolve_ipv6_via_doh(host)
                );
                let mut resolved: Vec<SocketAddr> = direct_v4
                    .into_iter()
                    .map(|ip| SocketAddr::new(IpAddr::V4(ip), port))
                    .collect();
                for ip6 in direct_v6 {
                    resolved.push(SocketAddr::new(IpAddr::V6(ip6), port));
                }
                if !resolved.is_empty() {
                    addrs = resolved;
                }
            }
        }
    }
    if addrs.is_empty() {
        return (false, None);
    }

    if matches!(scheme.as_str(), "tcp" | "ws" | "wss") {
        // Prefer real non-Fake-IP IPv4 first so RTT reflects the physical direct route
        let mut ordered = addrs;
        ordered.sort_by_key(|a| match a.ip() {
            IpAddr::V4(v4) if !is_proxy_fake_ipv4(v4) => 0,
            IpAddr::V6(_) => 1,
            IpAddr::V4(_) => 2,
        });

        let mut target: Option<SocketAddr> = None;
        let mut samples = Vec::with_capacity(3);

        for addr in &ordered {
            let start = Instant::now();
            if let Ok(Ok(stream)) = timeout(
                Duration::from_millis(2500),
                connect_tcp_for_ping(*addr, phys_if),
            )
            .await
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

        // A TCP SYN-ACK from a Fake-IP (`198.18.0.0/15`) is a local/router proxy fake handshake
        // that blackholes EasyTier traffic — never report it as reachable!
        if matches!(chosen.ip(), IpAddr::V4(v4) if is_proxy_fake_ipv4(v4)) {
            return (false, None);
        }

        // Take 2 more quick samples against the winning address and return the median
        for _ in 0..2 {
            let start = Instant::now();
            if let Ok(Ok(stream)) = timeout(
                Duration::from_millis(2000),
                connect_tcp_for_ping(chosen, phys_if),
            )
            .await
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
    } else if scheme == "quic" {
        let mut ordered = addrs;
        ordered.sort_by_key(|a| match a.ip() {
            IpAddr::V4(v4) if !is_proxy_fake_ipv4(v4) => 0,
            IpAddr::V6(_) => 1,
            IpAddr::V4(_) => 2,
        });
        let mut chosen: Option<SocketAddr> = None;
        let mut samples = Vec::with_capacity(3);
        for addr in &ordered {
            if matches!(addr.ip(), IpAddr::V4(v4) if is_proxy_fake_ipv4(v4)) {
                continue;
            }
            if let Some(rtt) = probe_quic_addr(*addr, phys_if).await {
                chosen = Some(*addr);
                samples.push(rtt);
                break;
            }
        }
        let Some(target) = chosen else {
            return (false, None);
        };
        for _ in 0..2 {
            if let Some(rtt) = probe_quic_addr(target, phys_if).await {
                samples.push(rtt);
            }
        }
        samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = samples[samples.len() / 2];
        let rounded = (median * 10.0).round() / 10.0;
        let clean = if !target.ip().is_loopback() && rounded < 1.0 {
            1.0
        } else {
            rounded
        };
        (true, Some(clean))
    } else {
        // Raw UDP and WireGuard relays intentionally drop unauthenticated probes.
        // Mark as DNS-resolved/ready with `None` RTT so UI shows "UDP 就绪" instead of a fake 0ms reading.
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
    #[cfg(target_os = "android")]
    {
        // Android TUN mode uses standard user-consented VpnService (no root/UAC needed).
        true
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        // Inspect kernel-reported effective UID from /proc/self/status (never trust spoofable USER env var).
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    let mut cols = rest.split_whitespace();
                    let _ruid = cols.next();
                    let euid = cols.next();
                    return euid == Some("0");
                }
            }
        }
        false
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

    #[cfg(target_os = "android")]
    {
        let mut out = BTreeSet::new();
        unsafe {
            let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
            if libc::getifaddrs(&mut ifap) == 0 && !ifap.is_null() {
                let mut cur = ifap;
                while !cur.is_null() {
                    let ifa = &*cur;
                    let is_up = (ifa.ifa_flags as i32 & libc::IFF_UP) != 0;
                    if is_up
                        && !ifa.ifa_addr.is_null()
                        && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET
                    {
                        let sa = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                        let ip = Ipv4Addr::from(u32::from_be(sa.sin_addr.s_addr));
                        let mask = if !ifa.ifa_netmask.is_null()
                            && (*ifa.ifa_netmask).sa_family as i32 == libc::AF_INET
                        {
                            let nm = &*(ifa.ifa_netmask as *const libc::sockaddr_in);
                            let m = Ipv4Addr::from(u32::from_be(nm.sin_addr.s_addr));
                            if u32::from(m) == 0 {
                                Ipv4Addr::new(255, 255, 255, 0)
                            } else {
                                m
                            }
                        } else {
                            Ipv4Addr::new(255, 255, 255, 0)
                        };
                        if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                            out.insert(Ipv4Network { ip, mask });
                        }
                    }
                    cur = ifa.ifa_next;
                }
                libc::freeifaddrs(ifap);
            }
        }
        out.into_iter().collect()
    }

    #[cfg(all(not(windows), not(target_os = "android")))]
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

/// Strictly validate and normalize an RFC1918 private IPv4 CIDR (e.g. `192.168.1.55/24` -> `192.168.1.0/24`).
/// Guarantees that BOTH the network address and broadcast address stay completely inside the same
/// RFC1918 block (`10.0.0.0/8`, `172.16.0.0/12`, or `192.168.0.0/16`), making `0.0.0.0/0`,
/// public IP ranges, CGNAT, loopback, link-local, and `198.18.0.0/15` proxy TUN ranges impossible.
pub fn validate_and_normalize_private_cidr(
    raw: &str,
    min_prefix: u8,
    max_prefix: u8,
) -> Result<(Ipv4Addr, u8, String), String> {
    let trimmed = raw.trim();
    let Some((ip_part, prefix_part)) = trimmed.split_once('/') else {
        return Err(format!(
            "网段格式无效：`{trimmed}`（请使用 CIDR 格式，例如 192.168.1.0/24）"
        ));
    };
    let ip: Ipv4Addr = ip_part
        .trim()
        .parse()
        .map_err(|_| format!("网段 IP 无效：`{trimmed}`"))?;
    let prefix: u8 = prefix_part
        .trim()
        .parse()
        .map_err(|_| format!("网段掩码长度无效：`{trimmed}`"))?;
    if prefix == 0 || prefix > 32 || prefix < min_prefix || prefix > max_prefix {
        return Err(format!(
            "安全限制：子网掩码长度必须在 /{min_prefix} ~ /{max_prefix} 之间（禁止 0.0.0.0/0 全局路由）：`{trimmed}`"
        ));
    }
    let mask_u32 = u32::MAX << (32 - prefix);
    let net_u32 = u32::from(ip) & mask_u32;
    let bcast_u32 = net_u32 | !mask_u32;
    let net = Ipv4Addr::from(net_u32);
    let bcast = Ipv4Addr::from(bcast_u32);

    let rfc1918_class = |a: Ipv4Addr| -> Option<u8> {
        let o = a.octets();
        if o[0] == 10 {
            Some(1)
        } else if o[0] == 172 && (16..=31).contains(&o[1]) {
            Some(2)
        } else if o[0] == 192 && o[1] == 168 {
            Some(3)
        } else {
            None
        }
    };
    let same_private_block = match (rfc1918_class(net), rfc1918_class(bcast)) {
        (Some(c1), Some(c2)) => c1 == c2,
        _ => false,
    };
    if !same_private_block {
        return Err(format!(
            "安全限制：仅允许私有内网段（10.0.0.0/8、172.16.0.0/12、192.168.0.0/16），已拒绝 `{trimmed}`"
        ));
    }
    Ok((net, prefix, format!("{net}/{prefix}")))
}

/// Accepts either a full RFC1918 CIDR (`192.168.1.0/24` or `192.168.1.50/32`) or,
/// when `max_prefix == 32`, a bare private IPv4 host address (`192.168.1.50` -> `192.168.1.50/32`).
pub fn validate_private_cidr_or_host_ip(
    raw: &str,
    min_prefix: u8,
    max_prefix: u8,
) -> Result<(Ipv4Addr, u8, String), String> {
    let trimmed = raw.trim();
    if !trimmed.contains('/') && max_prefix == 32 {
        if let Ok(ip) = trimmed.parse::<Ipv4Addr>() {
            return validate_and_normalize_private_cidr(&format!("{ip}/32"), min_prefix, 32);
        }
    }
    validate_and_normalize_private_cidr(trimmed, min_prefix, max_prefix)
}

/// Returns true if `ip` falls inside the IPv4 CIDR `net/prefix` (safe for any `prefix` in `1..=32`).
pub fn cidr_contains_ipv4(net: Ipv4Addr, prefix: u8, ip: Ipv4Addr) -> bool {
    if prefix == 0 || prefix > 32 {
        return false;
    }
    let mask = if prefix == 32 {
        u32::MAX
    } else {
        u32::MAX << (32 - prefix)
    };
    (u32::from(net) & mask) == (u32::from(ip) & mask)
}

/// Returns true if two IPv4 CIDRs overlap at all (e.g., `/32` inside `/24`, or two identical `/24`s).
pub fn cidrs_overlap(net1: Ipv4Addr, p1: u8, net2: Ipv4Addr, p2: u8) -> bool {
    if p1 == 0 || p1 > 32 || p2 == 0 || p2 > 32 {
        return false;
    }
    let min_p = p1.min(p2);
    let mask = if min_p == 32 {
        u32::MAX
    } else {
        u32::MAX << (32 - min_p)
    };
    (u32::from(net1) & mask) == (u32::from(net2) & mask)
}

/// Returns true if the given private CIDR overlaps any active local physical private LAN adapter
/// (excluding LanLink's own `10.144..220.144.0/24` virtual subnets).
pub fn cidr_overlaps_local_physical_lan(cidr: &str) -> bool {
    let Ok((net, prefix, _)) = validate_private_cidr_or_host_ip(cidr, 12, 32) else {
        return false;
    };
    for local_cidr in detect_physical_private_lan_cidrs() {
        if let Ok((lnet, lp, _)) = validate_and_normalize_private_cidr(&local_cidr, 12, 30) {
            if cidrs_overlap(net, prefix, lnet, lp) {
                return true;
            }
        }
    }
    false
}

/// Zero-scan read-only lookup of local OS ARP neighbor cache (RFC1918 private IPv4 + unicast MAC).
/// Used as a convenience picker for `/32` single-device sharing and WoL target MAC selection.
#[cfg(any(target_os = "linux", windows))]
pub fn detect_arp_neighbors() -> Vec<crate::models::ArpNeighbor> {
    let mut out: Vec<crate::models::ArpNeighbor> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    #[cfg(target_os = "linux")]
    {
        if let Ok(content) = std::fs::read_to_string("/proc/net/arp") {
            parse_proc_net_arp(&content, &mut out, &mut seen);
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(output) = std::process::Command::new("arp")
            .arg("-a")
            .creation_flags(0x0800_0000)
            .output()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            parse_windows_arp_output(&text, &mut out, &mut seen);
        }
    }

    out.sort_by(|a, b| a.ip.cmp(&b.ip));
    out.truncate(64);
    out
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn detect_arp_neighbors() -> Vec<crate::models::ArpNeighbor> {
    Vec::new()
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_net_arp(
    content: &str,
    out: &mut Vec<crate::models::ArpNeighbor>,
    seen: &mut std::collections::HashSet<String>,
) {
    for line in content.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let ip_str = cols[0];
        let flags = cols[2];
        let mac_str = cols[3];
        // Skip incomplete (`0x0`) entries
        if flags == "0x0" {
            continue;
        }
        let Ok(ip) = ip_str.parse::<Ipv4Addr>() else {
            continue;
        };
        if !ip.is_private() || is_proxy_fake_ipv4(ip) {
            continue;
        }
        let o = ip.octets();
        if o[0] == 10 && o[2] == 144 && (144..=220).contains(&o[1]) {
            continue;
        }
        let Ok((_, norm_mac)) = crate::wol::parse_and_normalize_mac(mac_str) else {
            continue;
        };
        if seen.insert(ip.to_string()) {
            out.push(crate::models::ArpNeighbor {
                ip: ip.to_string(),
                mac: norm_mac,
            });
        }
    }
}

#[cfg(any(windows, test))]
fn parse_windows_arp_output(
    text: &str,
    out: &mut Vec<crate::models::ArpNeighbor>,
    seen: &mut std::collections::HashSet<String>,
) {
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        let Ok(ip) = cols[0].parse::<Ipv4Addr>() else {
            continue;
        };
        if !ip.is_private() || is_proxy_fake_ipv4(ip) {
            continue;
        }
        let o = ip.octets();
        if o[0] == 10 && o[2] == 144 && (144..=220).contains(&o[1]) {
            continue;
        }
        let Ok((_, norm_mac)) = crate::wol::parse_and_normalize_mac(cols[1]) else {
            continue;
        };
        if seen.insert(ip.to_string()) {
            out.push(crate::models::ArpNeighbor {
                ip: ip.to_string(),
                mac: norm_mac,
            });
        }
    }
}

/// Run a bounded continuous latency/jitter/loss probe against a private LAN or loopback IPv4.
/// - When `port` is `Some(p)` (`1..=65535`), runs `count` TCP connect probes against `target_ip:p`.
/// - When `port` is `None`, runs `count` OS ICMP pings (single-packet per probe, hidden window on Windows).
pub async fn run_continuous_ping(
    target_ip: &str,
    port: Option<u16>,
    count: u8,
    route_type: Option<String>,
    tunnel_proto: Option<String>,
) -> crate::models::ContinuousPingReport {
    let trimmed = target_ip.trim();
    let count = count.clamp(3, 10);
    let parsed_ip: Option<Ipv4Addr> = trimmed.parse().ok();
    let allowed = parsed_ip.is_some_and(|ip| ip.is_private() || ip.is_loopback());
    if !allowed {
        return crate::models::ContinuousPingReport {
            target_ip: trimmed.to_string(),
            method: "rejected".to_string(),
            samples_ms: Vec::new(),
            sent: 0,
            received: 0,
            loss_pct: 100.0,
            min_ms: None,
            avg_ms: None,
            max_ms: None,
            jitter_ms: None,
            route_type,
            tunnel_proto,
            detail: "出于安全考虑，连续诊断仅允许探测内网私网地址或 127.0.0.1（已拒绝公网地址）"
                .to_string(),
        };
    }
    let ip = parsed_ip.unwrap();
    let mut samples: Vec<Option<f64>> = Vec::with_capacity(count as usize);
    let method = if let Some(p) = port.filter(|&p| p > 0) {
        for i in 0..count {
            let start = std::time::Instant::now();
            let addr = std::net::SocketAddr::V4(std::net::SocketAddrV4::new(ip, p));
            let res = tokio::time::timeout(
                Duration::from_millis(1200),
                tokio::net::TcpStream::connect(addr),
            )
            .await;
            match res {
                Ok(Ok(stream)) => {
                    drop(stream);
                    let ms = (start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
                    samples.push(Some(ms));
                }
                _ => samples.push(None),
            }
            if i + 1 < count {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
        }
        format!("TCP :{p}")
    } else {
        for i in 0..count {
            let ip_s = ip.to_string();
            let sample = tokio::task::spawn_blocking(move || run_single_icmp_ping(&ip_s))
                .await
                .ok()
                .flatten();
            samples.push(sample);
            if i + 1 < count {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
        }
        "ICMP Ping".to_string()
    };

    let received_vals: Vec<f64> = samples.iter().filter_map(|x| *x).collect();
    let received = received_vals.len() as u8;
    let loss_pct = (((count - received) as f64 / count as f64) * 100.0 * 10.0).round() / 10.0;
    let min_ms = received_vals.iter().copied().reduce(f64::min);
    let max_ms = received_vals.iter().copied().reduce(f64::max);
    let avg_ms = if received > 0 {
        Some((received_vals.iter().sum::<f64>() / received as f64 * 10.0).round() / 10.0)
    } else {
        None
    };
    // RFC 3550-style mean absolute consecutive difference as jitter
    let jitter_ms = if received_vals.len() >= 2 {
        let mut diffs = 0.0;
        for pair in received_vals.windows(2) {
            diffs += (pair[1] - pair[0]).abs();
        }
        Some((diffs / (received_vals.len() - 1) as f64 * 10.0).round() / 10.0)
    } else if received_vals.len() == 1 {
        Some(0.0)
    } else {
        None
    };

    let detail = if received == 0 {
        format!("连续 {count} 次 {method} 全部超时（目标可能关闭了 ICMP/端口或防火墙拦截）")
    } else if loss_pct > 0.0 {
        format!(
            "收到 {received}/{count}（丢包 {loss_pct:.0}%），平均 {:.1} ms，抖动 {:.1} ms",
            avg_ms.unwrap_or(0.0),
            jitter_ms.unwrap_or(0.0)
        )
    } else {
        format!(
            "连续 {count} 次全部连通，平均 {:.1} ms（{:.1}~{:.1} ms），抖动 {:.1} ms",
            avg_ms.unwrap_or(0.0),
            min_ms.unwrap_or(0.0),
            max_ms.unwrap_or(0.0),
            jitter_ms.unwrap_or(0.0)
        )
    };

    crate::models::ContinuousPingReport {
        target_ip: ip.to_string(),
        method,
        samples_ms: samples,
        sent: count,
        received,
        loss_pct,
        min_ms,
        avg_ms,
        max_ms,
        jitter_ms,
        route_type,
        tunnel_proto,
        detail,
    }
}

fn run_single_icmp_ping(ip: &str) -> Option<f64> {
    let start = std::time::Instant::now();
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("ping")
            .args(["-n", "1", "-w", "1200", ip])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?
    };
    #[cfg(not(windows))]
    let output = {
        std::process::Command::new("ping")
            .args(["-c", "1", "-W", "1", ip])
            .output()
            .ok()?
    };
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    if let Some(ms) = parse_ping_time_ms(&text) {
        return Some((ms * 10.0).round() / 10.0);
    }
    Some((start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0)
}

fn parse_ping_time_ms(text: &str) -> Option<f64> {
    // Handles `time=12.3 ms`, `time<1ms`, `时间=12ms`, `时间<1ms`
    for token in text.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let val_part = if let Some(rest) = lower.strip_prefix("time=") {
            Some(rest)
        } else if let Some(rest) = lower.strip_prefix("time<") {
            Some(rest)
        } else if let Some(rest) = token.strip_prefix("时间=") {
            Some(rest)
        } else {
            token.strip_prefix("时间<")
        };
        if let Some(raw) = val_part {
            let num = raw
                .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c.is_whitespace())
                .trim();
            if let Ok(v) = num.parse::<f64>() {
                return Some(v.max(0.1));
            }
        }
    }
    None
}

/// Detect local physical RFC1918 LAN CIDRs (sorted with `192.168.x.x` first for home/office routers).
pub fn detect_physical_private_lan_cidrs() -> Vec<String> {
    let mut cidrs: Vec<(u8, String)> = Vec::new();
    for net in detect_occupied_ipv4_networks() {
        let p = net.prefix_len();
        if !(16..=30).contains(&p) {
            continue;
        }
        let cand = format!("{}/{p}", net.network_addr());
        if let Ok((norm_net, norm_p, norm_str)) = validate_and_normalize_private_cidr(&cand, 16, 30) {
            // Skip LanLink's own typical virtual subnet block (10.144..220.144.0/24)
            let o = norm_net.octets();
            if norm_p == 24 && o[0] == 10 && o[2] == 144 && (144..=220).contains(&o[1]) {
                continue;
            }
            let priority = if o[0] == 192 && o[1] == 168 {
                0
            } else if o[0] == 172 {
                1
            } else {
                2
            };
            if !cidrs.iter().any(|(_, s)| s == &norm_str) {
                cidrs.push((priority, norm_str));
            }
        }
    }
    cidrs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    cidrs.into_iter().map(|(_, s)| s).collect()
}

/// Compute directed IPv4 broadcast addresses for active local physical private LAN adapters
/// (used alongside `255.255.255.255` when broadcasting Wake-on-LAN magic packets).
pub fn detect_physical_broadcast_addrs() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for net in detect_occupied_ipv4_networks() {
        let p = net.prefix_len();
        if !(16..=30).contains(&p) {
            continue;
        }
        let mask_u32 = u32::from(net.mask);
        let net_u32 = u32::from(net.ip) & mask_u32;
        let bcast = Ipv4Addr::from(net_u32 | !mask_u32);
        if !net.ip.is_private() || is_proxy_fake_ipv4(net.ip) {
            continue;
        }
        let o = Ipv4Addr::from(net_u32).octets();
        if p == 24 && o[0] == 10 && o[2] == 144 && (144..=220).contains(&o[1]) {
            continue;
        }
        if !out.contains(&bcast) {
            out.push(bcast);
        }
    }
    out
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
            // Explicitly block link-local / cloud metadata (169.254.0.0/16)
            if v4.is_link_local() {
                return false;
            }
            if v4.is_loopback() || v4.is_private() {
                return true;
            }
            // CGNAT 100.64.0.0/10 (Tailscale / carrier virtual nets)
            let o = v4.octets();
            o[0] == 100 && (64..=127).contains(&o[1])
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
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

/// Deterministically suggest a dedicated `/24` Host virtual IP (`10.144.{10..=249}.1`) from a room name
/// so newly created rooms naturally live on distinct subnets when multi-connecting on Desktop.
/// Falls back to `pick_non_conflicting_host_vip_cidr` if the deterministic slot collides with `occupied`.
pub fn suggest_room_host_vip(room_name: &str, occupied: &[Ipv4Network]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"lanlink-subnet-v1:");
    hasher.update(room_name.trim().as_bytes());
    let digest = hasher.finalize();
    let raw_idx = u16::from_be_bytes([digest[0], digest[1]]);
    let mut third = 10u8 + (raw_idx % 240) as u8;
    if third == 144 {
        third = 145;
    }
    let pref = format!("10.144.{third}.1");
    let (chosen, _) = pick_non_conflicting_host_vip_cidr(Some(&pref), occupied);
    chosen
}

/// Instantly set a LanLink Wintun adapter's IPv4 & IPv6 `InterfaceMetric` via Win32 IP Helper API
/// (<1ms, zero PowerShell/WMI) so Windows & FlClash never treat the 10Gbps Wintun adapter as a
/// higher-priority interface than the host's physical Ethernet/Wi-Fi NIC.
pub fn set_lanlink_adapter_metric_win32_for(dev_name: &str, metric: u32) -> bool {
    #[cfg(not(windows))]
    {
        let _ = (dev_name, metric);
        false
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            ConvertInterfaceAliasToLuid, GetIpInterfaceEntry, InitializeIpInterfaceEntry,
            SetIpInterfaceEntry, MIB_IPINTERFACE_ROW,
        };
        use windows_sys::Win32::NetworkManagement::Ndis::NET_LUID_LH;
        use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

        let clean_name = if dev_name.trim().is_empty() {
            "LanLink"
        } else {
            dev_name.trim()
        };
        let mut alias_wide: Vec<u16> = clean_name.encode_utf16().collect();
        alias_wide.push(0);
        let mut luid: NET_LUID_LH = unsafe { std::mem::zeroed() };
        if unsafe { ConvertInterfaceAliasToLuid(alias_wide.as_ptr(), &mut luid) } != 0 {
            return false;
        }

        let mut updated = false;
        for family in [AF_INET, AF_INET6] {
            let mut row: MIB_IPINTERFACE_ROW = unsafe { std::mem::zeroed() };
            unsafe { InitializeIpInterfaceEntry(&mut row) };
            row.Family = family;
            row.InterfaceLuid = luid;
            if unsafe { GetIpInterfaceEntry(&mut row) } == 0 {
                row.UseAutomaticMetric = 0;
                row.Metric = metric;
                if family == AF_INET {
                    // Required by Windows SetIpInterfaceEntry to avoid ERROR_INVALID_PARAMETER on IPv4
                    row.SitePrefixLength = 0;
                }
                if unsafe { SetIpInterfaceEntry(&mut row) } == 0 {
                    updated = true;
                }
            }
        }
        updated
    }
}

pub fn set_lanlink_adapter_metric_win32(metric: u32) -> bool {
    set_lanlink_adapter_metric_win32_for("LanLink", metric)
}

#[cfg(windows)]
fn resolve_windows_system_tool(program: &str) -> std::path::PathBuf {
    let sys_root = std::env::var("SystemRoot")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| r"C:\Windows".to_string());
    let candidate = match program.to_ascii_lowercase().as_str() {
        "powershell" | "powershell.exe" => std::path::PathBuf::from(sys_root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe"),
        "netsh" | "netsh.exe" => std::path::PathBuf::from(sys_root)
            .join("System32")
            .join("netsh.exe"),
        _ => return std::path::PathBuf::from(program),
    };
    if candidate.is_file() {
        candidate
    } else {
        std::path::PathBuf::from(program)
    }
}

#[cfg(windows)]
async fn run_win_cmd_with_timeout(
    program: &str,
    args: &[&str],
    max_wait: Duration,
) -> Option<std::process::Output> {
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let resolved = resolve_windows_system_tool(program);
    let mut cmd = tokio::process::Command::new(&resolved);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .creation_flags(CREATE_NO_WINDOW);

    match timeout(max_wait, cmd.output()).await {
        Ok(Ok(out)) => Some(out),
        _ => None,
    }
}

/// On Windows (when elevated), raises `LanLink` Wintun `InterfaceMetric` to 200 immediately via
/// Win32 API, sets ONLY LanLink/EasyTier virtual adapters to `Private` profile (with strict timeout
/// so a hung PowerShell/WMI service can never deadlock disconnect), creates scoped Windows Firewall
/// allow rules for `easytier-core.exe`, AND allows inbound traffic strictly within the encrypted
/// virtual `/24` subnet.
pub async fn fix_windows_firewall_for_lanlink(
    easytier_core_path: Option<&Path>,
    virtual_subnet_cidr: Option<&str>,
) -> Result<String, String> {
    fix_windows_firewall_for_lanlink_adapter(easytier_core_path, virtual_subnet_cidr, "LanLink")
        .await
}

pub async fn fix_windows_firewall_for_lanlink_adapter(
    easytier_core_path: Option<&Path>,
    virtual_subnet_cidr: Option<&str>,
    dev_name: &str,
) -> Result<String, String> {
    let subnet_cidr = sanitize_private_virtual_subnet_cidr(virtual_subnet_cidr);
    #[cfg(not(windows))]
    {
        let _ = (easytier_core_path, subnet_cidr, dev_name);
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

        let mut actions = Vec::new();

        // 1. Instant Win32 native InterfaceMetric = 200 (both IPv4 & IPv6, <1ms, zero PowerShell)
        if set_lanlink_adapter_metric_win32_for(dev_name, 200) {
            actions.push(format!("已降低虚拟网卡 {dev_name} 路由优先级 (Metric 200)"));
        }

        // 2. Allow easytier-core.exe outer tunnel traffic FIRST (fast netsh, ~100ms) so initial
        //    LAN/P2P handshakes are never blocked while slower PowerShell network profile runs.
        if let Some(exe) = easytier_core_path {
            if exe.is_file() {
                let exe_str = exe.to_string_lossy().to_string();
                let prog_arg = format!("program={exe_str}");
                let _ = run_win_cmd_with_timeout(
                    "netsh",
                    &["advfirewall", "firewall", "delete", "rule", "name=LanLink EasyTier"],
                    Duration::from_millis(2000),
                )
                .await;
                if let Some(out) = run_win_cmd_with_timeout(
                    "netsh",
                    &[
                        "advfirewall",
                        "firewall",
                        "add",
                        "rule",
                        "name=LanLink EasyTier",
                        "dir=in",
                        "action=allow",
                        &prog_arg,
                        "enable=yes",
                        "profile=any",
                    ],
                    Duration::from_millis(2500),
                )
                .await
                {
                    if out.status.success() {
                        actions.push("已放行 easytier-core 隧道入站".to_string());
                    }
                }
            }
        }

        // 3. Strictly allow inner virtual-subnet peer traffic (ICMP ping + all game ports)
        //    ONLY when both localip AND remoteip belong to this session's encrypted LanLink /24 subnet.
        let rule_name_arg = format!("name=LanLink Virtual LAN ({subnet_cidr})");
        let local_ip_arg = format!("localip={subnet_cidr}");
        let remote_ip_arg = format!("remoteip={subnet_cidr}");
        let _ = run_win_cmd_with_timeout(
            "netsh",
            &[
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                &rule_name_arg,
            ],
            Duration::from_millis(2000),
        )
        .await;
        if let Some(out) = run_win_cmd_with_timeout(
            "netsh",
            &[
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &rule_name_arg,
                "dir=in",
                "action=allow",
                "protocol=any",
                "enable=yes",
                "profile=any",
                &local_ip_arg,
                &remote_ip_arg,
            ],
            Duration::from_millis(2500),
        )
        .await
        {
            if out.status.success() {
                actions.push(format!("已放行虚拟网段 {subnet_cidr} 内互通与 Ping"));
            }
        }

        // 4. Best-effort set ONLY LanLink/EasyTier virtual adapters to Private network category
        //    (runs last because PowerShell 5.1 cold-start takes ~2-3s).
        let ps_script = "$p = Get-NetConnectionProfile -ErrorAction SilentlyContinue | \
            Where-Object { $_.InterfaceAlias -match '^(LanLink|EasyTier|et_)' -or $_.Name -match '^(LanLink|EasyTier)' }; \
            if ($p) { \
                foreach ($item in $p) { \
                    Set-NetConnectionProfile -InterfaceIndex $item.InterfaceIndex -NetworkCategory Private -ErrorAction SilentlyContinue; \
                    $item.InterfaceAlias \
                } \
            }";
        if let Some(out) = run_win_cmd_with_timeout(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                ps_script,
            ],
            Duration::from_millis(3500),
        )
        .await
        {
            let changed = String::from_utf8_lossy(&out.stdout);
            if out.status.success() && !changed.trim().is_empty() {
                actions.push("已将虚拟网卡设为「专用网络」".to_string());
            }
        }

        if actions.is_empty() {
            Err(
                "防火墙规则未成功应用（未匹配到虚拟网卡且 netsh 规则添加失败，请检查安全软件拦截）"
                    .to_string(),
            )
        } else {
            Ok(actions.join("，"))
        }
    }
}

/// Best-effort removal of a specific subnet's ephemeral virtual-subnet inbound firewall rule
/// (or legacy `"LanLink Virtual LAN"` when `subnet_cidr` is `None`).
pub async fn cleanup_windows_virtual_lan_firewall_rule_for(subnet_cidr: Option<&str>) {
    #[cfg(not(windows))]
    {
        let _ = subnet_cidr;
    }
    #[cfg(windows)]
    {
        if !is_elevated_admin() {
            return;
        }
        if let Some(cidr) = subnet_cidr {
            let clean = sanitize_private_virtual_subnet_cidr(Some(cidr));
            let rule_name_arg = format!("name=LanLink Virtual LAN ({clean})");
            let _ = run_win_cmd_with_timeout(
                "netsh",
                &["advfirewall", "firewall", "delete", "rule", &rule_name_arg],
                Duration::from_millis(1500),
            )
            .await;
        }
        if subnet_cidr.is_none() {
            let _ = run_win_cmd_with_timeout(
                "netsh",
                &[
                    "advfirewall",
                    "firewall",
                    "delete",
                    "rule",
                    "name=LanLink Virtual LAN",
                ],
                Duration::from_millis(1500),
            )
            .await;
        }
    }
}

/// Best-effort removal of LanLink's legacy ephemeral virtual-subnet inbound firewall rule.
pub async fn cleanup_windows_virtual_lan_firewall_rule() {
    cleanup_windows_virtual_lan_firewall_rule_for(None).await;
}

/// Run a complete network & environment self-check.
pub async fn run_diagnostics(custom_easytier_dir: Option<&std::path::Path>) -> DiagnosticReport {
    let (local_ipv4s, local_ipv6s, has_public_ipv6) = detect_local_ips().await;
    let all_nets = detect_occupied_ipv4_networks();
    let all_v4: Vec<Ipv4Addr> = all_nets.iter().map(|n| n.ip).collect();
    let proxy_tun_detected = detect_proxy_tun_from_ips(&all_v4);
    let router_fake_ip_detected = if proxy_tun_detected {
        false
    } else {
        detect_router_fake_ip_dns().await
    };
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
        notes.push("检测到本机存在代理 TUN 网卡（如 FlClash / Clash 198.18.x.x）：LanLink 会自动预解析中继节点真实 IP 绕过劫持；若仍持续中继或延迟偏高，可切回「规则模式」或临时关闭代理 TUN。".to_string());
    } else if router_fake_ip_detected {
        notes.push("检测到上游路由器开启了 Fake-IP 透明代理（198.18.x.x）：LanLink 将自动通过 DoH 预解析国内中继真实 IP 以命中路由器直连规则；如需恢复最佳 P2P 直连，建议在路由器分流规则中将目标端口 11010/3478 及固定监听端口设为 DIRECT。".to_string());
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
        router_fake_ip_detected,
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

    #[test]
    fn test_public_ipv6_fake_ip_and_direct_dns_codec() {
        assert!(is_public_global_ipv6("240e:3b4:1234::88".parse().unwrap()));
        assert!(!is_public_global_ipv6("fdfe:dcba:9876::1".parse().unwrap())); // Clash ULA
        assert!(!is_public_global_ipv6("fe80::1".parse().unwrap())); // Link-local
        assert!(!is_public_global_ipv6("2001:db8::1".parse().unwrap())); // Documentation
        assert!(!is_public_global_ipv6("2001::1".parse().unwrap())); // Teredo

        assert!(is_proxy_fake_ipv4(Ipv4Addr::new(198, 18, 0, 42)));
        assert!(is_proxy_fake_ipv4(Ipv4Addr::new(198, 19, 255, 1)));
        assert!(!is_proxy_fake_ipv4(Ipv4Addr::new(183, 66, 27, 22)));

        let query = build_dns_a_query("public.easytier.cn", 0x1234).unwrap();
        assert_eq!(&query[0..2], &[0x12, 0x34]);

        // Craft a minimal valid DNS A response with pointer compression (0xC0, 0x0C) -> 183.66.27.22
        let mut resp = query.clone();
        resp[2] = 0x81; // QR=1, RD=1
        resp[3] = 0x80; // RA=1, RCODE=0
        resp[7] = 0x01; // ANCOUNT=1
        resp.extend_from_slice(&[
            0xC0, 0x0C, // Pointer to QNAME at offset 12
            0x00, 0x01, // TYPE A
            0x00, 0x01, // CLASS IN
            0x00, 0x00, 0x00, 0x3C, // TTL 60s
            0x00, 0x04, // RDLENGTH 4
            183, 66, 27, 22,
        ]);
        assert_eq!(
            parse_dns_a_response(&resp, 0x1234),
            vec![Ipv4Addr::new(183, 66, 27, 22)]
        );
        assert!(!dns_response_has_fake_ipv4(&resp, 0x1234));
        assert!(parse_dns_a_response(&resp, 0x9999).is_empty());

        // Fake-IP response (e.g. 198.19.128.52 from router UDP:53 hijack) must be rejected by
        // parse_dns_a_response and immediately flagged by dns_response_has_fake_ipv4.
        let mut fake_resp = resp.clone();
        let tail = fake_resp.len() - 4;
        fake_resp[tail..].copy_from_slice(&[198, 19, 128, 52]);
        assert!(parse_dns_a_response(&fake_resp, 0x1234).is_empty());
        assert!(dns_response_has_fake_ipv4(&fake_resp, 0x1234));
    }

    #[test]
    fn test_validate_and_normalize_private_cidr() {
        assert_eq!(
            validate_and_normalize_private_cidr("192.168.1.55/24", 16, 30)
                .unwrap()
                .2,
            "192.168.1.0/24"
        );
        assert_eq!(
            validate_and_normalize_private_cidr("10.200.1.9/24", 12, 30)
                .unwrap()
                .2,
            "10.200.1.0/24"
        );
        assert_eq!(
            validate_and_normalize_private_cidr("172.16.5.1/16", 12, 30)
                .unwrap()
                .2,
            "172.16.0.0/16"
        );
        // Must strictly reject 0.0.0.0/0, public ranges, proxy TUN 198.18.0.0/15, and overflow across RFC1918
        assert!(validate_and_normalize_private_cidr("0.0.0.0/0", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("8.8.8.0/24", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("198.18.0.0/16", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("192.168.0.0/15", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("172.16.0.0/11", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("127.0.0.0/24", 12, 30).is_err());

        // /32 single-device host route & bare IP normalization
        assert_eq!(
            validate_private_cidr_or_host_ip("192.168.1.50", 16, 32)
                .unwrap()
                .2,
            "192.168.1.50/32"
        );
        assert_eq!(
            validate_private_cidr_or_host_ip("10.200.1.50/32", 12, 32)
                .unwrap()
                .2,
            "10.200.1.50/32"
        );
        assert!(validate_private_cidr_or_host_ip("8.8.8.8", 16, 32).is_err());
        assert!(cidrs_overlap(
            Ipv4Addr::new(192, 168, 1, 0),
            24,
            Ipv4Addr::new(192, 168, 1, 50),
            32
        ));
        assert!(!cidrs_overlap(
            Ipv4Addr::new(192, 168, 1, 0),
            24,
            Ipv4Addr::new(10, 200, 1, 50),
            32
        ));
        assert_eq!(parse_ping_time_ms("64 bytes from 10.144.144.1: icmp_seq=1 ttl=64 time=12.4 ms"), Some(12.4));
        assert_eq!(parse_ping_time_ms("来自 10.144.144.1 的回复: 字节=32 时间<1ms TTL=128"), Some(1.0));
        let mut arp_out = Vec::new();
        let mut arp_seen = std::collections::HashSet::new();
        parse_proc_net_arp(
            "IP address HW type Flags HW address Mask Device\n192.168.1.50 0x1 0x2 aa:bb:cc:dd:ee:ff * br-lan\n192.168.1.51 0x1 0x0 00:00:00:00:00:00 * br-lan\n",
            &mut arp_out,
            &mut arp_seen,
        );
        assert_eq!(arp_out.len(), 1);
        assert_eq!(arp_out[0].ip, "192.168.1.50");
        assert_eq!(arp_out[0].mac, "AA:BB:CC:DD:EE:FF");

        let mut win_out = Vec::new();
        let mut win_seen = std::collections::HashSet::new();
        parse_windows_arp_output(
            "接口: 192.168.1.10 --- 0x5\n  Internet 地址         物理地址              类型\n  192.168.1.60          aa-bb-cc-dd-ee-02     动态\n  224.0.0.22            01-00-5e-00-00-16     静态\n",
            &mut win_out,
            &mut win_seen,
        );
        assert_eq!(win_out.len(), 1);
        assert_eq!(win_out[0].ip, "192.168.1.60");
        assert_eq!(win_out[0].mac, "AA:BB:CC:DD:EE:02");
    }

    #[test]
    fn test_doh_json_parser_and_stun_multi_exit_classification() {
        let json = r#"{"Status":0,"Answer":[{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"198.18.0.99"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"169.254.169.254"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"10.0.0.1"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"100.64.0.1"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"47.103.35.100"},{"name":"et1.fuis.top.","type":28,"TTL":300,"data":"::1"},{"name":"et1.fuis.top.","type":28,"TTL":300,"data":"fe80::1"},{"name":"et1.fuis.top.","type":28,"TTL":300,"data":"2408:4005:100::1"}]}"#;
        let ips = parse_doh_json_a_records(json);
        assert_eq!(ips, vec![Ipv4Addr::new(47, 103, 35, 100)]);
        let ip6s = parse_doh_json_aaaa_records(json);
        assert_eq!(
            ip6s,
            vec!["2408:4005:100::1".parse::<Ipv6Addr>().unwrap()]
        );

        // QUIC Version Negotiation probe codec verification
        let dcid = [1, 2, 3, 4, 5, 6, 7, 8];
        let scid = [9, 10, 11, 12, 13, 14, 15, 16];
        let probe = build_quic_version_probe(dcid, scid);
        assert_eq!(probe.len(), 1200);
        assert_eq!(&probe[1..5], &[0x0a, 0x0a, 0x0a, 0x0a]);
        let mut vn = vec![0x80, 0, 0, 0, 0, 8];
        vn.extend_from_slice(&scid);
        vn.push(8);
        vn.extend_from_slice(&dcid);
        vn.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]); // QUIC v1
        assert!(is_valid_quic_version_negotiation(&vn, dcid, scid));
        assert!(!is_valid_quic_version_negotiation(&vn, scid, dcid));

        let cone = classify_stun_observations(&[
            "114.1.2.3:50000".parse().unwrap(),
            "114.1.2.3:50000".parse().unwrap(),
        ]);
        assert!(cone.contains("锥型"));

        let sym = classify_stun_observations(&[
            "114.1.2.3:50000".parse().unwrap(),
            "114.1.2.3:50001".parse().unwrap(),
        ]);
        assert!(sym.contains("对称型"));

        let proxy_split = classify_stun_observations(&[
            "114.1.2.3:50000".parse().unwrap(),
            "192.238.204.45:12345".parse().unwrap(),
        ]);
        assert!(proxy_split.contains("路由代理分流"));
    }
}
