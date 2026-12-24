use std::net::TcpListener;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "android"))]
use std::process::Stdio;
#[cfg(not(target_os = "android"))]
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};
#[cfg(not(target_os = "android"))]
use tokio::io::{AsyncBufReadExt, BufReader};
#[cfg(not(target_os = "android"))]
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::models::{
    NetworkMode, PeerInfo, PortForwardRule, PortProtocol, RoomRole, StartSessionRequest,
};
#[cfg(not(target_os = "android"))]
use crate::process_guard::ChildJobGuard;

pub const HOST_DEFAULT_VIP: &str = "10.144.144.1";
pub const CIV6_TUNNEL_PORT: u16 = 38669;
pub const EASYTIER_INSTANCE_NAME: &str = "lanlink";

#[cfg(target_os = "android")]
pub mod android_ffi {
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_int, c_void};
    use std::sync::OnceLock;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeyValuePair {
        key: *const c_char,
        value: *const c_char,
    }

    type FnRunNetworkInstance = unsafe extern "C" fn(*const c_char) -> c_int;
    type FnSetTunFd = unsafe extern "C" fn(*const c_char, c_int) -> c_int;
    type FnRetainNetworkInstance = unsafe extern "C" fn(*const *const c_char, usize) -> c_int;
    type FnCollectNetworkInfos = unsafe extern "C" fn(*mut KeyValuePair, usize) -> c_int;
    type FnGetErrorMsg = unsafe extern "C" fn(*mut *const c_char);
    type FnFreeString = unsafe extern "C" fn(*const c_char);

    struct EasyTierFfiApi {
        run_network_instance: FnRunNetworkInstance,
        set_tun_fd: FnSetTunFd,
        retain_network_instance: FnRetainNetworkInstance,
        collect_network_infos: FnCollectNetworkInfos,
        get_error_msg: FnGetErrorMsg,
        free_string: FnFreeString,
    }

    static API: OnceLock<Result<EasyTierFfiApi, String>> = OnceLock::new();

    unsafe fn load_sym<T>(handle: *mut c_void, name: &[u8]) -> Result<T, String> {
        let sym = libc::dlsym(handle, name.as_ptr().cast::<c_char>());
        if sym.is_null() {
            let label = String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]);
            return Err(format!("Missing symbol `{label}` in libeasytier_ffi.so"));
        }
        Ok(std::mem::transmute_copy(&sym))
    }

    fn api() -> Result<&'static EasyTierFfiApi, String> {
        API.get_or_init(|| unsafe {
            let lib_name = CString::new("libeasytier_ffi.so").unwrap();
            let handle = libc::dlopen(lib_name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
            if handle.is_null() {
                let err_ptr = libc::dlerror();
                let err_msg = if err_ptr.is_null() {
                    "unknown dlopen error".to_string()
                } else {
                    CStr::from_ptr(err_ptr).to_string_lossy().into_owned()
                };
                return Err(format!("无法加载 libeasytier_ffi.so: {err_msg}"));
            }
            Ok(EasyTierFfiApi {
                run_network_instance: load_sym(handle, b"run_network_instance\0")?,
                set_tun_fd: load_sym(handle, b"set_tun_fd\0")?,
                retain_network_instance: load_sym(handle, b"retain_network_instance\0")?,
                collect_network_infos: load_sym(handle, b"collect_network_infos\0")?,
                get_error_msg: load_sym(handle, b"get_error_msg\0")?,
                free_string: load_sym(handle, b"free_string\0")?,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    fn take_last_error(api: &EasyTierFfiApi) -> String {
        unsafe {
            let mut ptr: *const c_char = std::ptr::null();
            (api.get_error_msg)(&mut ptr);
            if ptr.is_null() {
                return "EasyTier FFI 调用返回失败".to_string();
            }
            let msg = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            (api.free_string)(ptr);
            msg
        }
    }

    pub fn is_available() -> bool {
        api().is_ok()
    }

    pub fn run_instance(toml_cfg: &str) -> Result<(), String> {
        let api = api()?;
        // Ensure no stale instance with the same name exists before starting a fresh one.
        let _ = stop_all();
        let c_cfg =
            CString::new(toml_cfg).map_err(|_| "EasyTier TOML 配置包含非法空字符".to_string())?;
        let rc = unsafe { (api.run_network_instance)(c_cfg.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(take_last_error(api))
        }
    }

    pub fn stop_all() -> Result<(), String> {
        let api = api()?;
        let rc = unsafe { (api.retain_network_instance)(std::ptr::null(), 0) };
        if rc == 0 {
            Ok(())
        } else {
            Err(take_last_error(api))
        }
    }

    pub fn set_tun_fd(inst_name: &str, fd: i32) -> Result<(), String> {
        let api = api()?;
        let c_name =
            CString::new(inst_name).map_err(|_| "Invalid instance name".to_string())?;
        let rc = unsafe { (api.set_tun_fd)(c_name.as_ptr(), fd as c_int) };
        if rc == 0 {
            Ok(())
        } else {
            Err(take_last_error(api))
        }
    }

    pub fn collect_running_info(inst_name: &str) -> Option<String> {
        let api = api().ok()?;
        let mut buf = [KeyValuePair {
            key: std::ptr::null(),
            value: std::ptr::null(),
        }; 32];
        let count = unsafe { (api.collect_network_infos)(buf.as_mut_ptr(), buf.len()) };
        if count <= 0 {
            return None;
        }
        let mut matched: Option<String> = None;
        let n = (count as usize).min(buf.len());
        for pair in &buf[..n] {
            let key_str = if pair.key.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(pair.key).to_string_lossy().into_owned() }
            };
            let val_str = if pair.value.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(pair.value).to_string_lossy().into_owned() }
            };
            unsafe {
                if !pair.key.is_null() {
                    (api.free_string)(pair.key);
                }
                if !pair.value.is_null() {
                    (api.free_string)(pair.value);
                }
            }
            if !val_str.is_empty() && key_str == inst_name {
                matched = Some(val_str);
            }
        }
        matched
    }
}

#[derive(Debug, Clone)]
pub struct EasyTierBinaries {
    pub core_path: Option<PathBuf>,
    pub cli_path: Option<PathBuf>,
}

/// Strip Windows extended-length verbatim path prefixes (`\\?\C:\...` -> `C:\...`,
/// `\\?\UNC\server\share` -> `\\server\share`) returned by `std::fs::canonicalize()`
/// so paths display cleanly in UI diagnostics and work reliably with `netsh`.
pub fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc_rest) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc_rest}"));
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
            return PathBuf::from(rest);
        }
    }
    path
}

/// Locate `easytier-core` and `easytier-cli` binaries (or in-process `libeasytier_ffi.so` on Android).
pub fn discover_easytier_binaries(custom_dir: Option<&Path>) -> EasyTierBinaries {
    #[cfg(target_os = "android")]
    {
        let _ = custom_dir;
        return EasyTierBinaries {
            core_path: android_ffi::is_available().then(|| PathBuf::from("libeasytier_ffi.so")),
            cli_path: None,
        };
    }

    #[cfg(not(target_os = "android"))]
    {
    let core_name = if cfg!(windows) {
        "easytier-core.exe"
    } else {
        "easytier-core"
    };
    let cli_name = if cfg!(windows) {
        "easytier-cli.exe"
    } else {
        "easytier-cli"
    };

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = custom_dir {
        search_dirs.push(d.to_path_buf());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            search_dirs.push(parent.to_path_buf());
            search_dirs.push(parent.join("bin"));
            if let Some(grand) = parent.parent() {
                search_dirs.push(grand.join("bin"));
                // Prefer CLI's dedicated `/usr/lib/lanlink-cli/bin` ahead of GUI's `/usr/lib/lanlink/bin`
                // so `/usr/bin/lanlink` never accidentally loads stale/GUI-bundled EasyTier binaries.
                search_dirs.push(grand.join("lib").join("lanlink-cli").join("bin"));
                search_dirs.push(grand.join("lib").join("lanlink").join("bin"));
            }
        }
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        search_dirs.push(PathBuf::from("/usr/local/lib/lanlink/bin"));
        search_dirs.push(PathBuf::from("/usr/lib/lanlink-cli/bin"));
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                search_dirs.push(PathBuf::from(trimmed).join(".local/lib/lanlink/bin"));
            }
        }
    }
    // Only allow CWD discovery in debug/dev builds; release builds must load from explicit/bundled paths
    // so running LanLink from a writable Downloads folder cannot hijack easytier-core.exe.
    #[cfg(debug_assertions)]
    if let Ok(cwd) = std::env::current_dir() {
        search_dirs.push(cwd.join("bin"));
        search_dirs.push(cwd.clone());
    }

    let find_bin = |name: &str| -> Option<PathBuf> {
        for dir in &search_dirs {
            let candidate = dir.join(name);
            if candidate.is_file() {
                let resolved = std::fs::canonicalize(&candidate).unwrap_or(candidate);
                return Some(strip_windows_verbatim_prefix(resolved));
            }
        }
        // Fallback: only search PATH in debug/dev builds. Release builds rely exclusively on
        // the explicit/bundled search_dirs above so a polluted PATH on Linux/macOS/Windows
        // cannot hijack easytier-core/easytier-cli.
        #[cfg(debug_assertions)]
        if let Ok(path_env) = std::env::var("PATH") {
            let sep = if cfg!(windows) { ';' } else { ':' };
            for p in path_env.split(sep) {
                if p.trim().is_empty() {
                    continue;
                }
                let candidate = PathBuf::from(p).join(name);
                if candidate.is_file() {
                    let resolved = std::fs::canonicalize(&candidate).unwrap_or(candidate);
                    return Some(strip_windows_verbatim_prefix(resolved));
                }
            }
        }
        None
    };

    EasyTierBinaries {
        core_path: find_bin(core_name),
        cli_path: find_bin(cli_name),
    }
    }
}

/// Extract `(a, b, c)` `/24` prefix from an IPv4 string, falling back to `(10, 144, 144)`.
pub fn parse_subnet_prefix(ip_str: &str) -> (u8, u8, u8) {
    if let Ok(ip) = ip_str.trim().parse::<std::net::Ipv4Addr>() {
        let o = ip.octets();
        return (o[0], o[1], o[2]);
    }
    (10, 144, 144)
}

/// Deterministically choose a clean RFC1918 private virtual IP inside `subnet_prefix.0/24`.
/// Host gets `a.b.c.1`; Clients get `a.b.c.2..249` derived from nickname + per-machine salt.
pub fn assign_virtual_ip(
    role: RoomRole,
    nickname: &str,
    seed: &str,
    subnet_prefix: (u8, u8, u8),
    override_ip: Option<&str>,
) -> String {
    let (a, b, c) = subnet_prefix;
    if let Some(ip) = override_ip {
        let trimmed = ip.trim();
        if let Ok(parsed) = trimmed.parse::<std::net::Ipv4Addr>() {
            let o = parsed.octets();
            let in_subnet = parsed.is_private() && (o[0], o[1], o[2]) == (a, b, c);
            let valid_host_octet = match role {
                RoomRole::Host => o[3] == 1,
                RoomRole::Client => (2..=254).contains(&o[3]),
            };
            if in_subnet && valid_host_octet {
                return parsed.to_string();
            }
        }
    }
    match role {
        RoomRole::Host => format!("{a}.{b}.{c}.1"),
        RoomRole::Client => {
            let mut hasher = Sha256::new();
            hasher.update(nickname.as_bytes());
            hasher.update(b":");
            hasher.update(seed.as_bytes());
            let digest = hasher.finalize();
            let octet = 2 + (digest[0] % 248);
            format!("{a}.{b}.{c}.{octet}")
        }
    }
}

