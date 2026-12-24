use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rand::RngCore;
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

#[cfg(windows)]
use super::cidr::{detect_proxy_tun_from_ips, enumerate_local_ipv4_addrs};

pub(super) const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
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
    if !msg_len.is_multiple_of(4) || 20 + msg_len > buf.len() {
        return None;
    }
    let end = 20 + msg_len;
    let mut offset = 20;
    let mut mapped_fallback: Option<SocketAddr> = None;

    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([buf[offset], buf[offset + 1]]);
        let attr_len = u16::from_be_bytes([buf[offset + 2], buf[offset + 3]]) as usize;
        offset += 4;
        if attr_len > end - offset {
            break;
        }
        let val = &buf[offset..offset + attr_len];

        if attr_type == 0x0020 && attr_len >= 8 {
            // XOR-MAPPED-ADDRESS (preferred over legacy MAPPED-ADDRESS)
            let family = val[1];
            let xport = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            if xport != 0 {
                match family {
                    0x01 => {
                        let xip = u32::from_be_bytes([val[4], val[5], val[6], val[7]])
                            ^ STUN_MAGIC_COOKIE;
                        return Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(xip)), xport));
                    }
                    0x02 if attr_len >= 20 => {
                        let mut ip_bytes = [0u8; 16];
                        let mut mask = [0u8; 16];
                        mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
                        mask[4..16].copy_from_slice(expected_tx_id);
                        for i in 0..16 {
                            ip_bytes[i] = val[4 + i] ^ mask[i];
                        }
                        return Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip_bytes)), xport));
                    }
                    _ => {}
                }
            }
        } else if attr_type == 0x0001 && attr_len >= 8 {
            // MAPPED-ADDRESS (fallback only)
            let family = val[1];
            let port = u16::from_be_bytes([val[2], val[3]]);
            if port != 0 && mapped_fallback.is_none() {
                match family {
                    0x01 => {
                        let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
                        mapped_fallback = Some(SocketAddr::new(IpAddr::V4(ip), port));
                    }
                    0x02 if attr_len >= 20 => {
                        let mut ip_bytes = [0u8; 16];
                        ip_bytes.copy_from_slice(&val[4..20]);
                        mapped_fallback = Some(SocketAddr::new(
                            IpAddr::V6(Ipv6Addr::from(ip_bytes)),
                            port,
                        ));
                    }
                    _ => {}
                }
            }
        }

        // Attributes are 4-byte aligned
        offset += (attr_len + 3) & !3;
    }

    mapped_fallback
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
    let mut pending: Vec<(SocketAddr, [u8; 12])> = Vec::with_capacity(targets.len());
    for &target in targets {
        let (req, tx_id) = build_stun_binding_request();
        if sock.send_to(&req, target).await.is_ok() {
            pending.push((target, tx_id));
        }
    }

    let mut observed: Vec<SocketAddr> = Vec::new();
    let deadline = Instant::now() + wait_budget;
    let mut buf = [0u8; 512];
    let mut transient_errors: u8 = 0;
    while !pending.is_empty() {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        match timeout(remaining, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, src))) => {
                if let Some((pos, mapped)) = pending
                    .iter()
                    .enumerate()
                    .find_map(|(i, (target, tx_id))| {
                        if *target != src {
                            return None;
                        }
                        parse_stun_binding_response(&buf[..n], tx_id).map(|m| (i, m))
                    })
                {
                    observed.push(mapped);
                    pending.remove(pos);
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
    // Exclude Teredo (2001:0000::/32), documentation (2001:0db8::/32), and 6to4 (2002::/16)
    if seg[0] == 0x2001 && (seg[1] == 0x0000 || seg[1] == 0x0db8) {
        return false;
    }
    if seg[0] == 0x2002 {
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
fn bind_raw_socket_ipv4_if(raw_sock: std::os::windows::io::RawSocket, if_index: u32) -> bool {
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
        let _ = bind_raw_socket_ipv4_if(_sock.as_raw_socket(), _if_index);
    }
}

async fn connect_tcp_for_ping(addr: SocketAddr, phys_if: Option<u32>) -> std::io::Result<TcpStream> {
    #[cfg(windows)]
    if let (SocketAddr::V4(_), Some(if_idx)) = (addr, phys_if) {
        use std::os::windows::io::AsRawSocket;
        if let Ok(sock) = tokio::net::TcpSocket::new_v4() {
            if bind_raw_socket_ipv4_if(sock.as_raw_socket(), if_idx) {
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
    while pos < buf.len() && steps < 128 {
        steps += 1;
        let len = buf[pos];
        if len == 0 {
            return Some(pos + 1);
        }
        let top_bits = len & 0xC0;
        if top_bits != 0 && top_bits != 0xC0 {
            return None;
        }
        if top_bits == 0xC0 {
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
    let is_reserved = o[0] == 0 || o[0] >= 240;
    !is_proxy_fake_ipv4(ip)
        && !is_reserved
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
pub(super) fn dns_response_has_fake_ipv4(buf: &[u8], expected_tx_id: u16) -> bool {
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
    let mut transient_errors: u8 = 0;
    while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
        if rem.is_zero() {
            break;
        }
        match timeout(rem, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, src))) => {
                if !DNS_SERVERS.contains(&src) {
                    continue;
                }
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
            Ok(Err(_)) => {
                transient_errors = transient_errors.saturating_add(1);
                if transient_errors >= 16 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    Vec::new()
}

fn is_safe_dns_hostname(domain: &str) -> bool {
    let trimmed = domain.trim();
    let trimmed = trimmed.strip_suffix('.').unwrap_or(trimmed);
    if trimmed.is_empty() || trimmed.len() > 253 {
        return false;
    }
    trimmed.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

/// Parse IPv4 A records from RFC 8484 JSON DoH responses (`https://223.5.5.5/resolve`, `https://1.12.12.12/resolve`).
pub fn parse_doh_json_a_records(body: &str) -> Vec<Ipv4Addr> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    if val
        .get("Status")
        .or_else(|| val.get("status"))
        .is_some_and(|status| status.as_i64() != Some(0))
    {
        return Vec::new();
    }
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

const DOH_MAX_RESPONSE_BYTES: u64 = 65_536;

/// Fetch a DoH JSON response with redirects disabled and a strict 64 KiB body cap.
fn fetch_doh_json(url: &str) -> Option<String> {
    use std::io::Read;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_millis(1400))
        .timeout(Duration::from_millis(2200))
        .build();
    let resp = agent
        .get(url)
        .set("Accept", "application/dns-json")
        .call()
        .ok()?;
    if resp.status() != 200 {
        return None;
    }
    let mut text = String::new();
    resp.into_reader()
        .take(DOH_MAX_RESPONSE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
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
                    let text = fetch_doh_json(&url)?;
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
    if val
        .get("Status")
        .or_else(|| val.get("status"))
        .is_some_and(|status| status.as_i64() != Some(0))
    {
        return Vec::new();
    }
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
                    let text = fetch_doh_json(&url)?;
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
        // Race direct UDP:53 (150ms headstart) against HTTPS DoH so routers that silently drop
        // external UDP:53 never stall for 1200ms and blow the pre-resolution budget!
        let direct_fut = resolve_ipv4_direct_dns(domain, phys_if);
        tokio::pin!(direct_fut);
        match timeout(Duration::from_millis(150), &mut direct_fut).await {
            Ok(direct) if !direct.is_empty() => direct,
            Ok(_) => resolve_ipv4_via_doh(domain).await,
            Err(_) => {
                let doh_fut = resolve_ipv4_via_doh(domain);
                tokio::pin!(doh_fut);
                let mut direct_done = false;
                let mut doh_done = false;
                let mut winner = Vec::new();
                while !(direct_done && doh_done) {
                    tokio::select! {
                        ips = &mut direct_fut, if !direct_done => {
                            direct_done = true;
                            if !ips.is_empty() {
                                winner = ips;
                                break;
                            }
                        }
                        ips = &mut doh_fut, if !doh_done => {
                            doh_done = true;
                            if !ips.is_empty() {
                                winner = ips;
                                break;
                            }
                        }
                    }
                }
                winner
            }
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

fn is_forbidden_resolved_relay_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_multicast()
        || v4.is_broadcast()
        || o[0] == 0
        || o[0] >= 240
}

fn is_forbidden_resolved_relay_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_resolved_relay_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_resolved_relay_ipv4(v4);
            }
            let seg = v6.segments();
            let is_link_local = (seg[0] & 0xffc0) == 0xfe80;
            let is_site_local = (seg[0] & 0xffc0) == 0xfec0;
            let is_nat64 = seg[0] == 0x0064
                && seg[1] == 0xff9b
                && seg[2..6] == [0, 0, 0, 0];
            let is_6to4 = seg[0] == 0x2002;
            let is_teredo = seg[0] == 0x2001 && seg[1] == 0x0000;
            let is_ipv4_compatible = seg[0..6] == [0, 0, 0, 0, 0, 0]
                && !v6.is_unspecified()
                && !v6.is_loopback();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_link_local
                || is_site_local
                || is_nat64
                || is_6to4
                || is_teredo
                || is_ipv4_compatible
        }
    }
}

fn is_proxy_fake_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_proxy_fake_ipv4(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped().is_some_and(is_proxy_fake_ipv4),
    }
}

fn split_uri_authority(rest: &str) -> (&str, &str) {
    match rest.find(['/', '?', '#']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    }
}

fn literal_relay_uri_if_safe(raw_uri: &str) -> Option<String> {
    let uri = raw_uri.trim();
    let (_, rest) = uri.split_once("://")?;
    let (authority, _) = split_uri_authority(rest);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = split_host_and_port(authority)?;
    if host.is_empty() || port == 0 {
        return None;
    }
    let ip = host.parse::<IpAddr>().ok()?;
    if is_forbidden_resolved_relay_ip(ip) {
        None
    } else {
        Some(uri.to_string())
    }
}

/// Inspect EasyTier peer URIs before launching `easytier-core`:
/// - Rejects non-literal relay domains whose DNS resolves strictly to loopback (`127.0.0.0/8`, `::1`),
///   link-local / cloud metadata (`169.254.0.0/16`, `fe80::/10`), or unspecified addresses (blocks DNS rebinding SSRF).
/// - For `tcp://` or `udp://` domain URIs, if system DNS returns a Clash/Mihomo Fake-IP (`198.18.0.0/15`)
///   or fails to resolve, pre-resolves the real IPv4 via concurrent direct DNS / DoH and substitutes `<scheme>://<ip>:<port>`.
///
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
                return (idx, None, None);
            };
            let scheme_lower = scheme.to_ascii_lowercase();
            let (authority, _) = split_uri_authority(rest);
            if authority.is_empty() || authority.contains('@') {
                tracing::warn!("Blocked invalid relay URI `{uri}` (empty authority or userinfo)");
                return (idx, None, None);
            }
            let Some((host, port)) = split_host_and_port(authority) else {
                tracing::warn!("Blocked invalid relay URI `{uri}` (invalid host/port)");
                return (idx, None, None);
            };
            if host.is_empty() || port == 0 {
                tracing::warn!("Blocked invalid relay URI `{uri}` (empty host or zero port)");
                return (idx, None, None);
            }
            if let Ok(ip) = host.parse::<IpAddr>() {
                if is_forbidden_resolved_relay_ip(ip) {
                    tracing::warn!("Blocked unsafe relay IP `{uri}`");
                    return (idx, None, None);
                }
                return (idx, Some(uri), None);
            }
            if !is_safe_dns_hostname(host) {
                tracing::warn!("Blocked invalid relay hostname `{uri}`");
                return (idx, None, None);
            }

            let sys_addrs: Vec<SocketAddr> =
                match timeout(Duration::from_millis(1200), tokio::net::lookup_host(authority)).await
                {
                    Ok(Ok(iter)) => iter.collect(),
                    _ => Vec::new(),
                };
            // Block DNS-rebinding attempts where an untrusted invite/relay domain resolves to ANY
            // loopback, link-local (169.254.169.254), or unspecified host address (including mixed records).
            if sys_addrs
                .iter()
                .any(|a| is_forbidden_resolved_relay_ip(a.ip()))
            {
                tracing::warn!(
                    "Blocked unsafe relay domain `{uri}` resolving to loopback/link-local address"
                );
                return (idx, None, None);
            }

            let has_fake_ip = sys_addrs.iter().any(|a| is_proxy_fake_ip(a.ip()));
            // Only bypass DNS when system DNS returned a Fake-IP (`198.18.0.0/15`) or failed completely,
            // avoiding extra latency when local/router DNS already resolves cleanly.
            let needs_bypass = has_fake_ip || sys_addrs.is_empty();

            // Only substitute IP for raw TCP/UDP (preserve hostname for WSS/WS TLS SNI & HTTP Host)
            if !matches!(scheme_lower.as_str(), "tcp" | "udp") {
                if needs_bypass {
                    let real_ips = resolve_ipv4_bypass_fake_ip(host, phys_if).await;
                    if real_ips.is_empty()
                        || real_ips
                            .iter()
                            .any(|ip| is_forbidden_resolved_relay_ip(IpAddr::V4(*ip)))
                    {
                        tracing::warn!(
                            "Dropped relay URI `{uri}`: unable to verify safe DNS resolution"
                        );
                        return (idx, None, None);
                    }
                }
                return (idx, Some(uri), None);
            }

            if !needs_bypass {
                return (idx, Some(uri), None);
            }

            let real_ips = resolve_ipv4_bypass_fake_ip(host, phys_if).await;
            if let Some(real_ip) = real_ips
                .into_iter()
                .find(|ip| !is_forbidden_resolved_relay_ip(IpAddr::V4(*ip)))
            {
                let (_, suffix) = split_uri_authority(rest);
                let rewritten = format!("{scheme_lower}://{real_ip}:{port}{suffix}");
                return (idx, Some(rewritten.clone()), Some((uri, rewritten)));
            }
            tracing::warn!("Dropped relay URI `{uri}`: DNS resolution failed or returned unsafe address");
            (idx, None, None)
        });
    }

    struct ResolvedPeerItem {
        idx: usize,
        effective_uri: Option<String>,
        rewritten: Option<(String, String)>,
    }

    let mut ordered: Vec<ResolvedPeerItem> = Vec::with_capacity(uris.len());
    // Overall budget covers concurrent UDP:53 + DoH without stalling session_op_lock
    let _ = timeout(Duration::from_millis(4500), async {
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

    // Timed-out entries must not bypass validation: only backfill literal IP URIs that are
    // already verified non-forbidden; unverified domains are dropped fail-closed.
    for (idx, raw_uri) in uris.iter().enumerate() {
        if !ordered.iter().any(|item| item.idx == idx) {
            ordered.push(ResolvedPeerItem {
                idx,
                effective_uri: literal_relay_uri_if_safe(raw_uri),
                rewritten: None,
            });
        }
    }
    ordered.sort_by_key(|item| item.idx);

    let mut effective = Vec::with_capacity(ordered.len());
    let mut rewritten_pairs = Vec::new();
    for item in ordered {
        if let Some(uri) = item.effective_uri {
            if !effective.contains(&uri) {
                effective.push(uri);
            }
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
    timeout(Duration::from_secs(8), ping_relay_uri_inner(uri))
        .await
        .unwrap_or((false, None))
}

async fn ping_relay_uri_inner(uri: &str) -> (bool, Option<f64>) {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return (false, None);
    };
    let scheme = scheme.to_ascii_lowercase();
    let (host_port, _) = split_uri_authority(rest);
    if host_port.is_empty() || host_port.contains('@') {
        return (false, None);
    }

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
        let has_fake = addrs.is_empty() || addrs.iter().any(|a| is_proxy_fake_ip(a.ip()));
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
    addrs.retain(|a| !is_forbidden_resolved_relay_ip(a.ip()));
    if addrs.is_empty() {
        return (false, None);
    }
    // Sort preferred (real non-Fake-IP IPv4, then IPv6, then Fake-IP) and cap probe targets.
    addrs.sort_by_key(|a| match a.ip() {
        IpAddr::V4(v4) if !is_proxy_fake_ipv4(v4) => 0,
        IpAddr::V6(_) => 1,
        IpAddr::V4(_) => 2,
    });
    addrs.truncate(4);

    if matches!(scheme.as_str(), "tcp" | "ws" | "wss") {
        // Prefer real non-Fake-IP IPv4 first so RTT reflects the physical direct route
        let ordered = addrs;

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
        if is_proxy_fake_ip(chosen.ip()) {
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
        let ordered = addrs;
        let mut chosen: Option<SocketAddr> = None;
        let mut samples = Vec::with_capacity(3);
        for addr in &ordered {
            if is_proxy_fake_ip(addr.ip()) {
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
        // Raw UDP and WireGuard relays intentionally drop unauthenticated probes,
        // but reject if DNS only returned proxy Fake-IPs (`198.18.0.0/15`).
        let has_real_addr = addrs.iter().any(|a| !is_proxy_fake_ip(a.ip()));
        if !has_real_addr {
            return (false, None);
        }
        // Mark as DNS-resolved/ready with `None` RTT so UI shows "UDP 就绪" instead of a fake 0ms reading.
        (true, None)
    }
}
