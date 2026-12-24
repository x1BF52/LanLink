use std::collections::BTreeSet;
use std::net::Ipv4Addr;

use super::stun_dns::is_proxy_fake_ipv4;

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
        // Query the kernel-reported effective UID directly (works on Linux, macOS, BSD, OpenWrt
        // without depending on /proc and never trusting the spoofable USER env var).
        unsafe { libc::geteuid() == 0 }
    }
}

/// Parse Linux `security.capability` xattr (`vfs_cap_data` / `vfs_ns_cap_data` v2/v3) and
/// return true iff `CAP_NET_ADMIN` (bit 12) is permitted and the effective flag is set.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_vfs_cap_has_net_admin(raw: &[u8]) -> bool {
    const VFS_CAP_REVISION_MASK: u32 = 0xFF00_0000;
    const VFS_CAP_REVISION_2: u32 = 0x0200_0000;
    const VFS_CAP_REVISION_3: u32 = 0x0300_0000;
    const VFS_CAP_FLAGS_EFFECTIVE: u32 = 0x0000_0001;
    const CAP_NET_ADMIN_BIT: u32 = 1u32 << 12;

    if raw.len() < 20 {
        return false;
    }
    let magic_etc = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    let rev = magic_etc & VFS_CAP_REVISION_MASK;
    match rev {
        VFS_CAP_REVISION_2 => {}
        VFS_CAP_REVISION_3 => {
            if raw.len() < 24 {
                return false;
            }
            // v3 capabilities scoped to a non-initial user namespace (`rootid != 0`) do not grant
            // host-level CAP_NET_ADMIN.
            let rootid = u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]);
            if rootid != 0 {
                return false;
            }
        }
        _ => return false,
    }
    if (magic_etc & VFS_CAP_FLAGS_EFFECTIVE) == 0 {
        return false;
    }
    let permitted_lo = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    (permitted_lo & CAP_NET_ADMIN_BIT) != 0
}

/// On Linux, check whether `easytier-core` has file capability `cap_net_admin+ep` (via `setcap`),
/// allowing non-root desktop GUI users to open TUN adapters cleanly without running the GUI as root.
pub fn has_linux_tun_capability(binary_path: &std::path::Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = CString::new(binary_path.as_os_str().as_bytes()) else {
            return false;
        };
        let Ok(c_attr) = CString::new("security.capability") else {
            return false;
        };
        let mut buf = [0u8; 64];
        let n = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                c_attr.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if n < 20 {
            return false;
        }
        parse_vfs_cap_has_net_admin(&buf[..n as usize])
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = binary_path;
        false
    }
}

/// Returns true if `ip` belongs to one of LanLink's reserved `/24` virtual LAN subnets:
/// `10.144.{10..=249}.*` (covering both default `10.144.144.0/24` and `suggest_room_host_vip`),
/// `10.{145..=220}.144.*`, or `172.{24..=31}.{144..=148}.*`.
/// Intentionally does NOT match `192.168.*` so real home/office LANs are never falsely ignored.
pub fn is_lanlink_virtual_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    (a == 10 && b == 144 && (10..=249).contains(&c))
        || (a == 10 && (145..=220).contains(&b) && c == 144)
        || (a == 172 && (24..=31).contains(&b) && (144..=148).contains(&c))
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
            // Bound `dwNumEntries` by the actual allocated byte length of `buf` so a racy/corrupt
            // count can never cause out-of-bounds reads of `MIB_IPADDRROW` entries.
            let buf_bytes = buf.len().saturating_mul(std::mem::size_of::<u32>());
            let header_bytes = std::mem::offset_of!(MIB_IPADDRTABLE, table);
            let first_row = (*table_ptr).table.as_ptr();
            let row_bytes = std::mem::size_of_val(&*first_row);
            let max_count = if row_bytes == 0 || buf_bytes <= header_bytes {
                0
            } else {
                (buf_bytes - header_bytes) / row_bytes
            };
            let count = ((*table_ptr).dwNumEntries as usize).min(max_count);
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

    #[cfg(unix)]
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