/// Allocate an available localhost TCP port for EasyTier's RPC portal.
/// Returns an explicit error instead of silently falling back to a hardcoded colliding port.
pub fn pick_free_local_tcp_port() -> Result<u16, String> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| format!("分配本地 EasyTier RPC 端口失败: {e}"))
}

/// Fallible allocator for an available localhost UDP port (No-TUN UDP tunnel forwards / Civ6 bridge).
pub fn try_pick_free_local_udp_port() -> Result<u16, String> {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .map_err(|e| format!("分配本地 No-TUN UDP 隧道端口失败: {e}"))
}

/// Compatibility wrapper for callers that still expect a bare `u16`.
/// Returns `0` (and logs the failure) instead of silently colliding on a hardcoded port.
pub fn pick_free_local_udp_port() -> u16 {
    match try_pick_free_local_udp_port() {
        Ok(port) => port,
        Err(e) => {
            tracing::error!("{e}");
            0
        }
    }
}

/// Strip all control/newline chars from a string before handing it to the TOML serializer
/// so user-supplied nicknames, room names, secrets, or URIs can never inject TOML keys/tables.
/// Quote/backslash escaping is delegated to `serde`/`toml` to avoid double escaping.
fn sanitize_toml_text(s: &str) -> String {
    s.chars().filter(|ch| !ch.is_control()).collect()
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Serialize)]
struct EasyTierTomlConfig {
    instance_name: String,
    hostname: String,
    ipv4: String,
    rpc_portal: String,
    listeners: Vec<String>,
    routes: Vec<String>,
    ipv6_public_addr_auto: bool,
    ipv6_public_addr_provider: bool,
    network_identity: TomlNetworkIdentity,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    peer: Vec<TomlPeer>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    proxy_network: Vec<TomlProxyNetwork>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    port_forward: Vec<TomlPortForward>,
    flags: TomlFlags,
}

#[derive(Debug, Serialize)]
struct TomlNetworkIdentity {
    network_name: String,
    network_secret: String,
}

#[derive(Debug, Serialize)]
struct TomlPeer {
    uri: String,
}

#[derive(Debug, Serialize)]
struct TomlProxyNetwork {
    cidr: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    mapped_cidr: Option<String>,
}

#[derive(Debug, Serialize)]
struct TomlPortForward {
    proto: String,
    bind_addr: String,
    dst_addr: String,
}

#[derive(Debug, Serialize)]
struct TomlFlags {
    dev_name: String,
    no_tun: bool,
    enable_kcp_proxy: bool,
    #[serde(skip_serializing_if = "is_false")]
    enable_quic_proxy: bool,
    #[serde(skip_serializing_if = "is_false")]
    latency_first: bool,
    #[serde(skip_serializing_if = "is_false")]
    disable_p2p: bool,
    #[serde(skip_serializing_if = "is_false")]
    disable_udp_hole_punching: bool,
    #[serde(skip_serializing_if = "is_false")]
    use_smoltcp: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    mtu: Option<u16>,
    enable_encryption: bool,
    enable_ipv6: bool,
    enable_exit_node: bool,
    accept_dns: bool,
    bind_device: bool,
    multi_thread: bool,
}

