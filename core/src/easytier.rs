use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::models::{
    NetworkMode, PeerInfo, PortForwardRule, PortProtocol, RoomRole, StartSessionRequest,
};
use crate::process_guard::ChildJobGuard;

pub const HOST_DEFAULT_VIP: &str = "10.144.144.1";
pub const CIV6_TUNNEL_PORT: u16 = 38669;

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

/// Locate `easytier-core` and `easytier-cli` binaries.
pub fn discover_easytier_binaries(custom_dir: Option<&Path>) -> EasyTierBinaries {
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
            }
        }
    }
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
        // Fallback: check PATH (skip empty PATH entries to avoid bare relative names)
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
pub fn pick_free_local_tcp_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(15888)
}

/// Allocate an available localhost UDP port for No-TUN UDP tunnel forwards (e.g. Civ6 bridge).
pub fn pick_free_local_udp_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .unwrap_or(38670)
}

/// Safely escape a string for TOML basic string literals, stripping all control/newline chars
/// so user-supplied nicknames, room names, secrets, or URIs can never inject TOML keys/tables.
fn sanitize_toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' | '\0' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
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
) -> String {
    let mut lines = Vec::new();
    let esc = sanitize_toml_string;

    lines.push(format!("hostname = \"{}\"", esc(&req.nickname)));
    lines.push(format!("ipv4 = \"{virtual_ip}/24\""));
    lines.push(format!("rpc_portal = \"127.0.0.1:{rpc_port}\""));
    lines.push("listeners = [\"tcp://0.0.0.0:0\", \"udp://0.0.0.0:0\"]".to_string());
    // Hard network-isolation guard: lock manual routes to an empty list so EasyTier's
    // ProxyCidrsMonitor NEVER accepts or injects remote peers' advertised subnet/exit routes
    // (e.g. 0.0.0.0/0 or 192.168.1.0/24) into the host OS routing table. Only the adapter's
    // own `/24` virtual LAN subnet is reachable via `LanLink`.
    lines.push("routes = []".to_string());
    lines.push("ipv6_public_addr_auto = false".to_string());
    lines.push("ipv6_public_addr_provider = false".to_string());
    lines.push(String::new());

    lines.push("[network_identity]".to_string());
    lines.push(format!("network_name = \"{}\"", esc(&req.room_name)));
    lines.push(format!("network_secret = \"{}\"", esc(&req.room_secret)));
    lines.push(String::new());

    for uri in &req.peer_uris {
        let trimmed = uri.trim();
        if !trimmed.is_empty() {
            lines.push("[[peer]]".to_string());
            lines.push(format!("uri = \"{}\"", esc(trimmed)));
            lines.push(String::new());
        }
    }

    // In No-TUN mode, register EasyTier native port forwards for clients
    if req.mode == NetworkMode::NoTun && req.role == RoomRole::Client {
        let mut seen_binds: std::collections::HashSet<(&str, u16)> =
            std::collections::HashSet::new();
        for rule in port_forwards.iter().filter(|r| r.enabled) {
            let protos: &[&str] = match rule.protocol {
                PortProtocol::Tcp => &["tcp"],
                PortProtocol::Udp => &["udp"],
                PortProtocol::Both => &["tcp", "udp"],
            };
            for &proto in protos {
                if !seen_binds.insert((proto, rule.local_port)) {
                    continue;
                }
                lines.push("[[port_forward]]".to_string());
                lines.push(format!("proto = \"{proto}\""));
                lines.push(format!("bind_addr = \"127.0.0.1:{}\"", rule.local_port));
                lines.push(format!(
                    "dst_addr = \"{host_virtual_ip}:{}\"",
                    rule.remote_port
                ));
                lines.push(String::new());
            }
        }

        if let Some(local_civ6_port) = civ6_notun_local_tunnel_port {
            if seen_binds.insert(("udp", local_civ6_port)) {
                lines.push("[[port_forward]]".to_string());
                lines.push("proto = \"udp\"".to_string());
                lines.push(format!("bind_addr = \"127.0.0.1:{local_civ6_port}\""));
                lines.push(format!(
                    "dst_addr = \"{host_virtual_ip}:{CIV6_TUNNEL_PORT}\""
                ));
                lines.push(String::new());
            }
        }
    }

    lines.push("[flags]".to_string());
    lines.push("dev_name = \"LanLink\"".to_string());
    lines.push(format!("no_tun = {}", req.mode == NetworkMode::NoTun));
    lines.push(format!("enable_kcp_proxy = {}", req.enable_kcp));
    lines.push("enable_encryption = true".to_string());
    lines.push("enable_ipv6 = true".to_string());
    lines.push("enable_exit_node = false".to_string());
    lines.push("accept_dns = false".to_string());
    // Disable bind_device so EasyTier v2.6.4 on Windows does not synchronously attempt to
    // bind() every APIPA (169.254.x.x) / disconnected virtual NIC (upstream issue #2735,
    // causing OS 10049 spam and handshake timeouts when FlClash/virtual NICs are present).
    lines.push("bind_device = false".to_string());
    lines.push("multi_thread = true".to_string());

    lines.join("\n")
}

/// Lightweight cloneable handle for querying EasyTier RPC without holding the runner Mutex.
#[derive(Debug, Clone)]
pub struct EasyTierRpcTarget {
    pub cli_path: Option<PathBuf>,
    pub rpc_port: u16,
}