/// Return all occupied local IPv4 networks excluding exact interface IPv4 addresses owned by
/// a session currently being hot-reloaded, so Host reload never self-conflicts with its own TUN.
pub fn detect_occupied_ipv4_networks_excluding(exclude_ips: &[Ipv4Addr]) -> Vec<Ipv4Network> {
    if exclude_ips.is_empty() {
        return enumerate_local_ipv4_networks();
    }
    enumerate_local_ipv4_networks()
        .into_iter()
        .filter(|net| !exclude_ips.contains(&net.ip))
        .collect()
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

/// Pure helper: returns true if `cidr` overlaps any real local private network in `occupied`,
/// skipping only networks explicitly owned by live LanLink TUN sessions (`exclude_live_subnets`).
/// Unlike UI subnet recommendation (`detect_physical_private_lan_cidrs`), this checks ALL prefix
/// lengths (`1..=32`, including enterprise `/8`, `/12`, `/15`, `/31`, `/32`) without blindly
/// exempting reserved address ranges that may belong to a real physical LAN.
pub fn cidr_overlaps_occupied_networks(
    cidr: &str,
    occupied: &[Ipv4Network],
    exclude_live_subnets: &[Ipv4Network],
) -> bool {
    let Ok((net, prefix, _)) = validate_private_cidr_or_host_ip(cidr, 8, 32) else {
        return false;
    };
    for local in occupied {
        let lp = local.prefix_len();
        if lp == 0 || lp > 32 || !local.ip.is_private() || is_proxy_fake_ipv4(local.ip) {
            continue;
        }
        let lnet = local.network_addr();
        let is_live_lanlink = exclude_live_subnets
            .iter()
            .any(|ex| ex.network_addr() == lnet && ex.prefix_len() == lp);
        if is_live_lanlink {
            continue;
        }
        if cidrs_overlap(net, prefix, lnet, lp) {
            return true;
        }
    }
    false
}

/// Returns true if the given private CIDR overlaps any active local physical private LAN adapter
/// (excluding only explicitly passed live LanLink TUN session subnets, or when none are passed,
/// falling back to excluding LanLink's `/24` virtual blocks only when `exclude_live_subnets` is `None`).
pub fn cidr_overlaps_local_physical_lan_excluding(
    cidr: &str,
    exclude_live_subnets: &[Ipv4Network],
) -> bool {
    let occupied = detect_occupied_ipv4_networks();
    cidr_overlaps_occupied_networks(cidr, &occupied, exclude_live_subnets)
}

/// Returns true if the given private CIDR overlaps any active local physical private LAN adapter
/// across all real interface mask lengths (`/8` through `/32`).
/// Does NOT blindly exempt reserved `10.144.*` blocks; callers with active LanLink TUN sessions
/// should prefer `cidr_overlaps_local_physical_lan_excluding` with live TUN subnets.
pub fn cidr_overlaps_local_physical_lan(cidr: &str) -> bool {
    let occupied = detect_occupied_ipv4_networks();
    cidr_overlaps_occupied_networks(cidr, &occupied, &[])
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
        if let Ok(output) = std::process::Command::new(crate::win_util::system32_tool("arp.exe"))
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
pub(super) fn parse_proc_net_arp(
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
        if is_lanlink_virtual_ipv4(ip) {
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
pub(super) fn parse_windows_arp_output(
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
        if !ip.is_private() || is_proxy_fake_ipv4(ip) || is_lanlink_virtual_ipv4(ip) {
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

/// Returns true if an interface friendly name / description / OS interface name matches a known
/// virtual NIC (WSL/Docker/Hyper-V/VMware/vEthernet/TUN/TAP/utun/virbr/br-/ZeroTier/Tailscale/Clash/Mihomo).
pub(crate) fn is_virtual_nic_name(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() {
        return false;
    }
    if n.starts_with("br-") || n.starts_with("zt") {
        return true;
    }
    const KEYWORDS: &[&str] = &[
        "wsl",
        "docker",
        "hyper-v",
        "hyperv",
        "vmware",
        "vmnet",
        "vethernet",
        "virtualbox",
        "vboxnet",
        "tun",
        "tap",
        "utun",
        "virbr",
        "tailscale",
        "zerotier",
        "clash",
        "mihomo",
        "easytier",
        "lanlink",
    ];
    KEYWORDS.iter().any(|k| n.contains(k))
}

/// Collect IPv4 addresses belonging to known virtual interfaces (by OS interface name / adapter
/// description), so physical-LAN discovery helpers can exclude them without changing the signature
/// or semantics of `enumerate_local_ipv4_networks` (which is also used for conflict detection).
fn detect_virtual_iface_ipv4_addrs() -> std::collections::HashSet<Ipv4Addr> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_INSUFFICIENT_BUFFER};
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            GetAdaptersAddresses, GetIpAddrTable, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
            GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH, MIB_IPADDRTABLE,
        };
        use windows_sys::Win32::Networking::WinSock::AF_INET;

        fn utf16_ptr_str(ptr: *const u16) -> String {
            if ptr.is_null() {
                return String::new();
            }
            unsafe {
                let mut len = 0usize;
                while len < 512 && *ptr.add(len) != 0 {
                    len += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
            }
        }

        let mut virtual_indices: std::collections::HashSet<u32> =
            std::collections::HashSet::new();
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_SKIP_MULTICAST;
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
        if ret == 0 {
            let mut ptr = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !ptr.is_null() {
                let adapter = unsafe { &*ptr };
                let friendly = utf16_ptr_str(adapter.FriendlyName);
                let desc = utf16_ptr_str(adapter.Description);
                if is_virtual_nic_name(&friendly) || is_virtual_nic_name(&desc) {
                    virtual_indices.insert(unsafe { adapter.Anonymous1.Anonymous.IfIndex });
                }
                ptr = adapter.Next;
            }
        }

        let mut virtual_ips = std::collections::HashSet::new();
        if virtual_indices.is_empty() {
            return virtual_ips;
        }

        let mut tsize: u32 = 0;
        let first = unsafe { GetIpAddrTable(std::ptr::null_mut(), &mut tsize, 0) };
        if first != ERROR_INSUFFICIENT_BUFFER || tsize == 0 {
            return virtual_ips;
        }
        let mut tbuf: Vec<u32> = Vec::new();
        let mut ok = ERROR_INSUFFICIENT_BUFFER;
        for _ in 0..3 {
            let word_len = (tsize as usize).div_ceil(std::mem::size_of::<u32>());
            tbuf.resize(word_len.max(16), 0);
            let table_ptr = tbuf.as_mut_ptr() as *mut MIB_IPADDRTABLE;
            ok = unsafe { GetIpAddrTable(table_ptr, &mut tsize, 0) };
            if ok != ERROR_INSUFFICIENT_BUFFER {
                break;
            }
        }
        if ok != 0 || tbuf.is_empty() {
            return virtual_ips;
        }

        unsafe {
            let table_ptr = tbuf.as_ptr() as *const MIB_IPADDRTABLE;
            let tbuf_bytes = tbuf.len().saturating_mul(std::mem::size_of::<u32>());
            let header_bytes = std::mem::offset_of!(MIB_IPADDRTABLE, table);
            let first_row = (*table_ptr).table.as_ptr();
            let row_bytes = std::mem::size_of_val(&*first_row);
            let max_count = if row_bytes == 0 || tbuf_bytes <= header_bytes {
                0
            } else {
                (tbuf_bytes - header_bytes) / row_bytes
            };
            let count = ((*table_ptr).dwNumEntries as usize).min(max_count);
            for i in 0..count {
                let row = &*first_row.add(i);
                if virtual_indices.contains(&row.dwIndex) {
                    let ip = Ipv4Addr::from(row.dwAddr.to_ne_bytes());
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                        virtual_ips.insert(ip);
                    }
                }
            }
        }
        virtual_ips
    }

    #[cfg(unix)]
    {
        use std::ffi::CStr;
        let mut out = std::collections::HashSet::new();
        unsafe {
            let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
            if libc::getifaddrs(&mut ifap) == 0 && !ifap.is_null() {
                let mut cur = ifap;
                while !cur.is_null() {
                    let ifa = &*cur;
                    if !ifa.ifa_name.is_null() {
                        let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy();
                        if is_virtual_nic_name(&name) {
                            let is_up = (ifa.ifa_flags as i32 & libc::IFF_UP) != 0;
                            if is_up
                                && !ifa.ifa_addr.is_null()
                                && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET
                            {
                                let sa = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                                let ip = Ipv4Addr::from(u32::from_be(sa.sin_addr.s_addr));
                                if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                                    out.insert(ip);
                                }
                            }
                        }
                    }
                    cur = ifa.ifa_next;
                }
                libc::freeifaddrs(ifap);
            }
        }
        out
    }

    #[cfg(not(any(windows, unix)))]
    {
        std::collections::HashSet::new()
    }
}

/// Detect local physical RFC1918 LAN CIDRs (sorted with `192.168.x.x` first for home/office routers).
pub fn detect_physical_private_lan_cidrs() -> Vec<String> {
    let mut cidrs: Vec<(u8, String)> = Vec::new();
    let virtual_ips = detect_virtual_iface_ipv4_addrs();
    for net in detect_occupied_ipv4_networks() {
        if virtual_ips.contains(&net.ip) || is_proxy_fake_ipv4(net.ip) {
            continue;
        }
        let p = net.prefix_len();
        if !(16..=30).contains(&p) {
            continue;
        }
        let cand = format!("{}/{p}", net.network_addr());
        if let Ok((norm_net, norm_p, norm_str)) = validate_and_normalize_private_cidr(&cand, 16, 30) {
            // Skip LanLink's own reserved /24 virtual subnet blocks (never skip real /16 LANs)
            if norm_p == 24 && is_lanlink_virtual_ipv4(norm_net) {
                continue;
            }
            let o = norm_net.octets();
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
    let virtual_ips = detect_virtual_iface_ipv4_addrs();
    for net in detect_occupied_ipv4_networks() {
        if virtual_ips.contains(&net.ip) {
            continue;
        }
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
        if p == 24 && is_lanlink_virtual_ipv4(Ipv4Addr::from(net_u32)) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_virtual_nic_name_matching() {
        assert!(is_virtual_nic_name("vEthernet (WSL (Hyper-V firewall))"));
        assert!(is_virtual_nic_name("VMware Virtual Ethernet Adapter for VMnet8"));
        assert!(is_virtual_nic_name("docker0"));
        assert!(is_virtual_nic_name("virbr0"));
        assert!(is_virtual_nic_name("br-1a2b3c4d"));
        assert!(is_virtual_nic_name("zt7nqwt7uk"));
        assert!(is_virtual_nic_name("Tailscale Tunnel"));
        assert!(is_virtual_nic_name("Mihomo"));
        assert!(is_virtual_nic_name("Clash TUN"));
        assert!(is_virtual_nic_name("utun3"));
        assert!(is_virtual_nic_name("tap0"));

        assert!(!is_virtual_nic_name("Ethernet"));
        assert!(!is_virtual_nic_name("以太网"));
        assert!(!is_virtual_nic_name("Wi-Fi"));
        assert!(!is_virtual_nic_name("enp3s0"));
        assert!(!is_virtual_nic_name("eth0"));
        assert!(!is_virtual_nic_name("Intel(R) Ethernet Controller I225-V"));
    }

    #[test]
    fn test_is_lanlink_virtual_ipv4() {
        assert!(is_lanlink_virtual_ipv4(Ipv4Addr::new(10, 144, 42, 1)));
        assert!(!is_lanlink_virtual_ipv4(Ipv4Addr::new(192, 168, 1, 50)));
        assert!(!is_lanlink_virtual_ipv4(Ipv4Addr::new(192, 168, 144, 1)));
    }

    #[test]
    fn test_cidr_overlaps_occupied_networks_all_prefix_lengths() {
        let corp_slash8 = Ipv4Network::from_prefix(Ipv4Addr::new(10, 0, 0, 1), 8);
        let p2p_slash31 = Ipv4Network::from_prefix(Ipv4Addr::new(172, 16, 5, 2), 31);
        let host_slash32 = Ipv4Network::from_prefix(Ipv4Addr::new(192, 168, 99, 7), 32);
        let live_tun = Ipv4Network::from_prefix(Ipv4Addr::new(10, 144, 144, 1), 24);
        let occupied = vec![corp_slash8, p2p_slash31, host_slash32, live_tun];

        // Enterprise /8, /31 and /32 interfaces must all trigger overlap protection
        assert!(cidr_overlaps_occupied_networks("10.200.1.0/24", &occupied, &[live_tun]));
        assert!(cidr_overlaps_occupied_networks("172.16.5.0/24", &occupied, &[live_tun]));
        assert!(cidr_overlaps_occupied_networks("192.168.99.0/24", &occupied, &[live_tun]));
        // Unrelated LAN must not trigger
        assert!(!cidr_overlaps_occupied_networks("192.168.50.0/24", &occupied, &[live_tun]));
        // A real physical 10.144.x.0/24 NOT in exclude_live_subnets must still be protected
        let phys_10_144 = Ipv4Network::from_prefix(Ipv4Addr::new(10, 144, 20, 1), 24);
        assert!(cidr_overlaps_occupied_networks("10.144.20.0/24", &[phys_10_144], &[]));
        assert!(!cidr_overlaps_occupied_networks("10.144.20.0/24", &[phys_10_144], &[phys_10_144]));
    }

    #[test]
    fn test_parse_vfs_cap_has_net_admin() {
        let mut valid_v2 = [0u8; 20];
        valid_v2[0..4].copy_from_slice(&(0x0200_0001u32).to_le_bytes());
        valid_v2[4..8].copy_from_slice(&(1u32 << 12).to_le_bytes());
        assert!(parse_vfs_cap_has_net_admin(&valid_v2));

        // v3 (24 bytes) with CAP_NET_ADMIN + CAP_NET_BIND_SERVICE
        let mut valid_v3 = [0u8; 24];
        valid_v3[0..4].copy_from_slice(&(0x0300_0001u32).to_le_bytes());
        valid_v3[4..8].copy_from_slice(&((1u32 << 12) | (1u32 << 10)).to_le_bytes());
        assert!(parse_vfs_cap_has_net_admin(&valid_v3));

        // Missing effective flag -> false
        let mut no_eff = valid_v2;
        no_eff[0..4].copy_from_slice(&(0x0200_0000u32).to_le_bytes());
        assert!(!parse_vfs_cap_has_net_admin(&no_eff));

        // Only CAP_NET_BIND_SERVICE (bit 10), missing CAP_NET_ADMIN (bit 12) -> false
        let mut wrong_cap = valid_v2;
        wrong_cap[4..8].copy_from_slice(&(1u32 << 10).to_le_bytes());
        assert!(!parse_vfs_cap_has_net_admin(&wrong_cap));

        // v3 capability with non-zero `rootid` (non-initial user namespace) -> false
        let mut foreign_root_v3 = valid_v3;
        foreign_root_v3[20..24].copy_from_slice(&1000u32.to_le_bytes());
        assert!(!parse_vfs_cap_has_net_admin(&foreign_root_v3));

        // Truncated v3 (20 bytes instead of required 24 bytes) -> false
        assert!(!parse_vfs_cap_has_net_admin(&valid_v3[..20]));

        // Truncated buffer -> false
        assert!(!parse_vfs_cap_has_net_admin(&valid_v2[..12]));
    }
}