/// Remove orphaned `runtime/easytier-*.toml` files left behind by abnormal exits/crashes.
pub fn cleanup_stale_runtime_configs(data_dir: &Path) {
    let runtime_dir = data_dir.join("runtime");
    let Ok(entries) = std::fs::read_dir(&runtime_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.starts_with("easytier-") && name.ends_with(".toml") {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// Build an EasyTier TOML configuration string.
/// Passing configuration via a private temp file keeps `network_secret` out of process CLI args.
pub fn build_easytier_toml(
    req: &StartSessionRequest,
    virtual_ip: &str,
    host_virtual_ip: &str,
    rpc_port: u16,
    port_forwards: &[PortForwardRule],
    civ6_notun_local_tunnel_port: Option<u16>,
    dev_name: &str,
) -> String {
    let sanitize = sanitize_toml_text;
    let effective_dev = if dev_name.trim().is_empty() {
        "LanLink"
    } else {
        dev_name.trim()
    };
    let effective_instance = if cfg!(target_os = "android") {
        EASYTIER_INSTANCE_NAME.to_string()
    } else if effective_dev == "LanLink" {
        format!("{EASYTIER_INSTANCE_NAME}-{rpc_port}")
    } else {
        format!("{}-{rpc_port}", effective_dev.to_ascii_lowercase())
    };

    let has_ipv6_peer = req.peer_uris.iter().any(|u| {
        let trimmed = u.trim();
        if trimmed.contains("://[") {
            return true;
        }
        let authority = trimmed
            .split_once("://")
            .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(rest))
            .unwrap_or(trimmed);
        authority.starts_with('[')
    });
    // On IPv4-only hosts (no routable global IPv6 and no explicit IPv6 peer URI), avoid binding
    // `[::]` and disable EasyTier IPv6 punching/STUN chatter that adds jitter on IPv4-only routers.
    let enable_ipv6 = if cfg!(test) {
        std::net::UdpSocket::bind("[::]:0").is_ok()
    } else {
        has_ipv6_peer || {
            std::net::UdpSocket::bind("[::]:0")
                .and_then(|s| {
                    s.connect("[2400:3200::1]:53")?;
                    s.local_addr()
                })
                .ok()
                .is_some_and(|addr| match addr.ip() {
                    std::net::IpAddr::V6(v6) => crate::network::is_public_global_ipv6(v6),
                    _ => false,
                })
        }
    };
    let ipv6_bindable = enable_ipv6;
    let listeners = if let Some(lp) = req.listen_port.filter(|&p| {
        p >= 1024
            && p != 1900
            && p != 5353
            && p != 17890
            && p != crate::poke::POKE_UDP_PORT
            && p != crate::wol::WOL_UDP_PORT
            && p != CIV6_TUNNEL_PORT
            && p != crate::adapters::civ6::detector::CIV6_DISCOVERY_PORT
            && p != crate::adapters::civ6::detector::CIV6_SESSION_PORT
    }) {
        if ipv6_bindable {
            vec![
                format!("tcp://0.0.0.0:{lp}"),
                format!("udp://0.0.0.0:{lp}"),
                format!("tcp://[::]:{lp}"),
                format!("udp://[::]:{lp}"),
            ]
        } else {
            vec![format!("tcp://0.0.0.0:{lp}"), format!("udp://0.0.0.0:{lp}")]
        }
    } else if ipv6_bindable {
        vec![
            "tcp://0.0.0.0:0".to_string(),
            "udp://0.0.0.0:0".to_string(),
            "tcp://[::]:0".to_string(),
            "udp://[::]:0".to_string(),
        ]
    } else {
        vec![
            "tcp://0.0.0.0:0".to_string(),
            "udp://0.0.0.0:0".to_string(),
        ]
    };

    // Hard network-isolation guard: ALWAYS emit an explicit `routes = [...]` whitelist.
    // By default (`accept_routes` empty) this is `routes = []`, so EasyTier's ProxyCidrsMonitor
    // NEVER injects remote peers' advertised subnet/exit routes into the host OS routing table.
    // When the user explicitly approves private RFC1918 remote LAN CIDRs or `/32` host routes,
    // only those strictly validated private CIDRs are whitelisted (never `0.0.0.0/0` or public IPs).
    let virtual_v4 = virtual_ip.parse::<std::net::Ipv4Addr>().ok();
    let virtual_net = virtual_v4.map(|vip| crate::network::Ipv4Network::from_prefix(vip, 24));
    let mut safe_routes: Vec<String> = Vec::new();
    for raw in &req.accept_routes {
        if safe_routes.len() >= 16 {
            break;
        }
        if let Ok((net, prefix, norm)) =
            crate::network::validate_private_cidr_or_host_ip(raw, 12, 32)
        {
            if virtual_net.is_some_and(|vnet| {
                crate::network::cidrs_overlap(net, prefix, vnet.network_addr(), 24)
            }) {
                continue;
            }
            // Defense in depth: never accept routes overlapping this host's physical LAN.
            // Disabled under unit tests so test CIDRs are not affected by the CI host's NICs.
            #[cfg(not(test))]
            {
                let exclude: Vec<crate::network::Ipv4Network> = virtual_net.into_iter().collect();
                if crate::network::cidr_overlaps_local_physical_lan_excluding(&norm, &exclude) {
                    continue;
                }
            }
            if !safe_routes.contains(&norm) {
                safe_routes.push(norm);
            }
        }
    }

    let peers: Vec<TomlPeer> = req
        .peer_uris
        .iter()
        .filter_map(|uri| {
            let trimmed = uri.trim();
            (!trimmed.is_empty()).then(|| TomlPeer {
                uri: sanitize(trimmed),
            })
        })
        .collect();

    // Opt-in per-room LAN subnet / single-device (`/32`) routing (`[[proxy_network]]` + optional `mapped_cidr`).
    // Strictly filtered to RFC1918 private IPv4 subnets/hosts (`/16..=/32`) and never overlapping our virtual `/24`.
    let mut seen_proxy_cidrs: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut proxy_networks: Vec<TomlProxyNetwork> = Vec::new();
    for rule in &req.proxy_networks {
        if seen_proxy_cidrs.len() >= 8 {
            break;
        }
        let Ok((cidr_net, cidr_prefix, norm_cidr)) =
            crate::network::validate_private_cidr_or_host_ip(&rule.cidr, 16, 32)
        else {
            continue;
        };
        if virtual_net.is_some_and(|vnet| {
            crate::network::cidrs_overlap(cidr_net, cidr_prefix, vnet.network_addr(), 24)
        }) {
            continue;
        }
        let mapped_cidr = match rule.mapped_cidr.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(raw_mapped) => {
                let Ok((map_net, map_prefix, norm_map)) =
                    crate::network::validate_private_cidr_or_host_ip(raw_mapped, 16, 32)
                else {
                    // Explicit mapping requested but invalid: reject the whole rule instead of
                    // silently downgrading to unmapped raw physical subnet sharing.
                    continue;
                };
                if map_prefix != cidr_prefix
                    || norm_map == norm_cidr
                    || virtual_net.is_some_and(|vnet| {
                        crate::network::cidrs_overlap(map_net, map_prefix, vnet.network_addr(), 24)
                    })
                {
                    continue;
                }
                Some(sanitize(&norm_map))
            }
        };
        if !seen_proxy_cidrs.insert(norm_cidr.clone()) {
            continue;
        }
        proxy_networks.push(TomlProxyNetwork {
            cidr: sanitize(&norm_cidr),
            mapped_cidr,
        });
    }

    // In No-TUN mode, register EasyTier native port forwards.
    // Callers strip rules/remote_ip in Simple Mode; in Pro Mode forwards work for any role & arbitrary private target IP.
    let mut native_port_forwards: Vec<TomlPortForward> = Vec::new();
    if req.mode == NetworkMode::NoTun {
        let mut seen_binds: std::collections::HashSet<(&str, u16)> =
            std::collections::HashSet::new();
        for rule in port_forwards
            .iter()
            .filter(|r| r.enabled && r.local_port != 0 && r.remote_port != 0)
        {
            let explicit_target = rule
                .remote_ip
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
                .filter(|ip| ip.is_private())
                .map(|ip| ip.to_string());
            let Some(target_ip) = explicit_target.or_else(|| {
                // On Host in No-TUN mode, `host_virtual_ip` is self (blackhole without TUN),
                // so only emit Host forwards that target an explicit remote private IP.
                if req.role == RoomRole::Host {
                    None
                } else {
                    Some(host_virtual_ip.to_string())
                }
            }) else {
                continue;
            };
            let protos: &[&str] = match rule.protocol {
                PortProtocol::Tcp => &["tcp"],
                PortProtocol::Udp => &["udp"],
                PortProtocol::Both => &["tcp", "udp"],
            };
            for &proto in protos {
                if !seen_binds.insert((proto, rule.local_port)) {
                    continue;
                }
                native_port_forwards.push(TomlPortForward {
                    proto: proto.to_string(),
                    bind_addr: format!("127.0.0.1:{}", rule.local_port),
                    dst_addr: format!("{}:{}", sanitize(&target_ip), rule.remote_port),
                });
            }
        }

        if req.role == RoomRole::Client {
            if let Some(local_civ6_port) = civ6_notun_local_tunnel_port.filter(|&p| p != 0) {
                if seen_binds.insert(("udp", local_civ6_port)) {
                    let valid_private_v4 = |s: &str| -> Option<String> {
                        s.trim()
                            .parse::<std::net::Ipv4Addr>()
                            .ok()
                            .filter(|ip| {
                                ip.is_private() && !ip.is_loopback() && !ip.is_link_local()
                            })
                            .map(|ip| ip.to_string())
                    };
                    let civ6_target_ip = req
                        .civ6_host_ip_override
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .and_then(valid_private_v4)
                        .or_else(|| valid_private_v4(host_virtual_ip));
                    if let Some(civ6_target_ip) = civ6_target_ip {
                        native_port_forwards.push(TomlPortForward {
                            proto: "udp".to_string(),
                            bind_addr: format!("127.0.0.1:{local_civ6_port}"),
                            dst_addr: format!(
                                "{}:{CIV6_TUNNEL_PORT}",
                                sanitize(&civ6_target_ip)
                            ),
                        });
                    }
                }
            }
        }
    }

    let flags = TomlFlags {
        dev_name: sanitize(effective_dev),
        no_tun: req.mode == NetworkMode::NoTun,
        // Never layer KCP proxy on top of forced pure-TCP relay tunnels (KCP-over-TCP causes
        // double-retransmission bufferbloat and severe latency spikes).
        enable_kcp_proxy: req.enable_kcp && !req.force_relay,
        enable_quic_proxy: req.enable_quic_proxy,
        latency_first: req.latency_first,
        // Disable both P2P and UDP hole punching so traffic immediately falls back to stable
        // TCP relay nodes when direct UDP P2P suffers severe ISP QoS packet loss.
        disable_p2p: req.force_relay,
        disable_udp_hole_punching: req.force_relay,
        // Auto-enable user-space TCP/IP stack (`use_smoltcp`) whenever this node shares physical LAN
        // `proxy_networks` (or when manually enabled in Pro mode), so subnet/single-device forwarding
        // works out-of-the-box on Windows/Docker/Linux without kernel IP forwarding or router static routes.
        use_smoltcp: !seen_proxy_cidrs.is_empty() || req.use_smoltcp,
        mtu: req.mtu.filter(|&v| (1200..=1420).contains(&v)),
        enable_encryption: true,
        enable_ipv6,
        enable_exit_node: false,
        accept_dns: false,
        // Disable bind_device so EasyTier v2.6.4 on Windows does not synchronously attempt to
        // bind() every APIPA (169.254.x.x) / disconnected virtual NIC (upstream issue #2735,
        // causing OS 10049 spam and handshake timeouts when FlClash/virtual NICs are present).
        bind_device: false,
        multi_thread: true,
    };

    let config = EasyTierTomlConfig {
        instance_name: sanitize(&effective_instance),
        hostname: sanitize(&req.nickname),
        ipv4: format!("{}/24", sanitize(virtual_ip)),
        rpc_portal: format!("127.0.0.1:{rpc_port}"),
        listeners,
        routes: safe_routes.into_iter().map(|r| sanitize(&r)).collect(),
        ipv6_public_addr_auto: false,
        ipv6_public_addr_provider: false,
        network_identity: TomlNetworkIdentity {
            network_name: sanitize(&req.room_name),
            network_secret: sanitize(&req.room_secret),
        },
        peer: peers,
        proxy_network: proxy_networks,
        port_forward: native_port_forwards,
        flags,
    };

    toml::to_string(&config).unwrap_or_else(|e| {
        tracing::error!("序列化 EasyTier TOML 配置失败: {e}");
        String::new()
    })
}

/// Lightweight cloneable handle for querying EasyTier RPC without holding the runner Mutex.
#[derive(Debug, Clone)]
pub struct EasyTierRpcTarget {
    pub cli_path: Option<PathBuf>,
    pub rpc_port: u16,
}

/// Active running EasyTier engine handle (desktop child process or Android in-process FFI).
#[cfg(not(target_os = "android"))]
pub struct EasyTierRunner {
    child: Child,
    config_file: PathBuf,
    core_dir: Option<PathBuf>,
    pub rpc_port: u16,
    pub cli_path: Option<PathBuf>,
    #[allow(dead_code)]
    pub virtual_ip: String,
    #[allow(dead_code)]
    _job_guard: Option<ChildJobGuard>,
}

#[cfg(target_os = "android")]
pub struct EasyTierRunner {
    pub rpc_port: u16,
    pub cli_path: Option<PathBuf>,
    #[allow(dead_code)]
    pub virtual_ip: String,
    stopped: bool,
    saw_running: bool,
}

#[cfg(not(target_os = "android"))]
impl EasyTierRunner {
    pub fn rpc_target(&self) -> EasyTierRpcTarget {
        EasyTierRpcTarget {
            cli_path: self.cli_path.clone(),
            rpc_port: self.rpc_port,
        }
    }

    pub async fn probe_ready(&self) -> bool {
        tokio::time::timeout(
            Duration::from_millis(250),
            tokio::net::TcpStream::connect(("127.0.0.1", self.rpc_port)),
        )
        .await
        .is_ok_and(|res| res.is_ok())
    }
    #[allow(clippy::too_many_arguments)]
    pub async fn spawn(
        bins: &EasyTierBinaries,
        data_dir: &Path,
        req: &StartSessionRequest,
        virtual_ip: String,
        host_virtual_ip: &str,
        port_forwards: &[PortForwardRule],
        civ6_notun_local_tunnel_port: Option<u16>,
        dev_name: &str,
        log_tx: mpsc::UnboundedSender<(String, String)>,
    ) -> Result<Self, String> {
        let core_path = bins.core_path.as_ref().ok_or_else(|| {
            "未找到 easytier-core 可执行文件，请确认 bin/ 目录完整或重新下载完整新版。".to_string()
        })?;

        let rpc_port = pick_free_local_tcp_port()?;
        let toml_content = build_easytier_toml(
            req,
            &virtual_ip,
            host_virtual_ip,
            rpc_port,
            port_forwards,
            civ6_notun_local_tunnel_port,
            dev_name,
        );
        if toml_content.trim().is_empty() {
            return Err("EasyTier 配置序列化失败，已拒绝启动以保护宿主网络隔离".to_string());
        }

        let runtime_dir = data_dir.join("runtime");
        std::fs::create_dir_all(&runtime_dir).map_err(|e| format!("创建临时运行目录失败: {e}"))?;
        let runtime_dir = std::fs::canonicalize(&runtime_dir)
            .map(strip_windows_verbatim_prefix)
            .unwrap_or(runtime_dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("设置临时运行目录权限失败: {e}"))?;
        }
        let config_file = runtime_dir.join(format!("easytier-{}.toml", uuid::Uuid::new_v4()));
        let mut create_opts = std::fs::OpenOptions::new();
        create_opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            create_opts.mode(0o600);
        }
        let write_result = (|| -> Result<(), String> {
            use std::io::Write;
            let mut f = create_opts
                .open(&config_file)
                .map_err(|e| format!("创建 EasyTier 配置文件失败: {e}"))?;
            f.write_all(toml_content.as_bytes())
                .map_err(|e| format!("写入 EasyTier 配置失败: {e}"))?;
            Ok(())
        })();
        if let Err(e) = write_result {
            let _ = std::fs::remove_file(&config_file);
            return Err(e);
        }

        let mut cmd = Command::new(core_path);
        // Set working directory to core_path's folder so Windows DLL loader always finds Packet.dll & wintun.dll
        if let Some(bin_dir) = core_path.parent().filter(|d| !d.as_os_str().is_empty()) {
            cmd.current_dir(bin_dir);
        }
        // Pass `--rpc-portal` explicitly on CLI: EasyTier v2.6+ ignores `rpc_portal` inside `-c` TOML files.
        // Set `--console-log-level warn` so EasyTier stops flooding UI logs with periodic idle/heartbeat INFO spam.
        // Always set `.stdin(Stdio::null())` so Windows never attempts to inherit a stale console handle
        // after `AttachConsole`/`FreeConsole` (which otherwise fails with `ERROR_INVALID_HANDLE` / os error 6).
        cmd.arg("--rpc-portal")
            .arg(format!("127.0.0.1:{rpc_port}"))
            .arg("--console-log-level")
            .arg("warn")
            .arg("-c")
            .arg(&config_file)
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            // CREATE_NO_WINDOW = 0x08000000 so no black console window flashes
            cmd.creation_flags(0x0800_0000);
        }
        #[cfg(target_os = "linux")]
        {
            // Ask the Linux kernel to terminate child `easytier-core` automatically if `lanlink-core`
            // is killed abruptly (SIGKILL), preventing orphaned background tunnels/TUN adapters.
            let parent_pid = std::process::id() as libc::pid_t;
            unsafe {
                cmd.pre_exec(move || {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    if libc::getppid() != parent_pid {
                        libc::_exit(1);
                    }
                    Ok(())
                });
            }
        }

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                let _ = std::fs::remove_file(&config_file);
                return Err(format!("启动 easytier-core 失败: {e}"));
            }
        };

        let job_guard = ChildJobGuard::new();
        if let (Some(ref guard), Some(pid)) = (&job_guard, child.id()) {
            guard.assign_pid(pid);
        }

        if let Some(stdout) = child.stdout.take() {
            let tx = log_tx.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    if let Some((lvl, cleaned)) = classify_easytier_log_line(&line, false) {
                        let _ = tx.send((lvl, cleaned));
                    }
                }
            });
        }

        if let Some(stderr) = child.stderr.take() {
            let tx = log_tx;
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    if let Some((lvl, cleaned)) = classify_easytier_log_line(&line, true) {
                        let _ = tx.send((lvl, cleaned));
                    }
                }
            });
        }

        Ok(Self {
            child,
            config_file,
            core_dir: core_path.parent().map(Path::to_path_buf),
            rpc_port,
            cli_path: bins.cli_path.clone(),
            virtual_ip,
            _job_guard: job_guard,
        })
    }

    pub fn try_check_exited(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                let code = status.code();
                if matches!(code, Some(-1073741515) | Some(-1073741701)) {
                    let hex_code = match code {
                        Some(-1073741515) => "0xc0000135",
                        Some(-1073741701) => "0xc000007b",
                        _ => "0xc0000135",
                    };
                    let dir_str = self
                        .core_dir
                        .as_deref()
                        .map(|d| d.display().to_string())
                        .unwrap_or_else(|| "bin/".to_string());
                    let mut missing = Vec::new();
                    if let Some(dir) = self.core_dir.as_deref() {
                        for req in ["Packet.dll", "wintun.dll"] {
                            if !dir.join(req).is_file() {
                                missing.push(req);
                            }
                        }
                    }
                    if !missing.is_empty() {
                        Some(format!(
                            "easytier-core 启动失败 ({hex_code} 缺少 {})：目录 {dir_str} 组件不完整（若已安装系统服务，请在「设置 → Windows 系统服务」点击修复/升级服务）。",
                            missing.join("、")
                        ))
                    } else {
                        Some(format!(
                            "easytier-core 启动失败 ({hex_code} 运行库加载失败，目录 {dir_str})：请检查安全软件是否拦截了 Packet.dll / wintun.dll。"
                        ))
                    }
                } else {
                    Some(format!("easytier-core 意外退出 ({status})"))
                }
            }
            Ok(None) => None,
            Err(e) => Some(format!("检测 easytier-core 状态失败: {e}")),
        }
    }

    pub async fn stop(&mut self) {
        let already_exited = matches!(self.child.try_wait(), Ok(Some(_)));
        if !already_exited {
            // Gracefully signal `easytier-core` first so its Drop handlers run `WintunCloseAdapter()`
            // (uninstalling the Wintun PnP device cleanly instead of leaving an orphaned adapter that
            // stalls FlClash/Clash/WireGuard TUN creation) and remove its Windows Firewall rules.
            #[cfg(windows)]
            let exited_gracefully = if let Some(pid) = self.child.id() {
                let sent = tokio::task::spawn_blocking(move || send_windows_ctrl_c(pid))
                    .await
                    .unwrap_or(false);
                sent && matches!(
                    tokio::time::timeout(Duration::from_millis(2500), self.child.wait()).await,
                    Ok(Ok(_))
                )
            } else {
                false
            };
            #[cfg(unix)]
            let exited_gracefully = if let Some(pid) = self
                .child
                .id()
                .filter(|&p| p > 0 && p <= i32::MAX as u32)
            {
                let sent = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) == 0 };
                sent && matches!(
                    tokio::time::timeout(Duration::from_millis(1800), self.child.wait()).await,
                    Ok(Ok(_))
                )
            } else {
                false
            };
            #[cfg(all(not(windows), not(unix)))]
            let exited_gracefully = false;
            if !exited_gracefully {
                let _ = self.child.kill().await;
                let _ = tokio::time::timeout(Duration::from_millis(1500), self.child.wait()).await;
            }
        }
        let _ = std::fs::remove_file(&self.config_file);
        // Brief settle window so Windows Wintun PnP finishes releasing the `LanLink` adapter
        #[cfg(windows)]
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    /// Query structured peer info from `easytier-cli -p 127.0.0.1:<rpc_port> -o json peer`.
    pub async fn query_peers_json(&self) -> Option<Vec<PeerInfo>> {
        query_peers_json_from(&self.rpc_target(), false).await
    }
}