/// Active running EasyTier child process handle.
pub struct EasyTierRunner {
    child: Child,
    config_file: PathBuf,
    pub rpc_port: u16,
    pub cli_path: Option<PathBuf>,
    #[allow(dead_code)]
    pub virtual_ip: String,
    #[allow(dead_code)]
    _job_guard: Option<ChildJobGuard>,
}

impl EasyTierRunner {
    pub fn rpc_target(&self) -> EasyTierRpcTarget {
        EasyTierRpcTarget {
            cli_path: self.cli_path.clone(),
            rpc_port: self.rpc_port,
        }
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
        log_tx: mpsc::UnboundedSender<(String, String)>,
    ) -> Result<Self, String> {
        let core_path = bins.core_path.as_ref().ok_or_else(|| {
            "未找到 easytier-core 可执行文件，请确认 bin/ 目录完整或重新下载完整新版。".to_string()
        })?;

        let rpc_port = pick_free_local_tcp_port();
        let toml_content = build_easytier_toml(
            req,
            &virtual_ip,
            host_virtual_ip,
            rpc_port,
            port_forwards,
            civ6_notun_local_tunnel_port,
        );

        let runtime_dir = data_dir.join("runtime");
        std::fs::create_dir_all(&runtime_dir).map_err(|e| format!("创建临时运行目录失败: {e}"))?;
        let config_file = runtime_dir.join(format!("easytier-{}.toml", uuid::Uuid::new_v4()));
        std::fs::write(&config_file, toml_content)
            .map_err(|e| format!("写入 EasyTier 配置失败: {e}"))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&config_file, std::fs::Permissions::from_mode(0o600));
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

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 easytier-core 失败: {e}"))?;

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
                    Some(
                        "easytier-core 启动失败 (0xc0000135 缺少运行库 DLL)：请确认 bin/ 目录下包含 Packet.dll 与 wintun.dll。"
                            .to_string(),
                    )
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
            #[cfg(not(windows))]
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
        query_peers_json_from(&self.rpc_target()).await
    }
}

/// Lock-free peer query helper so callers never hold a Mutex across child process I/O.
pub async fn query_peers_json_from(target: &EasyTierRpcTarget) -> Option<Vec<PeerInfo>> {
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
    parse_easytier_cli_peers(&stdout)
}

impl Drop for EasyTierRunner {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.config_file);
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
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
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
        || lower.contains("0x00000490")
        // 2. Normal QUIC endpoint teardown message when easytier-core handles graceful CTRL_C_EVENT
        || lower.contains("quinn::endpoint: i/o error: socket closed")
        // 3. Routine startup notice logged at WARN by EasyTier manual connector
        || lower.contains("conn_mgr_routine started")
        // 4. Routine internal RPC bidirectional stream teardown during reconnect/shutdown
        || lower.contains("peer rpc transport read aborted, exiting")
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
            .to_string();
        let hostname = item
            .get("hostname")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let cost = item
            .get("cost")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_ascii_lowercase();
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

        let latency_ms = item.get("lat_ms").and_then(|v| {
            v.as_f64().or_else(|| {
                v.as_str()
                    .and_then(|s| s.trim_end_matches("ms").trim().parse().ok())
            })
        });
        let loss_rate = item.get("loss_rate").and_then(|v| {
            v.as_f64().or_else(|| {
                v.as_str()
                    .and_then(|s| s.trim_end_matches('%').trim().parse().ok())
            })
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
        let id = item
            .get("id")
            .map(|v| v.to_string().trim_matches('"').to_string())
            .unwrap_or_else(|| format!("{hostname}@{ipv4}"));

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
        });
    }

    Some(dedupe_player_peers(peers))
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

fn is_healthier_peer(candidate: &PeerInfo, existing: &PeerInfo) -> bool {
    if candidate.is_self != existing.is_self {
        return candidate.is_self;
    }
    let cand_p2p = candidate.route_type == "p2p";
    let exist_p2p = existing.route_type == "p2p";
    if cand_p2p != exist_p2p {
        return cand_p2p;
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
    let (num_str, mult) = if let Some(n) = lower.strip_suffix("gb") {
        (n, 1024.0 * 1024.0 * 1024.0)
    } else if let Some(n) = lower.strip_suffix("mb") {
        (n, 1024.0 * 1024.0)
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
        .map(|f| (f * mult) as u64)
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
        };
        let rules = vec![PortForwardRule {
            id: "1".into(),
            name: "Minecraft".into(),
            protocol: PortProtocol::Tcp,
            local_port: 25565,
            remote_port: 25565,
            enabled: true,
            preset_id: Some("minecraft".into()),
        }];
        let toml_str = build_easytier_toml(
            &req,
            "10.144.144.8",
            HOST_DEFAULT_VIP,
            15888,
            &rules,
            Some(41000),
        );
        assert!(toml_str.contains("no_tun = true"));
        assert!(toml_str.contains("enable_encryption = true"));
        assert!(toml_str.contains("bind_addr = \"127.0.0.1:25565\""));
        assert!(toml_str.contains("dst_addr = \"10.144.144.1:38669\""));
        // Verify valid TOML syntax & host-network safety locks
        let parsed: toml::Value = toml::from_str(&toml_str).unwrap();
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
        };
        let toml_str =
            build_easytier_toml(&req, "10.144.144.1", HOST_DEFAULT_VIP, 15888, &[], None);
        let parsed: toml::Value = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed["flags"]["enable_encryption"].as_bool(), Some(true));
        assert_eq!(parsed["flags"]["no_tun"].as_bool(), Some(false));
        assert!(parsed.get("evil").is_none());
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
}