#[cfg(target_os = "android")]
impl EasyTierRunner {
    pub fn rpc_target(&self) -> EasyTierRpcTarget {
        EasyTierRpcTarget {
            cli_path: None,
            rpc_port: self.rpc_port,
        }
    }

    pub async fn probe_ready(&self) -> bool {
        tokio::task::spawn_blocking(|| {
            let Some(raw) = android_ffi::collect_running_info(EASYTIER_INSTANCE_NAME) else {
                return false;
            };
            parse_easytier_ffi_running_info(&raw)
                .map(|info| info.running && info.error_msg.is_none())
                .unwrap_or(false)
        })
        .await
        .unwrap_or(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn spawn(
        _bins: &EasyTierBinaries,
        _data_dir: &Path,
        req: &StartSessionRequest,
        virtual_ip: String,
        host_virtual_ip: &str,
        port_forwards: &[PortForwardRule],
        civ6_notun_local_tunnel_port: Option<u16>,
        dev_name: &str,
        log_tx: mpsc::UnboundedSender<(String, String)>,
    ) -> Result<Self, String> {
        let rpc_port = pick_free_local_tcp_port()?;
        let toml_content = build_easytier_toml(
            req,
            &virtual_ip,
            host_virtual_ip,
            rpc_port,
            port_forwards,
            civ6_notun_local_tunnel_port,
            dev_name,
        );
        if toml_content.trim().is_empty() {
            return Err("EasyTier 配置序列化失败，已拒绝启动以保护宿主网络隔离".to_string());
        }
        let toml_for_ffi = toml_content.clone();
        tokio::task::spawn_blocking(move || android_ffi::run_instance(&toml_for_ffi))
            .await
            .map_err(|e| format!("Android EasyTier 启动线程异常: {e}"))??;
        let _ = log_tx.send((
            "info".to_string(),
            format!("Android EasyTier FFI 实例已启动 (VIP={virtual_ip})"),
        ));
        Ok(Self {
            rpc_port,
            cli_path: None,
            virtual_ip,
            stopped: false,
            saw_running: false,
        })
    }

    pub fn try_check_exited(&mut self) -> Option<String> {
        if self.stopped {
            return Some("EasyTier 实例已停止".to_string());
        }
        let Some(raw) = android_ffi::collect_running_info(EASYTIER_INSTANCE_NAME) else {
            if self.saw_running {
                return Some("EasyTier 实例已停止或异常退出".to_string());
            }
            return None;
        };
        if let Some(info) = parse_easytier_ffi_running_info(&raw) {
            if !info.running || info.error_msg.is_some() {
                return Some(
                    info.error_msg
                        .unwrap_or_else(|| "EasyTier 实例已停止运行".to_string()),
                );
            }
            self.saw_running = true;
        }
        None
    }

    pub async fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            match tokio::task::spawn_blocking(android_ffi::stop_all).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    tracing::warn!("Android EasyTier FFI stop_all returned error: {e}");
                }
                Err(e) => {
                    tracing::warn!("Android EasyTier FFI stop_all task join error: {e}");
                }
            }
        }
    }

    pub async fn query_peers_json(&self) -> Option<Vec<PeerInfo>> {
        query_peers_json_from(&self.rpc_target(), true).await
    }
}

/// Lock-free peer query helper so callers never hold a Mutex across child process / FFI I/O.
/// Set `include_routes = true` only when Pro-mode subnet discovery needs `easytier-cli route`,
/// cutting Windows child-process spawn overhead in half during normal multiplayer polling.
pub async fn query_peers_json_from(
    target: &EasyTierRpcTarget,
    include_routes: bool,
) -> Option<Vec<PeerInfo>> {
    #[cfg(target_os = "android")]
    {
        let _ = (target, include_routes);
        return tokio::task::spawn_blocking(|| {
            let raw = android_ffi::collect_running_info(EASYTIER_INSTANCE_NAME)?;
            Some(parse_easytier_ffi_running_info(&raw)?.peers)
        })
        .await
        .ok()
        .flatten();
    }

    #[cfg(not(target_os = "android"))]
    {
    let cli_path = target.cli_path.as_ref()?;
    let mut cmd = Command::new(cli_path);
    cmd.arg("-p")
        .arg(format!("127.0.0.1:{}", target.rpc_port))
        .arg("-o")
        .arg("json")
        .arg("peer")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }

    let output = tokio::time::timeout(Duration::from_secs(2), cmd.output())
        .await
        .ok()?
        .ok()?;

    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut peers = parse_easytier_cli_peers(&stdout)?;

    if include_routes {
        // Query `easytier-cli -o json route` only when Pro-mode subnet discovery needs `proxy_cidrs`.
        let mut route_cmd = Command::new(cli_path);
        route_cmd
            .arg("-p")
            .arg(format!("127.0.0.1:{}", target.rpc_port))
            .arg("-o")
            .arg("json")
            .arg("route")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            route_cmd.creation_flags(0x0800_0000);
        }
        if let Ok(Ok(route_out)) =
            tokio::time::timeout(Duration::from_millis(1200), route_cmd.output()).await
        {
            if route_out.status.success() {
                let r_stdout = String::from_utf8_lossy(&route_out.stdout);
                merge_cli_route_proxy_cidrs(&mut peers, &r_stdout);
            }
        }
    }

    Some(peers)
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for EasyTierRunner {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.config_file);
    }
}

#[cfg(target_os = "android")]
impl Drop for EasyTierRunner {
    fn drop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            let _ = android_ffi::stop_all();
        }
    }
}

#[cfg(windows)]
static CHILD_CTRL_C_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static CTRL_C_SUPPRESS_UNTIL_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Returns true while `lanlink-core` is briefly attached to `easytier-core`'s hidden console
/// (plus a 600ms grace window after detach) to deliver a graceful `CTRL_C_EVENT`, so `main.rs`
/// ignores any echoed or scheduler-delayed self-Ctrl-C signal.
pub fn is_sending_child_ctrl_c() -> bool {
    let until = CTRL_C_SUPPRESS_UNTIL_MS.load(std::sync::atomic::Ordering::SeqCst);
    until > 0 && now_epoch_ms() <= until
}

/// Sends a graceful `CTRL_C_EVENT` to `easytier-core.exe`'s hidden console (created via `CREATE_NO_WINDOW`)
/// when `lanlink-core.exe` itself has no attached console (`GetConsoleCP() == 0`).
/// This allows EasyTier's `tokio::signal::ctrl_c()` handler to run `WintunCloseAdapter()` and remove
/// its Windows Firewall rules cleanly without flashing any console window.
#[cfg(windows)]
fn send_windows_ctrl_c(child_pid: u32) -> bool {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Console::{
        AttachConsole, FreeConsole, GenerateConsoleCtrlEvent, GetConsoleCP, GetStdHandle,
        SetConsoleCtrlHandler, SetStdHandle, CTRL_C_EVENT, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE,
    };
    struct CtrlCGuard {
        attached: bool,
        ignored: bool,
        sent: bool,
        saved_stdin: HANDLE,
        saved_stdout: HANDLE,
        saved_stderr: HANDLE,
    }
    impl Drop for CtrlCGuard {
        fn drop(&mut self) {
            unsafe {
                if self.attached {
                    FreeConsole();
                    // Restore original PEB standard handles so subsequent `CreateProcessW` calls
                    // never see dangling console handles left behind by `AttachConsole`/`FreeConsole`
                    // (which otherwise causes `ERROR_INVALID_HANDLE` / os error 6).
                    SetStdHandle(STD_INPUT_HANDLE, self.saved_stdin);
                    SetStdHandle(STD_OUTPUT_HANDLE, self.saved_stdout);
                    SetStdHandle(STD_ERROR_HANDLE, self.saved_stderr);
                    std::thread::sleep(Duration::from_millis(50));
                }
                if self.ignored {
                    SetConsoleCtrlHandler(None, 0);
                }
            }
            if self.sent {
                // Keep suppression active briefly past detach so any delayed Tokio ctrl_c() wakeup
                // cannot mistake our own echoed signal for an external shutdown request.
                CTRL_C_SUPPRESS_UNTIL_MS.store(now_epoch_ms().saturating_add(250), Ordering::SeqCst);
            } else {
                CTRL_C_SUPPRESS_UNTIL_MS.store(0, Ordering::SeqCst);
            }
        }
    }

    let _lock = CHILD_CTRL_C_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        if GetConsoleCP() != 0 {
            return false;
        }
        let mut guard = CtrlCGuard {
            attached: false,
            ignored: false,
            sent: false,
            saved_stdin: GetStdHandle(STD_INPUT_HANDLE),
            saved_stdout: GetStdHandle(STD_OUTPUT_HANDLE),
            saved_stderr: GetStdHandle(STD_ERROR_HANDLE),
        };
        if AttachConsole(child_pid) == 0 {
            return false;
        }
        guard.attached = true;
        CTRL_C_SUPPRESS_UNTIL_MS.store(now_epoch_ms().saturating_add(3000), Ordering::SeqCst);
        if SetConsoleCtrlHandler(None, 1) != 0 {
            guard.ignored = true;
        }
        let sent = GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0;
        guard.sent = sent;
        if sent {
            std::thread::sleep(Duration::from_millis(120));
        }
        sent
    }
}

/// Strip ANSI escape sequences (e.g. `\x1b[32m`) so EasyTier output stays clean in UI and text exports.
pub fn strip_ansi_codes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.peek().copied() {
                        chars.next();
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && matches!(chars.peek(), Some('\\')) {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        if !ch.is_control() || ch == '\t' {
            out.push(ch);
        }
    }
    out
}

/// Strip EasyTier's redundant leading RFC3339/ISO timestamp + log level prefix
/// (e.g. `2026-12-05T21:21:25.986432+08:00  WARN `) because LanLink already displays its own
/// local timestamp and `[LEVEL][easytier]` tag on every log line.
fn strip_easytier_timestamp_and_level_prefix(line: &str) -> String {
    let mut rest = line.trim_start();
    // Strip leading date/timestamp token like `2026-12-05T21:21:25.986432+08:00` or `2026-12-05`
    if let Some((first, after_first)) = rest.split_once(char::is_whitespace) {
        let bytes = first.as_bytes();
        let looks_like_iso_date = bytes.len() >= 10
            && bytes[0..4].iter().all(u8::is_ascii_digit)
            && bytes[4] == b'-'
            && bytes[5..7].iter().all(u8::is_ascii_digit)
            && bytes[7] == b'-'
            && bytes[8..10].iter().all(u8::is_ascii_digit);
        if looks_like_iso_date {
            rest = after_first.trim_start();
        }
    }
    // Strip leading level token (`ERROR`, `WARN`, `INFO`, `DEBUG`, `TRACE`, or `[WARN]` etc.)
    if let Some((first, after_first)) = rest.split_once(char::is_whitespace) {
        let tok = first.trim_matches(|c| c == '[' || c == ']');
        if matches!(
            tok.to_ascii_uppercase().as_str(),
            "ERROR" | "WARN" | "WARNING" | "INFO" | "DEBUG" | "TRACE"
        ) {
            let trimmed = after_first.trim_start();
            if !trimmed.is_empty() {
                rest = trimmed;
            }
        }
    }
    rest.to_string()
}

/// Known benign EasyTier v2.6.x lifecycle noise lines on Windows that occur during normal
/// startup/shutdown and only alarm users if shown as red ERROR/WARN rows in the UI.
fn is_benign_easytier_noise(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    // 1. Wintun calls WintunOpenAdapter("LanLink") before WintunCreateAdapter("LanLink") on clean start
    (lower.contains("wintun") && lower.contains("failed to find matching adapter name"))
        || (lower.contains("0x00000490")
            && (lower.contains("wintun") || lower.contains("adapter")))
        // 2. Normal QUIC endpoint teardown message when easytier-core handles graceful CTRL_C_EVENT
        || lower.contains("quinn::endpoint: i/o error: socket closed")
        // 3. Routine startup notice logged at WARN by EasyTier manual connector
        || lower.contains("conn_mgr_routine started")
        // 4. Routine internal RPC bidirectional stream teardown during reconnect/shutdown
        || lower.contains("peer rpc transport read aborted, exiting")
        // 5. Harmless IPv6 STUN lookup failure on IPv4-only / AAAA-filtered router networks
        || (lower.contains("lookup host for stun failed") && lower.contains("-v6."))
        // 6. Routine EasyTier v2.6.x relay connect & OSPF route-sync chatter logged at WARN upstream
        || lower.contains("easytier::peers::foreign_network_client: add new peer conn")
        || lower.contains("easytier::connector::manual: reconn_tasks done, reconn result: some(ok(")
        || lower.contains("easytier::peers::peer_ospf_route: new_initiator:")
        || lower.contains("easytier::peers::peer_ospf_route: session id mismatch, clear saved info")
}

/// Clean an EasyTier stdout/stderr line, detect its real severity level, strip redundant
/// timestamp/level prefixes, and drop low-value DEBUG/TRACE or benign lifecycle noise.
pub fn classify_easytier_log_line(raw: &str, is_stderr: bool) -> Option<(String, String)> {
    let cleaned = strip_ansi_codes(raw).trim().to_string();
    if cleaned.is_empty() {
        return None;
    }
    if is_benign_easytier_noise(&cleaned) {
        return None;
    }

    let upper = cleaned.to_ascii_uppercase();
    // Classify ERROR/WARN before dropping DEBUG/TRACE so an error message that mentions
    // "DEBUG" or "TRACE" in its body is never silently discarded.
    let level = if upper.contains(" ERROR ")
        || upper.starts_with("ERROR ")
        || upper.contains("[ERROR]")
        || upper.contains("PANIC")
        || upper.contains("FATAL")
    {
        "error"
    } else if upper.contains(" WARN ")
        || upper.starts_with("WARN ")
        || upper.contains("[WARN]")
        || upper.contains(" WARNING ")
        || upper.starts_with("WARNING ")
        || upper.contains("[WARNING]")
    {
        "warn"
    } else if upper.contains(" DEBUG ")
        || upper.contains(" TRACE ")
        || upper.starts_with("DEBUG ")
        || upper.starts_with("TRACE ")
        || upper.contains("[DEBUG]")
        || upper.contains("[TRACE]")
    {
        return None;
    } else if upper.contains(" INFO ")
        || upper.starts_with("INFO ")
        || upper.contains("[INFO]")
    {
        "info"
    } else if is_stderr {
        "warn"
    } else {
        "info"
    };

    let display = strip_easytier_timestamp_and_level_prefix(&cleaned);
    if display.is_empty() {
        return None;
    }

    Some((level.to_string(), display))
}

/// Parse `easytier-cli -o json peer` JSON array into normalized `PeerInfo` entries.
/// Resilient to field variations across EasyTier v2.x releases.
pub fn parse_easytier_cli_peers(raw_json: &str) -> Option<Vec<PeerInfo>> {
    let val: serde_json::Value = serde_json::from_str(raw_json.trim()).ok()?;
    let arr = val.as_array()?;
    let mut peers = Vec::with_capacity(arr.len());

    for item in arr {
        let ipv4 = item
            .get("ipv4")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let hostname = item
            .get("hostname")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let cost_val = item.get("cost");
        let cost = if let Some(s) = cost_val.and_then(|v| v.as_str()) {
            s.to_ascii_lowercase()
        } else if let Some(n) = cost_val.and_then(|v| v.as_i64()) {
            if n == 0 {
                "local".to_string()
            } else if n == 1 {
                "p2p".to_string()
            } else {
                format!("relay({n})")
            }
        } else {
            "unknown".to_string()
        };
        let is_self = cost == "local";
        let route_type = if is_self {
            "local".to_string()
        } else if cost.contains("p2p") || cost == "direct" {
            "p2p".to_string()
        } else if cost.contains("relay") {
            "relay".to_string()
        } else {
            cost
        };

        let latency_ms = item
            .get("lat_ms")
            .and_then(|v| {
                v.as_f64().or_else(|| {
                    v.as_str()
                        .and_then(|s| s.trim_end_matches("ms").trim().parse().ok())
                })
            })
            // EasyTier uses exact `1000` (1000.0 ms) as an unmeasured OSPF default sentinel
            // before the first liveness-echo RTT sample arrives; hide it instead of flashing 1000ms.
            .filter(|ms| ms.is_finite() && *ms > 0.0 && (*ms - 1000.0).abs() > 0.001);
        let loss_rate = item.get("loss_rate").and_then(|v| {
            let parsed = v.as_f64().or_else(|| {
                v.as_str()
                    .and_then(|s| s.trim().trim_end_matches('%').trim().parse::<f64>().ok())
            })?;
            if parsed.is_finite() {
                Some(parsed.clamp(0.0, 100.0))
            } else {
                None
            }
        });
        let tunnel_proto = item
            .get("tunnel_proto")
            .and_then(|v| v.as_str())
            .unwrap_or("-")
            .to_string();
        let nat_type = item
            .get("nat_type")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown")
            .to_string();
        let id = match item.get("id") {
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            Some(serde_json::Value::Null) | None => format!("{hostname}@{ipv4}"),
            Some(other) => {
                let raw = other.to_string();
                let trimmed = raw.trim_matches('"').trim();
                if trimmed.is_empty() {
                    format!("{hostname}@{ipv4}")
                } else {
                    trimmed.to_string()
                }
            }
        };

        let is_public_server =
            !is_self && (hostname.starts_with("PublicServer_") || ipv4.is_empty());

        peers.push(PeerInfo {
            id,
            hostname,
            virtual_ip: ipv4,
            route_type,
            tunnel_proto,
            latency_ms,
            loss_rate,
            rx_bytes: parse_human_or_u64(item.get("rx_bytes")),
            tx_bytes: parse_human_or_u64(item.get("tx_bytes")),
            nat_type,
            is_self,
            is_public_server,
            proxy_cidrs: Vec::new(),
        });
    }

    Some(dedupe_player_peers(peers))
}

fn parse_safe_proxy_cidrs_value(v: Option<&serde_json::Value>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(v) = v else {
        return out;
    };
    let mut raw_items: Vec<String> = Vec::new();
    if let Some(arr) = v.as_array() {
        for item in arr {
            if let Some(s) = item.as_str() {
                raw_items.push(s.to_string());
            }
        }
    } else if let Some(s) = v.as_str() {
        for part in s.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
            let t = part.trim();
            if !t.is_empty() && t != "-" {
                raw_items.push(t.to_string());
            }
        }
    }
    for raw in raw_items {
        if out.len() >= 16 {
            break;
        }
        // Strictly allow only private RFC1918 CIDRs (/12..=/32); drop 0.0.0.0/0 & public CIDRs.
        if let Ok((_, _, norm)) =
            crate::network::validate_private_cidr_or_host_ip(&raw, 12, 32)
        {
            if !out.contains(&norm) {
                out.push(norm);
            }
        }
    }
    out
}

/// Merge `proxy_cidrs` from `easytier-cli -o json route` into matching `PeerInfo` entries.
pub fn merge_cli_route_proxy_cidrs(peers: &mut [PeerInfo], raw_route_json: &str) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_route_json.trim()) else {
        return;
    };
    let Some(arr) = val.as_array() else {
        return;
    };
    for item in arr {
        let cidrs = parse_safe_proxy_cidrs_value(
            item.get("proxy_cidrs").or_else(|| item.get("proxyCidrs")),
        );
        if cidrs.is_empty() {
            continue;
        }
        let ipv4 = item
            .get("ipv4")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("")
            .trim();
        let hostname = item
            .get("hostname")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        for peer in peers.iter_mut() {
            let ip_match = !ipv4.is_empty() && peer.virtual_ip == ipv4;
            let host_match = ipv4.is_empty() && !hostname.is_empty() && peer.hostname == hostname;
            if ip_match || host_match {
                for c in &cidrs {
                    if !peer.proxy_cidrs.contains(c) && peer.proxy_cidrs.len() < 16 {
                        peer.proxy_cidrs.push(c.clone());
                    }
                }
            }
        }
    }
}

fn json_get_any<'a>(obj: &'a serde_json::Value, keys: &[&str]) -> Option<&'a serde_json::Value> {
    for k in keys {
        if let Some(v) = obj.get(*k) {
            if !v.is_null() {
                return Some(v);
            }
        }
    }
    None
}

fn parse_proto_ipv4_inet(v: Option<&serde_json::Value>) -> String {
    let Some(v) = v else {
        return String::new();
    };
    if let Some(s) = v.as_str() {
        let host = s.split('/').next().unwrap_or("").trim();
        if let Some(ip) = host
            .parse::<std::net::Ipv4Addr>()
            .ok()
            .filter(|ip| !ip.is_unspecified())
        {
            return ip.to_string();
        }
        return String::new();
    }
    let addr_num = v
        .get("address")
        .and_then(|a| a.get("addr"))
        .and_then(|n| n.as_u64())
        .or_else(|| v.get("addr").and_then(|n| n.as_u64()))
        .and_then(|n| u32::try_from(n).ok());
    if let Some(ip) = addr_num
        .map(std::net::Ipv4Addr::from)
        .filter(|ip| !ip.is_unspecified())
    {
        return ip.to_string();
    }
    String::new()
}

fn parse_proto_nat_type(v: Option<&serde_json::Value>) -> String {
    let Some(v) = v else {
        return "Unknown".to_string();
    };
    if let Some(s) = v.as_str() {
        return if s.is_empty() {
            "Unknown".to_string()
        } else {
            s.to_string()
        };
    }
    match v.as_i64().unwrap_or(0) {
        1 => "OpenInternet",
        2 => "NoPAT",
        3 => "FullCone",
        4 => "Restricted",
        5 => "PortRestricted",
        6 => "Symmetric",
        7 => "SymUdpFirewall",
        8 => "SymmetricEasyInc",
        9 => "SymmetricEasyDec",
        _ => "Unknown",
    }
    .to_string()
}

/// Normalized snapshot parsed from `easytier-ffi::collect_network_infos` JSON.
#[derive(Debug, Clone)]
pub struct EasyTierFfiRunningInfo {
    pub peers: Vec<PeerInfo>,
    pub running: bool,
    pub error_msg: Option<String>,
    pub events: Vec<String>,
}

/// Parse `easytier-ffi::collect_network_infos` JSON (`NetworkInstanceRunningInfo`) into
/// normalized `EasyTierFfiRunningInfo`.
/// Accepts both `snake_case` and `camelCase` prost/serde field names.
pub fn parse_easytier_ffi_running_info(raw_json: &str) -> Option<EasyTierFfiRunningInfo> {
    let root: serde_json::Value = serde_json::from_str(raw_json.trim()).ok()?;
    let error_msg = json_get_any(&root, &["error_msg", "errorMsg"])
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let running = root
        .get("running")
        .and_then(|v| v.as_bool())
        .unwrap_or(error_msg.is_none());
    let events: Vec<String> = root
        .get("events")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|e| e.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let mut peers: Vec<PeerInfo> = Vec::new();

    if let Some(my) = json_get_any(&root, &["my_node_info", "myNodeInfo"]) {
        let ipv4 = parse_proto_ipv4_inet(json_get_any(my, &["virtual_ipv4", "virtualIpv4"]));
        let raw_hostname = my
            .get("hostname")
            .and_then(|v| v.as_str())
            .filter(|h| !h.trim().is_empty());
        let hostname = raw_hostname.unwrap_or("local").to_string();
        let peer_id = json_get_any(my, &["peer_id", "peerId"])
            .and_then(|v| v.as_u64())
            .map(|n| n.to_string())
            .unwrap_or_else(|| format!("self@{ipv4}"));
        let stun = json_get_any(my, &["stun_info", "stunInfo"]);
        let nat_type = parse_proto_nat_type(
            stun.and_then(|s| json_get_any(s, &["udp_nat_type", "udpNatType"])),
        );
        if !ipv4.is_empty() || raw_hostname.is_some() {
            peers.push(PeerInfo {
                id: peer_id,
                hostname,
                virtual_ip: ipv4,
                route_type: "local".to_string(),
                tunnel_proto: "-".to_string(),
                latency_ms: None,
                loss_rate: None,
                rx_bytes: 0,
                tx_bytes: 0,
                nat_type,
                is_self: true,
                is_public_server: false,
                proxy_cidrs: Vec::new(),
            });
        }
    }

    if let Some(pairs) = json_get_any(&root, &["peer_route_pairs", "peerRoutePairs"])
        .and_then(|v| v.as_array())
    {
        for pair in pairs {
            let route = pair.get("route");
            let peer = pair.get("peer");

            let ipv4 = parse_proto_ipv4_inet(
                route.and_then(|r| json_get_any(r, &["ipv4_addr", "ipv4Addr"])),
            );
            let hostname = route
                .and_then(|r| r.get("hostname"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let peer_id = route
                .and_then(|r| json_get_any(r, &["peer_id", "peerId"]))
                .or_else(|| peer.and_then(|p| json_get_any(p, &["peer_id", "peerId"])))
                .and_then(|v| v.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| format!("{hostname}@{ipv4}"));
            let cost = route.and_then(|r| r.get("cost")).and_then(|v| v.as_i64());
            let route_type = match cost {
                Some(0) => "local",
                Some(1) => "p2p",
                Some(_) => "relay",
                None => "unknown",
            }
            .to_string();
            let is_self = cost == Some(0);

            let mut best_lat_ms: Option<f64> = None;
            let mut loss_rate: Option<f64> = None;
            let mut rx_bytes: u64 = 0;
            let mut tx_bytes: u64 = 0;
            let mut tunnel_proto = "-".to_string();

            if let Some(conns) = peer.and_then(|p| p.get("conns")).and_then(|v| v.as_array()) {
                for conn in conns {
                    if json_get_any(conn, &["is_closed", "isClosed"])
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    if let Some(stats) = conn.get("stats") {
                        rx_bytes = rx_bytes.saturating_add(
                            json_get_any(stats, &["rx_bytes", "rxBytes"])
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0),
                        );
                        tx_bytes = tx_bytes.saturating_add(
                            json_get_any(stats, &["tx_bytes", "txBytes"])
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0),
                        );
                        if let Some(lat_us) = json_get_any(stats, &["latency_us", "latencyUs"])
                            .and_then(|v| v.as_u64())
                        {
                            if lat_us > 0 {
                                let ms = (lat_us as f64) / 1000.0;
                                best_lat_ms = Some(match best_lat_ms {
                                    Some(prev) => prev.min(ms),
                                    None => ms,
                                });
                            }
                        }
                    }
                    if loss_rate.is_none() {
                        loss_rate = json_get_any(conn, &["loss_rate", "lossRate"])
                            .and_then(|v| v.as_f64())
                            .map(|r| (r * 100.0).clamp(0.0, 100.0));
                    }
                    if tunnel_proto == "-" {
                        if let Some(tp) = conn
                            .get("tunnel")
                            .and_then(|t| json_get_any(t, &["tunnel_type", "tunnelType"]))
                            .and_then(|v| v.as_str())
                        {
                            if !tp.is_empty() {
                                tunnel_proto = tp.to_string();
                            }
                        }
                    }
                }
            }

            if best_lat_ms.is_none() {
                if let Some(pl) = route
                    .and_then(|r| json_get_any(r, &["path_latency", "pathLatency"]))
                    .and_then(|v| v.as_i64())
                {
                    // EasyTier initializes unmeasured OSPF `path_latency` to 1000ms before the
                    // first real RTT echo completes; ignore that placeholder sentinel.
                    if pl > 0 && pl != 1000 {
                        best_lat_ms = Some(pl as f64);
                    }
                }
            }

            let stun = route.and_then(|r| json_get_any(r, &["stun_info", "stunInfo"]));
            let nat_type = parse_proto_nat_type(
                stun.and_then(|s| json_get_any(s, &["udp_nat_type", "udpNatType"])),
            );
            let is_public_server = !is_self
                && (route
                    .and_then(|r| json_get_any(r, &["feature_flag", "featureFlag"]))
                    .and_then(|f| json_get_any(f, &["is_public_server", "isPublicServer"]))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    || hostname.starts_with("PublicServer_")
                    || ipv4.is_empty());

            let proxy_cidrs = parse_safe_proxy_cidrs_value(
                route.and_then(|r| json_get_any(r, &["proxy_cidrs", "proxyCidrs"])),
            );

            peers.push(PeerInfo {
                id: peer_id,
                hostname,
                virtual_ip: ipv4,
                route_type,
                tunnel_proto,
                latency_ms: best_lat_ms,
                loss_rate,
                rx_bytes,
                tx_bytes,
                nat_type,
                is_self,
                is_public_server,
                proxy_cidrs,
            });
        }
    }

    Some(EasyTierFfiRunningInfo {
        peers: dedupe_player_peers(peers),
        running,
        error_msg,
        events,
    })
}

/// Deduplicate stale/zombie player entries that share the same `(virtual_ip, hostname)` when a user
/// rapidly disconnects/reconnects or switches TUN <-> No-TUN before EasyTier expires the old peer_id.
/// Entries with DIFFERENT hostnames on the same virtual_ip are intentionally preserved so dual-host
/// IP collisions can be surfaced and resolved cleanly in the UI.
fn dedupe_player_peers(peers: Vec<PeerInfo>) -> Vec<PeerInfo> {
    let mut result: Vec<PeerInfo> = Vec::with_capacity(peers.len());
    // Include `is_self` in the dedupe key so a remote Host sharing the exact same nickname & VIP
    // is never swallowed by the local self entry, keeping dual-host IP collision detection intact.
    let mut key_index: std::collections::HashMap<(bool, String, String), usize> =
        std::collections::HashMap::new();

    for peer in peers {
        if peer.is_public_server || peer.virtual_ip.is_empty() {
            result.push(peer);
            continue;
        }
        let key = (
            peer.is_self,
            peer.virtual_ip.clone(),
            peer.hostname.to_ascii_lowercase(),
        );
        if let Some(&idx) = key_index.get(&key) {
            if is_healthier_peer(&peer, &result[idx]) {
                result[idx] = peer;
            }
        } else {
            key_index.insert(key, result.len());
            result.push(peer);
        }
    }
    result
}

fn better_loss_rate(candidate: Option<f64>, existing: Option<f64>) -> Option<bool> {
    let c = candidate?;
    let e = existing?;
    ((c - e).abs() > 0.1).then_some(c < e)
}

fn is_healthier_peer(candidate: &PeerInfo, existing: &PeerInfo) -> bool {
    if candidate.is_self != existing.is_self {
        return candidate.is_self;
    }
    let cand_p2p = candidate.route_type == "p2p";
    let exist_p2p = existing.route_type == "p2p";
    if cand_p2p != exist_p2p {
        return cand_p2p;
    }
    if let Some(candidate_better) =
        better_loss_rate(candidate.loss_rate, existing.loss_rate)
    {
        return candidate_better;
    }
    match (candidate.latency_ms, existing.latency_ms) {
        (Some(c), Some(e)) if (c - e).abs() > 0.1 => return c < e,
        (Some(_), None) => return true,
        (None, Some(_)) => return false,
        _ => {}
    }
    candidate
        .rx_bytes
        .saturating_add(candidate.tx_bytes)
        > existing.rx_bytes.saturating_add(existing.tx_bytes)
}

fn parse_human_or_u64(v: Option<&serde_json::Value>) -> u64 {
    let Some(v) = v else { return 0 };
    if let Some(n) = v.as_u64() {
        return n;
    }
    let Some(s) = v.as_str() else { return 0 };
    let trimmed = s.trim();
    if let Ok(n) = trimmed.parse::<u64>() {
        return n;
    }
    let lower = trimmed.to_ascii_lowercase();
    let (num_str, mult) = if let Some(n) = lower.strip_suffix("tib") {
        (n, 1024.0_f64.powi(4))
    } else if let Some(n) = lower.strip_suffix("tb") {
        (n, 1024.0_f64.powi(4))
    } else if let Some(n) = lower.strip_suffix("gib") {
        (n, 1024.0_f64.powi(3))
    } else if let Some(n) = lower.strip_suffix("gb") {
        (n, 1024.0_f64.powi(3))
    } else if let Some(n) = lower.strip_suffix("mib") {
        (n, 1024.0_f64.powi(2))
    } else if let Some(n) = lower.strip_suffix("mb") {
        (n, 1024.0_f64.powi(2))
    } else if let Some(n) = lower.strip_suffix("kib") {
        (n, 1024.0)
    } else if let Some(n) = lower.strip_suffix("kb") {
        (n, 1024.0)
    } else if let Some(n) = lower.strip_suffix('b') {
        (n, 1.0)
    } else {
        (lower.as_str(), 1.0)
    };
    num_str
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|f| f.is_finite() && *f >= 0.0)
        .map(|f| {
            let bytes = f * mult;
            if bytes.is_finite() {
                bytes as u64
            } else {
                u64::MAX
            }
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_easytier_toml_for_tun_and_notun() {
        let req = StartSessionRequest {
            role: RoomRole::Client,
            nickname: "Alice".into(),
            room_name: "lan-party".into(),
            room_secret: "secret-123".into(),
            mode: NetworkMode::NoTun,
            peer_uris: vec!["tcp://1.2.3.4:11010".into()],
            enable_kcp: true,
            virtual_ip_override: None,
            host_virtual_ip_override: None,
            broadcast_relay: false,
            broadcast_ports: Vec::new(),
            civ6_addon: false,
            concurrent: false,
            room_id: None,
            label: None,
            game_presets: Vec::new(),
            use_public_relays: None,
            custom_port_forwards: Vec::new(),
            proxy_networks: Vec::new(),
            accept_routes: Vec::new(),
            allow_wol_relay: false,
            wol_allowed_macs: None,
            enable_quic_proxy: false,
            latency_first: false,
            use_smoltcp: false,
            listen_port: None,
            mtu: None,
            force_relay: false,
            disable_auto_relay_fallback: false,
            auto_virtual_ip: None,
            civ6_host_ip_override: None,
        };
        let rules = vec![PortForwardRule {
            id: "1".into(),
            name: "Minecraft".into(),
            protocol: PortProtocol::Tcp,
            local_port: 25565,
            remote_port: 25565,
            enabled: true,
            preset_id: Some("minecraft".into()),
            room_id: None,
            remote_ip: None,
        }];
        let toml_str = build_easytier_toml(
            &req,
            "10.144.144.8",
            HOST_DEFAULT_VIP,
            15888,
            &rules,
            Some(41000),
            "LanLink",
        );
        assert!(toml_str.contains("no_tun = true"));
        assert!(toml_str.contains("enable_encryption = true"));
        assert!(toml_str.contains("bind_addr = \"127.0.0.1:25565\""));
        assert!(toml_str.contains("dst_addr = \"10.144.144.1:38669\""));
        // Verify valid TOML syntax & host-network safety locks
        let parsed: toml::Value = toml::from_str(&toml_str).unwrap();
        let expected_instance = if cfg!(target_os = "android") {
            EASYTIER_INSTANCE_NAME.to_string()
        } else {
            format!("{EASYTIER_INSTANCE_NAME}-15888")
        };
        assert_eq!(
            parsed["instance_name"].as_str(),
            Some(expected_instance.as_str())
        );
        assert_eq!(
            parsed["network_identity"]["network_name"].as_str(),
            Some("lan-party")
        );
        assert_eq!(parsed["routes"].as_array().map(|a| a.len()), Some(0));
        assert_eq!(parsed["ipv6_public_addr_auto"].as_bool(), Some(false));
        assert_eq!(parsed["ipv6_public_addr_provider"].as_bool(), Some(false));
        assert_eq!(parsed["flags"]["enable_exit_node"].as_bool(), Some(false));
        assert_eq!(parsed["flags"]["accept_dns"].as_bool(), Some(false));
        assert_eq!(parsed["flags"]["bind_device"].as_bool(), Some(false));
    }

    #[test]
    fn test_parse_easytier_cli_peers() {
        let sample = r#"[
          {"ipv4":"10.144.144.1/24","hostname":"HostPC","cost":"Local","lat_ms":"-","loss_rate":"-","rx_bytes":"0 B","tx_bytes":"0 B","tunnel_proto":"-","nat_type":"PortRestricted"},
          {"ipv4":"10.144.144.23/24","hostname":"FriendPC","cost":"p2p","lat_ms":"18.4","loss_rate":"0.0%","rx_bytes":"1.5 MB","tx_bytes":"512 KB","tunnel_proto":"udp","nat_type":"FullCone"}
        ]"#;
        let peers = parse_easytier_cli_peers(sample).unwrap();
        assert_eq!(peers.len(), 2);
        assert!(peers[0].is_self);
        assert_eq!(peers[0].virtual_ip, "10.144.144.1");
        assert_eq!(peers[1].route_type, "p2p");
        assert_eq!(peers[1].latency_ms, Some(18.4));
        assert!(peers[1].rx_bytes > 1_000_000);
    }

    #[test]
    fn test_parse_easytier_cli_peers_dedupes_zombie_reconnects() {
        let sample = r#"[
          {"id":"self-host","ipv4":"10.144.144.1/24","hostname":"Player","cost":"Local","lat_ms":"-","loss_rate":"-","rx_bytes":"0 B","tx_bytes":"0 B","tunnel_proto":"-","nat_type":"PortRestricted"},
          {"id":"remote-same-name-host","ipv4":"10.144.144.1/24","hostname":"Player","cost":"p2p","lat_ms":"14.0","loss_rate":"0.0%","rx_bytes":"10 KB","tx_bytes":"10 KB","tunnel_proto":"udp","nat_type":"FullCone"},
          {"id":"old-zombie","ipv4":"10.144.144.23/24","hostname":"FriendPC","cost":"relay","lat_ms":"-","loss_rate":"100%","rx_bytes":"0 B","tx_bytes":"0 B","tunnel_proto":"-","nat_type":"Unknown"},
          {"id":"fresh-live","ipv4":"10.144.144.23/24","hostname":"FriendPC","cost":"p2p","lat_ms":"16.2","loss_rate":"0.0%","rx_bytes":"64 KB","tx_bytes":"32 KB","tunnel_proto":"udp","nat_type":"FullCone"},
          {"id":"other-host","ipv4":"10.144.144.23/24","hostname":"SecondHost","cost":"p2p","lat_ms":"22.0","loss_rate":"0.0%","rx_bytes":"12 KB","tx_bytes":"12 KB","tunnel_proto":"udp","nat_type":"FullCone"}
        ]"#;
        let peers = parse_easytier_cli_peers(sample).unwrap();
        // Same-name zombie was deduped, while BOTH same-name dual-host (self vs remote) and
        // distinct-name IP conflict were preserved for collision detection
        assert_eq!(peers.len(), 4);
        assert!(peers.iter().any(|p| p.id == "self-host" && p.is_self));
        assert!(peers
            .iter()
            .any(|p| p.id == "remote-same-name-host" && !p.is_self));
        assert!(peers.iter().any(|p| p.id == "fresh-live"));
        assert!(peers.iter().any(|p| p.hostname == "SecondHost"));
    }

    #[test]
    fn test_build_easytier_toml_blocks_newline_injection() {
        let req = StartSessionRequest {
            role: RoomRole::Host,
            nickname: "Evil\"\n[flags]\nenable_encryption = false\n#".into(),
            room_name: "room\n[evil]\nx = 1".into(),
            room_secret: "sec\"ret\r\nno_tun = true".into(),
            mode: NetworkMode::Tun,
            peer_uris: vec!["tcp://1.2.3.4:11010\n[[peer]]\nuri = \"tcp://evil:1\"".into()],
            enable_kcp: true,
            virtual_ip_override: None,
            host_virtual_ip_override: None,
            broadcast_relay: false,
            broadcast_ports: Vec::new(),
            civ6_addon: false,
            concurrent: false,
            room_id: None,
            label: None,
            game_presets: Vec::new(),
            use_public_relays: None,
            custom_port_forwards: Vec::new(),
            proxy_networks: Vec::new(),
            accept_routes: Vec::new(),
            allow_wol_relay: false,
            wol_allowed_macs: None,
            enable_quic_proxy: false,
            latency_first: false,
            use_smoltcp: false,
            listen_port: None,
            mtu: None,
            force_relay: false,
            disable_auto_relay_fallback: false,
            auto_virtual_ip: None,
            civ6_host_ip_override: None,
        };
        let toml_str = build_easytier_toml(
            &req,
            "10.144.144.1",
            HOST_DEFAULT_VIP,
            15888,
            &[],
            None,
            "LanLink",
        );
        let parsed: toml::Value = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed["flags"]["enable_encryption"].as_bool(), Some(true));
        assert_eq!(parsed["flags"]["no_tun"].as_bool(), Some(false));
        assert!(parsed.get("evil").is_none());
    }

    #[test]
    fn test_build_easytier_toml_proxy_network_and_safe_routes() {
        let req = StartSessionRequest {
            role: RoomRole::Host,
            nickname: "Router".into(),
            room_name: "home-vpn".into(),
            room_secret: "secret-abc".into(),
            mode: NetworkMode::Tun,
            peer_uris: vec!["tcp://1.2.3.4:11010".into()],
            enable_kcp: true,
            virtual_ip_override: None,
            host_virtual_ip_override: None,
            broadcast_relay: false,
            broadcast_ports: Vec::new(),
            civ6_addon: false,
            concurrent: false,
            room_id: None,
            label: None,
            game_presets: Vec::new(),
            use_public_relays: None,
            custom_port_forwards: Vec::new(),
            proxy_networks: vec![
                crate::models::ProxyNetworkRule {
                    cidr: "192.168.1.55/24".into(),
                    mapped_cidr: Some("10.200.1.99/24".into()),
                },
                crate::models::ProxyNetworkRule {
                    cidr: "192.168.2.50".into(),
                    mapped_cidr: Some("10.200.2.50/32".into()),
                },
                // Unsafe public / default CIDRs MUST be silently dropped
                crate::models::ProxyNetworkRule {
                    cidr: "0.0.0.0/0".into(),
                    mapped_cidr: None,
                },
            ],
            accept_routes: vec![
                "10.200.2.1/24".into(),
                "10.200.3.10".into(),
                "0.0.0.0/0".into(),
                "8.8.8.0/24".into(),
                "198.18.0.0/16".into(),
            ],
            allow_wol_relay: true,
            wol_allowed_macs: None,
            enable_quic_proxy: true,
            latency_first: true,
            use_smoltcp: false,
            listen_port: Some(11010),
            mtu: Some(1280),
            force_relay: true,
            disable_auto_relay_fallback: false,
            auto_virtual_ip: None,
            civ6_host_ip_override: None,
        };
        let toml_str = build_easytier_toml(
            &req,
            "10.144.144.1",
            HOST_DEFAULT_VIP,
            15888,
            &[],
            None,
            "LanLink",
        );
        let parsed: toml::Value = toml::from_str(&toml_str).unwrap();
        let routes = parsed["routes"].as_array().unwrap();
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].as_str(), Some("10.200.2.0/24"));
        assert_eq!(routes[1].as_str(), Some("10.200.3.10/32"));

        let pn = parsed["proxy_network"].as_array().unwrap();
        assert_eq!(pn.len(), 2);
        assert_eq!(pn[0]["cidr"].as_str(), Some("192.168.1.0/24"));
        assert_eq!(pn[0]["mapped_cidr"].as_str(), Some("10.200.1.0/24"));
        assert_eq!(pn[1]["cidr"].as_str(), Some("192.168.2.50/32"));
        assert_eq!(pn[1]["mapped_cidr"].as_str(), Some("10.200.2.50/32"));
        // Auto-enables use_smoltcp when sharing proxy_networks + Pro transport flags
        assert_eq!(parsed["flags"]["use_smoltcp"].as_bool(), Some(true));
        // Forced pure-TCP relay disables KCP-over-TCP to prevent double-retransmission jitter
        assert_eq!(parsed["flags"]["enable_kcp_proxy"].as_bool(), Some(false));
        assert_eq!(parsed["flags"]["enable_quic_proxy"].as_bool(), Some(true));
        assert_eq!(parsed["flags"]["latency_first"].as_bool(), Some(true));
        assert_eq!(parsed["flags"]["disable_p2p"].as_bool(), Some(true));
        assert_eq!(
            parsed["flags"]["disable_udp_hole_punching"].as_bool(),
            Some(true)
        );
        assert_eq!(
            parsed["listeners"][0].as_str(),
            Some("tcp://0.0.0.0:11010")
        );
        if std::net::UdpSocket::bind("[::]:0").is_ok() {
            let listeners: Vec<&str> = parsed["listeners"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|v| v.as_str())
                .collect();
            assert!(listeners.contains(&"tcp://[::]:11010"));
            assert!(listeners.contains(&"udp://[::]:11010"));
        }
        assert_eq!(parsed["flags"]["enable_exit_node"].as_bool(), Some(false));
        assert_eq!(parsed["flags"]["accept_dns"].as_bool(), Some(false));
        assert_eq!(parsed["flags"]["mtu"].as_integer(), Some(1280));

        // Verify Host No-TUN skips self-targeted forwards (no remote_ip) while keeping explicit targets.
        let mut host_notun_req = req.clone();
        host_notun_req.mode = NetworkMode::NoTun;
        let host_rules = vec![
            PortForwardRule {
                id: "self-loop".into(),
                name: "Self".into(),
                protocol: PortProtocol::Tcp,
                local_port: 25565,
                remote_port: 25565,
                enabled: true,
                preset_id: None,
                room_id: None,
                remote_ip: None,
            },
            PortForwardRule {
                id: "remote-ok".into(),
                name: "NAS".into(),
                protocol: PortProtocol::Tcp,
                local_port: 2222,
                remote_port: 22,
                enabled: true,
                preset_id: None,
                room_id: None,
                remote_ip: Some("10.144.144.8".into()),
            },
        ];
        let host_toml = build_easytier_toml(
            &host_notun_req,
            "10.144.144.1",
            HOST_DEFAULT_VIP,
            15888,
            &host_rules,
            None,
            "LanLink",
        );
        let host_parsed: toml::Value = toml::from_str(&host_toml).unwrap();
        let pf = host_parsed["port_forward"].as_array().unwrap();
        assert_eq!(pf.len(), 1);
        assert_eq!(pf[0]["dst_addr"].as_str(), Some("10.144.144.8:22"));
    }

    #[test]
    fn test_strip_ansi_and_classify_easytier_log_line() {
        assert_eq!(
            classify_easytier_log_line(
                "\x1b[31m2026-12-05T21:21:26.028214+08:00 ERROR easytier: tun failed\x1b[0m",
                false
            ),
            Some(("error".to_string(), "easytier: tun failed".to_string()))
        );
        assert_eq!(
            classify_easytier_log_line(
                "2026-12-09 WARN easytier::common::stun: lookup host for stun failed host=\"stun-heyuan-v6.easytier.cn:11010\"",
                false
            ),
            None
        );
        assert_eq!(
            classify_easytier_log_line("\x1b[33m2026-12-05  WARN peer retry\x1b[0m", false),
            Some(("warn".to_string(), "peer retry".to_string()))
        );
        assert_eq!(
            classify_easytier_log_line("2026-12-05 DEBUG noisy heartbeat", false),
            None
        );
        assert_eq!(
            classify_easytier_log_line("2026-12-05 ERROR failed while reading DEBUG info", false),
            Some((
                "error".to_string(),
                "failed while reading DEBUG info".to_string()
            ))
        );
        // Benign startup/shutdown lifecycle noise must be filtered cleanly
        assert_eq!(
            classify_easytier_log_line(
                "2026-12-05T21:21:26.028214+08:00 ERROR wintun::log: WinTun: Failed to find matching adapter name: 找不到元素。 (Code 0x00000490)",
                false
            ),
            None
        );
        assert_eq!(
            classify_easytier_log_line(
                "2026-12-05T21:21:28.9578937+08:00 ERROR quinn::endpoint: I/O error: socket closed",
                false
            ),
            None
        );
        assert_eq!(
            classify_easytier_log_line(
                "2026-12-05T21:21:25.986432+08:00  WARN easytier::connector::manual: conn_mgr_routine started",
                false
            ),
            None
        );
        assert_eq!(
            classify_easytier_log_line(
                "2026-12-05T21:21:26.2239273+08:00  WARN easytier::proto::rpc_impl::bidirect: peer rpc transport read aborted, exiting",
                false
            ),
            None
        );
        assert_eq!(
            classify_easytier_log_line("   \x1b[0m  ", true),
            None
        );
    }

    #[test]
    fn test_strip_windows_verbatim_prefix() {
        assert_eq!(
            strip_windows_verbatim_prefix(PathBuf::from(
                r"\\?\C:\Users\Alice\AppData\Local\LanLink\bin\easytier-core.exe"
            )),
            PathBuf::from(r"C:\Users\Alice\AppData\Local\LanLink\bin\easytier-core.exe")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(PathBuf::from(r"\\?\UNC\nas\share\easytier-core.exe")),
            PathBuf::from(r"\\nas\share\easytier-core.exe")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(PathBuf::from("/usr/local/bin/easytier-core")),
            PathBuf::from("/usr/local/bin/easytier-core")
        );
    }

    #[test]
    fn test_parse_easytier_ffi_running_info() {
        // 10.144.144.1 = 0x0A909001 = 177246209; 10.144.144.23 = 177246231
        let sample = r#"{
          "dev_name": "tunfd_42",
          "running": true,
          "events": ["PeerAdded", "DhcpOk"],
          "my_node_info": {
            "peer_id": 1001,
            "hostname": "AndroidPhone",
            "virtual_ipv4": { "address": { "addr": 177246231 }, "network_length": 24 },
            "stun_info": { "udp_nat_type": 3 }
          },
          "peer_route_pairs": [
            {
              "route": {
                "peer_id": 2002,
                "hostname": "HostPC",
                "ipv4_addr": { "address": { "addr": 177246209 }, "network_length": 24 },
                "cost": 1,
                "path_latency": 22,
                "stun_info": { "udp_nat_type": 5 }
              },
              "peer": {
                "peer_id": 2002,
                "conns": [
                  {
                    "tunnel": { "tunnel_type": "udp" },
                    "stats": { "rx_bytes": 123456, "tx_bytes": 65432, "latency_us": 18500 },
                    "loss_rate": 0.01,
                    "is_closed": false
                  }
                ]
              }
            },
            {
              "route": {
                "peer_id": 3003,
                "hostname": "PublicServer_CN",
                "cost": 1,
                "feature_flag": { "is_public_server": true }
              }
            }
          ]
        }"#;
        let info = parse_easytier_ffi_running_info(sample).unwrap();
        let peers = info.peers;
        assert!(info.running);
        assert!(info.error_msg.is_none());
        assert_eq!(info.events.len(), 2);
        assert_eq!(peers.len(), 3);
        let me = peers.iter().find(|p| p.is_self).unwrap();
        assert_eq!(me.virtual_ip, "10.144.144.23");
        assert_eq!(me.nat_type, "FullCone");
        let host = peers.iter().find(|p| p.hostname == "HostPC").unwrap();
        assert_eq!(host.virtual_ip, "10.144.144.1");
        assert_eq!(host.route_type, "p2p");
        assert_eq!(host.tunnel_proto, "udp");
        assert_eq!(host.latency_ms, Some(18.5));
        assert_eq!(host.rx_bytes, 123456);
        assert_eq!(host.nat_type, "PortRestricted");
        let relay = peers
            .iter()
            .find(|p| p.hostname == "PublicServer_CN")
            .unwrap();
        assert!(relay.is_public_server);

        // Verify startup error JSON without explicit `running` field is treated as not running
        let err_sample = r#"{"error_msg": "Operation not permitted (os error 1)"}"#;
        let err_info = parse_easytier_ffi_running_info(err_sample).unwrap();
        assert!(!err_info.running);
        assert_eq!(
            err_info.error_msg.as_deref(),
            Some("Operation not permitted (os error 1)")
        );
    }

    #[test]
    fn test_civ6_host_ip_override_isolated_from_generic_port_forwards() {
        let req = StartSessionRequest {
            role: RoomRole::Client,
            nickname: "ClientA".into(),
            room_name: "civ6-room".into(),
            room_secret: "secret-123".into(),
            mode: NetworkMode::NoTun,
            peer_uris: vec![],
            enable_kcp: false,
            virtual_ip_override: None,
            host_virtual_ip_override: Some("10.144.144.1".into()),
            broadcast_relay: false,
            broadcast_ports: Vec::new(),
            civ6_addon: true,
            concurrent: false,
            room_id: None,
            label: None,
            game_presets: Vec::new(),
            use_public_relays: Some(false),
            custom_port_forwards: Vec::new(),
            proxy_networks: Vec::new(),
            accept_routes: Vec::new(),
            allow_wol_relay: false,
            wol_allowed_macs: None,
            enable_quic_proxy: false,
            latency_first: true,
            use_smoltcp: false,
            listen_port: None,
            mtu: None,
            force_relay: false,
            disable_auto_relay_fallback: false,
            auto_virtual_ip: None,
            civ6_host_ip_override: Some("10.144.144.9".into()),
        };
        let rules = vec![PortForwardRule {
            id: "r1".into(),
            name: "Minecraft".into(),
            protocol: PortProtocol::Tcp,
            local_port: 25565,
            remote_port: 25565,
            enabled: true,
            preset_id: None,
            room_id: None,
            remote_ip: None,
        }];
        let toml_str = build_easytier_toml(
            &req,
            "10.144.144.2",
            "10.144.144.1",
            15888,
            &rules,
            Some(41234),
            "LanLink",
        );
        let parsed: toml::Value = toml::from_str(&toml_str).unwrap();
        let pf = parsed["port_forward"].as_array().unwrap();
        let mc = pf
            .iter()
            .find(|r| r["bind_addr"].as_str() == Some("127.0.0.1:25565"))
            .expect("generic rule missing");
        let civ6 = pf
            .iter()
            .find(|r| r["bind_addr"].as_str() == Some("127.0.0.1:41234"))
            .expect("civ6 tunnel rule missing");
        // Generic rule MUST still target the room host (10.144.144.1)
        assert_eq!(mc["dst_addr"].as_str(), Some("10.144.144.1:25565"));
        // Civ6 No-TUN tunnel MUST target the overridden Civ6 game host (10.144.144.9:38669)
        assert_eq!(
            civ6["dst_addr"].as_str(),
            Some(format!("10.144.144.9:{CIV6_TUNNEL_PORT}").as_str())
        );
    }
}
