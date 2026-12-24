use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use lanlink_core::backup::{ExportBackupResponse, ImportBackupResponse};
use lanlink_core::models::{
    AddPortForwardRequest, AppSnapshot, GamePreset, GenerateInviteRequest, GenerateInviteResponse,
    NetworkMode, PokePeerRequest, RoomProfile, RoomProfileInput, SessionStatus, StartSessionRequest,
    UserSettings, WakeWolRequest, WakeWolResponse, WsEvent,
};
#[cfg(all(unix, not(target_os = "android")))]
use lanlink_core::network::is_elevated_admin;
use lanlink_core::state::AppState;

use crate::ui::Palette;
use crate::DEFAULT_DAEMON_PORT;

#[cfg(all(unix, not(target_os = "android")))]
pub(crate) fn is_unix_root() -> bool {
    is_elevated_admin()
}

pub(crate) fn default_cli_data_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LANLINK_DATA_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("LanLink");
        }
    }
    #[cfg(all(unix, not(target_os = "android")))]
    if is_unix_root() {
        return PathBuf::from("/etc/lanlink");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("lanlink");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".config").join("lanlink");
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("LanLink");
        }
    }
    PathBuf::from(".lanlink-data")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DaemonMeta {
    pub(crate) pid: u32,
    pub(crate) port: u16,
    pub(crate) token: String,
    pub(crate) version: String,
    pub(crate) started_at: String,
}

pub(crate) fn daemon_meta_path(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon.json")
}

pub(crate) fn daemon_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon.log")
}

pub(crate) fn autostart_rooms_path(data_dir: &Path) -> PathBuf {
    data_dir.join("autostart_rooms.json")
}

pub(crate) fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("无法创建目录 {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("无法将目录 {} 权限设置为 0700: {e}", dir.display()))?;
    }
    Ok(())
}

pub(crate) fn write_private_file_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("lanlink");
    let tmp = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    {
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = opts
            .open(&tmp)
            .map_err(|e| format!("写入 {} 失败: {e}", tmp.display()))?;
        if let Err(e) = file.write_all(content) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("写入 {} 失败: {e}", tmp.display()));
        }
        if let Err(e) = file.sync_all() {
            let _ = fs::remove_file(&tmp);
            return Err(format!("同步 {} 失败: {e}", tmp.display()));
        }
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("替换 {} 失败: {e}", path.display()));
    }
    #[cfg(unix)]
    {
        match fs::File::open(parent) {
            Ok(dir) => {
                if let Err(e) = dir.sync_all() {
                    tracing::warn!("同步目录 {} 失败: {e}", parent.display());
                }
            }
            Err(e) => {
                tracing::warn!("无法打开目录 {} 以同步元数据: {e}", parent.display());
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) struct DaemonLockGuard {
    _file: fs::File,
}

#[cfg(unix)]
pub(crate) fn acquire_daemon_lock(data_dir: &Path) -> Result<DaemonLockGuard, String> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    let lock_path = data_dir.join("daemon.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&lock_path)
        .map_err(|e| format!("打开守护进程锁文件失败: {e}"))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return Err("另一个 LanLink 守护进程正在运行或启动中".to_string());
    }
    Ok(DaemonLockGuard { _file: file })
}

const MAX_DAEMON_STATE_FILE_BYTES: u64 = 64 * 1024;

fn read_regular_file_limited(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(path).ok()?;
    let opened_meta = file.metadata().ok()?;
    if !opened_meta.is_file() || opened_meta.len() > max_bytes {
        return None;
    }
    use std::io::Read;
    let mut limited = file.take(max_bytes + 1);
    let mut buf = Vec::new();
    limited.read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

pub(crate) fn read_daemon_meta(data_dir: &Path) -> Option<DaemonMeta> {
    let raw = read_regular_file_limited(&daemon_meta_path(data_dir), MAX_DAEMON_STATE_FILE_BYTES)?;
    serde_json::from_str::<DaemonMeta>(&raw).ok()
}

pub(crate) fn read_autostart_rooms(data_dir: &Path) -> Vec<String> {
    let Some(raw) =
        read_regular_file_limited(&autostart_rooms_path(data_dir), MAX_DAEMON_STATE_FILE_BYTES)
    else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default()
}

pub(crate) fn write_autostart_rooms(data_dir: &Path, room_ids: &[String]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(room_ids)
        .map_err(|e| format!("序列化自启动房间列表失败: {e}"))?;
    write_private_file_atomic(&autostart_rooms_path(data_dir), &json)
}

pub(crate) fn generate_random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[cfg(all(unix, not(target_os = "android")))]
pub(crate) fn has_systemd_unit() -> bool {
    Path::new("/run/systemd/system").is_dir()
        && Path::new("/etc/systemd/system/lanlink.service").is_file()
}

#[cfg(all(unix, not(target_os = "android")))]
pub(crate) fn has_procd_init() -> bool {
    Path::new("/sbin/procd").exists() && Path::new("/etc/init.d/lanlink").is_file()
}

pub(crate) fn is_systemd_active() -> bool {
    #[cfg(all(unix, not(target_os = "android")))]
    {
        if !has_systemd_unit() {
            return false;
        }
        Command::new("systemctl")
            .args(["is-active", "--quiet", "lanlink"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(all(unix, not(target_os = "android"))))]
    {
        false
    }
}

pub(crate) fn is_procd_active() -> bool {
    #[cfg(all(unix, not(target_os = "android")))]
    {
        if !has_procd_init() {
            return false;
        }
        Command::new("/etc/init.d/lanlink")
            .arg("running")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(all(unix, not(target_os = "android"))))]
    {
        false
    }
}

// ============================================================================
// Daemon HTTP Client (talks to background `lanlink daemon` on 127.0.0.1)
// ============================================================================

fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub(crate) struct DaemonClient {
    base_url: String,
    token: String,
    pub(crate) pid: u32,
    agent: ureq::Agent,
}

impl DaemonClient {
    pub(crate) fn from_meta(meta: &DaemonMeta) -> Self {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(3))
            .timeout_read(Duration::from_secs(45))
            .timeout_write(Duration::from_secs(10))
            .build();
        Self {
            base_url: format!("http://127.0.0.1:{}", meta.port),
            token: meta.token.clone(),
            pid: meta.pid,
            agent,
        }
    }

    pub(crate) fn try_connect(data_dir: &Path) -> Option<Self> {
        let meta = read_daemon_meta(data_dir)?;
        let quick_agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_millis(800))
            .timeout_read(Duration::from_millis(1500))
            .build();
        // Cryptographically verify the listener proves possession of `meta.token` via
        // HMAC-SHA256 challenge-response BEFORE transmitting `X-LanLink-Token`.
        let challenge = generate_random_token();
        let challenge_hex = &challenge[..32.min(challenge.len())];
        let health_url = format!(
            "http://127.0.0.1:{}/api/v1/health?challenge={}",
            meta.port, challenge_hex
        );
        let health_val: serde_json::Value = quick_agent
            .get(&health_url)
            .call()
            .ok()?
            .into_string()
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())?;
        if health_val.get("service").and_then(|v| v.as_str()) != Some("lanlink-core") {
            return None;
        }
        let boot_nonce = health_val
            .get("boot_nonce")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let auth_proof = health_val
            .get("auth_proof")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if boot_nonce.is_empty() || auth_proof.len() != 64 {
            return None;
        }
        let expected_proof =
            lanlink_core::api::compute_core_identity_proof(&meta.token, boot_nonce, challenge_hex);
        if !lanlink_core::crypto::constant_time_eq(
            auth_proof.to_ascii_lowercase().as_bytes(),
            expected_proof.as_bytes(),
        ) {
            return None;
        }

        let url = format!("http://127.0.0.1:{}/api/v1/snapshot", meta.port);
        let ok = quick_agent
            .get(&url)
            .set("X-LanLink-Token", &meta.token)
            .call()
            .is_ok();
        if ok {
            Some(Self::from_meta(&meta))
        } else {
            None
        }
    }

    pub(crate) fn ensure_running(
        data_dir: &Path,
        easytier_dir: Option<&Path>,
        pal: Palette,
    ) -> Result<Self, String> {
        if let Some(client) = Self::try_connect(data_dir) {
            return Ok(client);
        }

        // Friendly guidance if a non-root user runs `lanlink` while root's systemd service is installed
        #[cfg(all(unix, not(target_os = "android")))]
        if !is_unix_root() && has_systemd_unit() && data_dir != Path::new("/etc/lanlink") {
            pal.warn("检测到系统级服务 lanlink.service 已安装；若需管理该系统服务请使用 `sudo lanlink`（当前将以普通用户独立后台运行）。");
        }
        #[cfg(not(all(unix, not(target_os = "android"))))]
        let _ = pal;

        // If root + systemd or OpenWrt procd service is installed and managing /etc/lanlink, start via init
        #[cfg(all(unix, not(target_os = "android")))]
        if is_unix_root() && data_dir == Path::new("/etc/lanlink") {
            let init_attempt: Option<(&str, std::io::Result<std::process::ExitStatus>)> =
                if has_systemd_unit() {
                    Some((
                        "systemd",
                        Command::new("systemctl")
                            .args(["start", "lanlink"])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status(),
                    ))
                } else if has_procd_init() {
                    Some((
                        "procd",
                        Command::new("/etc/init.d/lanlink")
                            .arg("start")
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status(),
                    ))
                } else {
                    None
                };
            if let Some((init_kind, result)) = init_attempt {
                match result {
                    Ok(status) if status.success() => {}
                    Ok(status) => {
                        return Err(format!(
                            "通过 {init_kind} 启动 lanlink 服务失败（{status}），请检查服务日志（systemctl status lanlink / journalctl -u lanlink 或 logread）"
                        ));
                    }
                    Err(e) => {
                        return Err(format!(
                            "无法调用 {init_kind} 启动 lanlink 服务: {e}；请检查服务日志"
                        ));
                    }
                }
                let deadline = Instant::now() + Duration::from_secs(6);
                while Instant::now() < deadline {
                    if let Some(client) = Self::try_connect(data_dir) {
                        return Ok(client);
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
                return Err(format!(
                    "已通过 {init_kind} 启动 lanlink 服务，但等待后台守护进程就绪超时；请检查服务日志（systemctl status lanlink / journalctl -u lanlink 或 logread）后重试，避免重复拉起独立守护进程"
                ));
            }
        }

        // Otherwise spawn a detached background daemon process (survives SSH disconnect!)
        ensure_private_dir(data_dir)?;
        let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
        let log_path = daemon_log_path(data_dir);
        let mut log_opts = OpenOptions::new();
        log_opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            log_opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let log_file = log_opts
            .open(&log_path)
            .map_err(|e| format!("无法打开后台日志文件 {}: {e}", log_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = log_file.set_permissions(fs::Permissions::from_mode(0o600)) {
                tracing::warn!(
                    "无法将后台日志文件 {} 权限收紧为 0600: {e}",
                    log_path.display()
                );
            }
        }
        let log_err = log_file
            .try_clone()
            .map_err(|e| format!("无法复制日志句柄: {e}"))?;

        let mut cmd = Command::new(&exe);
        cmd.arg("daemon")
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--auto-reconnect")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err));
        if let Some(et) = easytier_dir {
            cmd.arg("--easytier-dir").arg(et);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: setsid() is async-signal-safe and detaches the daemon into its own session
            // so closing SSH / terminal SIGHUP will never kill the running VPN/EasyTier sessions.
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Detach from the parent console without creating a new console window so the daemon
            // survives terminal/GUI closure on Windows.
            cmd.creation_flags(lanlink_core::win_util::DETACHED_PROCESS);
        }

        cmd.spawn()
            .map_err(|e| format!("启动后台守护进程失败: {e}"))?;

        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Some(client) = Self::try_connect(data_dir) {
                return Ok(client);
            }
            std::thread::sleep(Duration::from_millis(120));
        }

        Err(format!(
            "后台守护进程启动超时，请检查日志: {}",
            daemon_log_path(data_dir).display()
        ))
    }

    fn parse_response<T: for<'de> Deserialize<'de>>(
        res: Result<ureq::Response, ureq::Error>,
    ) -> Result<T, String> {
        match res {
            Ok(resp) => {
                let text = resp
                    .into_string()
                    .map_err(|e| format!("读取响应失败: {e}"))?;
                serde_json::from_str::<T>(&text).map_err(|e| format!("解析响应 JSON 失败: {e}"))
            }
            Err(ureq::Error::Status(code, resp)) => {
                let text = resp.into_string().unwrap_or_default();
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(msg) = val.get("error").and_then(|v| v.as_str()) {
                        return Err(msg.to_string());
                    }
                }
                Err(format!("服务返回错误 (HTTP {code}): {text}"))
            }
            Err(e) => Err(format!("连接后台守护进程失败: {e}")),
        }
    }

    fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let res = self
            .agent
            .get(&url)
            .set("X-LanLink-Token", &self.token)
            .call();
        Self::parse_response(res)
    }

    pub(crate) fn post_json<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let payload = serde_json::to_string(body).map_err(|e| format!("序列化请求失败: {e}"))?;
        let res = self
            .agent
            .post(&url)
            .set("X-LanLink-Token", &self.token)
            .set("Content-Type", "application/json")
            .send_string(&payload);
        Self::parse_response(res)
    }

    fn post_empty<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let res = self
            .agent
            .post(&url)
            .set("X-LanLink-Token", &self.token)
            .set("Content-Type", "application/json")
            .send_string("{}");
        Self::parse_response(res)
    }

    fn put_json<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let payload = serde_json::to_string(body).map_err(|e| format!("序列化请求失败: {e}"))?;
        let res = self
            .agent
            .put(&url)
            .set("X-LanLink-Token", &self.token)
            .set("Content-Type", "application/json")
            .send_string(&payload);
        Self::parse_response(res)
    }

    fn delete<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let res = self
            .agent
            .delete(&url)
            .set("X-LanLink-Token", &self.token)
            .call();
        Self::parse_response(res)
    }

    pub(crate) fn snapshot(&self) -> Result<AppSnapshot, String> {
        self.get("/api/v1/snapshot")
    }

    pub(crate) fn create_room(&self, input: &RoomProfileInput) -> Result<RoomProfile, String> {
        self.post_json("/api/v1/rooms", input)
    }

    pub(crate) fn update_room(
        &self,
        id: &str,
        input: &RoomProfileInput,
    ) -> Result<RoomProfile, String> {
        self.put_json(&format!("/api/v1/rooms/{}", encode_path_segment(id)), input)
    }

    pub(crate) fn wake_wol(&self, req: &WakeWolRequest) -> Result<WakeWolResponse, String> {
        self.post_json("/api/v1/wol/wake", req)
    }

    pub(crate) fn local_subnets(&self) -> Vec<String> {
        self.get::<serde_json::Value>("/api/v1/network/local-subnets")
            .ok()
            .and_then(|v| {
                v.get("subnets")?
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
            })
            .unwrap_or_default()
    }

    pub(crate) fn create_quick_room(
        &self,
        label: Option<String>,
        mode: Option<NetworkMode>,
    ) -> Result<RoomProfile, String> {
        self.post_json(
            "/api/v1/rooms/quick",
            &serde_json::json!({
                "label": label,
                "mode": mode,
            }),
        )
    }

    pub(crate) fn get_game_presets(&self) -> Result<Vec<GamePreset>, String> {
        self.get("/api/v1/games/presets")
    }

    pub(crate) fn delete_room(&self, id: &str) -> Result<(), String> {
        let _: serde_json::Value =
            self.delete(&format!("/api/v1/rooms/{}", encode_path_segment(id)))?;
        Ok(())
    }

    pub(crate) fn select_room(&self, id: &str) -> Result<(), String> {
        let _: serde_json::Value =
            self.post_empty(&format!("/api/v1/rooms/{}/select", encode_path_segment(id)))?;
        Ok(())
    }

    pub(crate) fn start_active_room(
        &self,
        room_id: Option<&str>,
        concurrent: bool,
    ) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/rooms/start-active",
            &serde_json::json!({
                "room_id": room_id,
                "concurrent": concurrent,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn start_quick_host(
        &self,
        mode: Option<NetworkMode>,
        concurrent: bool,
    ) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/quick-host",
            &serde_json::json!({
                "mode": mode,
                "concurrent": concurrent,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn start_session(&self, req: &StartSessionRequest) -> Result<(), String> {
        let _: serde_json::Value = self.post_json("/api/v1/session/start", req)?;
        Ok(())
    }

    pub(crate) fn save_current_session(
        &self,
        label: Option<String>,
        session_id: Option<String>,
    ) -> Result<RoomProfile, String> {
        self.post_json(
            "/api/v1/session/save-current",
            &serde_json::json!({
                "label": label,
                "session_id": session_id,
            }),
        )
    }

    pub(crate) fn stop_session(&self, session_id: Option<&str>, all: bool) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/stop",
            &serde_json::json!({
                "session_id": session_id,
                "all": all,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn focus_session(&self, session_id: &str) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/focus",
            &serde_json::json!({ "session_id": session_id }),
        )?;
        Ok(())
    }

    pub(crate) fn poke_peer(&self, req: &PokePeerRequest) -> Result<String, String> {
        let val: serde_json::Value = self.post_json("/api/v1/session/poke", req)?;
        Ok(val
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("成员")
            .to_string())
    }

    pub(crate) fn switch_mode(
        &self,
        mode: NetworkMode,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/mode",
            &serde_json::json!({
                "mode": mode,
                "session_id": session_id,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn restart_session(
        &self,
        session_id: &str,
        expected_generation: Option<u64>,
    ) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/restart",
            &serde_json::json!({
                "session_id": session_id,
                "expected_generation": expected_generation,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn generate_invite(
        &self,
        req: &GenerateInviteRequest,
    ) -> Result<GenerateInviteResponse, String> {
        self.post_json("/api/v1/invite/generate", req)
    }

    pub(crate) fn ping_all_relays(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/relays/ping-all")?;
        Ok(())
    }

    pub(crate) fn sync_public_relays(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/relays/sync-public")?;
        Ok(())
    }

    pub(crate) fn toggle_relay(&self, id: &str, enabled: bool) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            &format!("/api/v1/relays/{}/toggle", encode_path_segment(id)),
            &serde_json::json!({ "enabled": enabled }),
        )?;
        Ok(())
    }

    pub(crate) fn toggle_game_preset(
        &self,
        preset_id: &str,
        enable: bool,
    ) -> Result<bool, String> {
        let val: serde_json::Value = self.post_json(
            "/api/v1/games/presets/toggle",
            &serde_json::json!({
                "preset_id": preset_id,
                "enable": enable,
            }),
        )?;
        Ok(val
            .get("changed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    pub(crate) fn add_port_forward(&self, req: &AddPortForwardRequest) -> Result<(), String> {
        let _: serde_json::Value = self.post_json("/api/v1/games/forwards", req)?;
        Ok(())
    }

    pub(crate) fn delete_port_forward(&self, id: &str) -> Result<(), String> {
        let _: serde_json::Value =
            self.delete(&format!("/api/v1/games/forwards/{}", encode_path_segment(id)))?;
        Ok(())
    }

    pub(crate) fn toggle_broadcast(
        &self,
        enable: bool,
        ports: Option<Vec<u16>>,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/games/broadcast/toggle",
            &serde_json::json!({
                "enable": enable,
                "ports": ports,
                "session_id": session_id,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn update_settings(&self, settings: &UserSettings) -> Result<(), String> {
        let _: serde_json::Value = self.put_json("/api/v1/settings", settings)?;
        Ok(())
    }

    pub(crate) fn run_diagnostics(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/diagnostics/run")?;
        Ok(())
    }

    pub(crate) fn export_backup(&self, passphrase: &str) -> Result<ExportBackupResponse, String> {
        self.post_json(
            "/api/v1/backup/export",
            &serde_json::json!({ "passphrase": passphrase }),
        )
    }

    pub(crate) fn import_backup(
        &self,
        passphrase: &str,
        blob: &str,
        replace: bool,
        apply_settings: bool,
    ) -> Result<ImportBackupResponse, String> {
        self.post_json(
            "/api/v1/backup/import",
            &serde_json::json!({
                "passphrase": passphrase,
                "blob": blob,
                "mode": if replace { "replace" } else { "merge" },
                "apply_settings": apply_settings,
            }),
        )
    }

    pub(crate) fn shutdown_daemon(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/shutdown")?;
        Ok(())
    }
}

// ============================================================================
// Daemon Server Mode (`lanlink daemon`)
// ============================================================================

pub(crate) fn pick_available_port(preferred: u16) -> Result<u16, String> {
    if preferred == 0 {
        return Err("守护进程端口不能为 0（请指定 1-65535 的有效端口）".to_string());
    }
    if TcpListener::bind(("127.0.0.1", preferred)).is_ok() {
        return Ok(preferred);
    }
    if preferred == DEFAULT_DAEMON_PORT {
        for p in (DEFAULT_DAEMON_PORT + 1)..=(DEFAULT_DAEMON_PORT + 40) {
            if TcpListener::bind(("127.0.0.1", p)).is_ok() {
                return Ok(p);
            }
        }
    }
    Err(format!("本地端口 127.0.0.1:{preferred} 已被占用"))
}

pub(crate) async fn wait_daemon_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

pub(crate) async fn run_daemon_mode(
    data_dir: PathBuf,
    easytier_dir: Option<PathBuf>,
    preferred_port: u16,
    auto_reconnect: bool,
) -> Result<(), String> {
    ensure_private_dir(&data_dir)?;

    // Avoid launching a duplicate daemon for the same data_dir
    if DaemonClient::try_connect(&data_dir).is_some() {
        tracing::info!(
            "LanLink daemon already running for data_dir={}",
            data_dir.display()
        );
        return Ok(());
    }

    // Ignore SIGHUP so SSH closure never tears down detached background daemons
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut sighup) = signal(SignalKind::hangup()) {
            tokio::spawn(async move {
                while sighup.recv().await.is_some() {}
            });
        }
    }

    #[cfg(unix)]
    let _daemon_lock = acquire_daemon_lock(&data_dir)?;
    #[cfg(windows)]
    let _daemon_lock = {
        use std::os::windows::fs::OpenOptionsExt;
        // Exclusive non-shared handle (`share_mode(0)`) prevents two Windows CLI daemons
        // from concurrently racing on the same `data_dir` and clobbering `daemon.json`.
        let lock_path = data_dir.join("daemon.lock");
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&lock_path)
            .map_err(|_| {
                format!(
                    "数据目录 {} 已有另一个 lanlink daemon 正在运行",
                    data_dir.display()
                )
            })?
    };

    let port = pick_available_port(preferred_port)?;
    let token = generate_random_token();
    let my_pid = std::process::id();
    let meta = DaemonMeta {
        pid: my_pid,
        port,
        token: token.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        started_at: chrono::Utc::now().to_rfc3339(),
    };
    let meta_json =
        serde_json::to_vec_pretty(&meta).map_err(|e| format!("序列化 daemon.json 失败: {e}"))?;

    let shutdown_notify = Arc::new(Notify::new());
    let daemon_shutting_down = Arc::new(AtomicBool::new(false));

    // Handle SIGTERM / SIGINT cleanly without erasing autostart_rooms.json on reboot
    {
        let sn = shutdown_notify.clone();
        let flag = daemon_shutting_down.clone();
        tokio::spawn(async move {
            wait_daemon_shutdown_signal().await;
            flag.store(true, Ordering::SeqCst);
            sn.notify_one();
        });
    }

    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<Arc<AppState>, String>>();
    let data_dir_watch = data_dir.clone();
    let flag_watch = daemon_shutting_down.clone();

    tokio::spawn(async move {
        let Ok(Ok(Ok(state))) = tokio::task::spawn_blocking(move || ready_rx.recv()).await else {
            return;
        };

        // Only publish daemon.json AFTER TcpListener::bind succeeded so a failed launch never clobbers a live daemon.
        if let Err(e) = write_private_file_atomic(&daemon_meta_path(&data_dir_watch), &meta_json) {
            tracing::error!("写入 daemon.json 失败: {e}");
        }

        // 1. Auto-reconnect saved rooms that were running before reboot/restart
        let mut retained_failed_ids: Vec<String> = Vec::new();
        let mut seen_any_active = auto_reconnect;
        if auto_reconnect {
            let saved_ids = read_autostart_rooms(&data_dir_watch);
            if !saved_ids.is_empty() {
                let snap = state.snapshot().await;
                let valid_ids: Vec<String> = saved_ids
                    .into_iter()
                    .filter(|id| snap.rooms.iter().any(|r| &r.id == id))
                    .collect();
                let mut connected_count = 0usize;
                for (idx, room_id) in valid_ids.iter().enumerate() {
                    if flag_watch.load(Ordering::SeqCst) || state.is_shutting_down() {
                        break;
                    }
                    tracing::info!(
                        "Auto-reconnecting saved room {} ({}/{})",
                        room_id,
                        idx + 1,
                        valid_ids.len()
                    );
                    match state
                        .start_active_room(Some(room_id), connected_count > 0)
                        .await
                    {
                        Ok(()) => {
                            connected_count += 1;
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Auto-reconnect room {} failed (preserved for next retry): {}",
                                room_id,
                                e
                            );
                            if !retained_failed_ids.contains(room_id) {
                                retained_failed_ids.push(room_id.clone());
                            }
                        }
                    }
                }
            }
        }

        // 2. Continuously sync active saved rooms -> autostart_rooms.json (unless shutting down)
        let mut rx = state.ws_tx.subscribe();
        let mut last_written: Option<Vec<String>> = None;
        loop {
            let data = match rx.recv().await {
                Ok(WsEvent::Snapshot { data }) => data,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    if flag_watch.load(Ordering::SeqCst) || state.is_shutting_down() {
                        break;
                    }
                    Box::new(state.snapshot().await)
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            if flag_watch.load(Ordering::SeqCst) || state.is_shutting_down() {
                break;
            }
            // Preserve autostart list on transient startup error when 0 sessions are active
            if data.sessions.is_empty() && data.session.status == SessionStatus::Error {
                continue;
            }
            let mut active_saved: Vec<String> = Vec::new();
            for entry in &data.sessions {
                // Include `Starting` as well as `Connected` so a transient hot-reload
                // never wipes saved auto-reconnect rooms to `[]`.
                if matches!(
                    entry.session.status,
                    SessionStatus::Connected | SessionStatus::Starting
                ) {
                    if let Some(rid) = &entry.room_id {
                        if !active_saved.contains(rid) {
                            active_saved.push(rid.clone());
                        }
                    }
                }
            }
            if !active_saved.is_empty() {
                seen_any_active = true;
                retained_failed_ids.retain(|rid| !active_saved.contains(rid));
            } else if !seen_any_active {
                // When started with `--auto-reconnect=false`, do not wipe prior saved
                // autostart_rooms.json on the initial idle snapshot before any room runs.
                continue;
            }
            // Drop any retained failed room that was deleted from persisted rooms.
            retained_failed_ids.retain(|rid| data.rooms.iter().any(|r| &r.id == rid));
            for rid in &retained_failed_ids {
                if !active_saved.contains(rid) {
                    active_saved.push(rid.clone());
                }
            }
            if last_written.as_ref() != Some(&active_saved) {
                match write_autostart_rooms(&data_dir_watch, &active_saved) {
                    Ok(()) => {
                        last_written = Some(active_saved);
                    }
                    Err(e) => {
                        tracing::warn!("写入自启动房间列表失败（将在下次快照重试）: {e}");
                    }
                }
            }
        }
    });

    let res = lanlink_core::run_core_server_with_mode(
        port,
        data_dir.clone(),
        easytier_dir,
        None,
        Some(token),
        None,
        "cli-daemon".to_string(),
        shutdown_notify,
        Some(ready_tx),
        false,
    )
    .await;

    // Clean up daemon.json if it still belongs to us
    if let Some(cur) = read_daemon_meta(&data_dir) {
        if cur.pid == my_pid {
            let _ = fs::remove_file(daemon_meta_path(&data_dir));
        }
    }

    res
}

#[cfg(unix)]
pub(crate) fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(raw) => {
                if let Some(state) = raw
                    .rfind(')')
                    .and_then(|close_paren| raw.get(close_paren + 2..))
                    .and_then(|rest| rest.chars().next())
                {
                    return state != 'Z' && state != 'X';
                }
            }
            Err(_) => return false,
        }
    }
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc == 0 {
        true
    } else {
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

#[cfg(windows)]
pub(crate) fn is_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code) != 0;
        CloseHandle(handle);
        // 259 == STILL_ACTIVE
        ok && exit_code == 259
    }
}

pub(crate) fn stop_daemon_service(
    data_dir: &Path,
    client: Option<&DaemonClient>,
    pal: Palette,
) -> Result<(), String> {
    #[cfg(all(unix, not(target_os = "android")))]
    if is_unix_root() && data_dir == Path::new("/etc/lanlink") {
        if is_systemd_active() {
            let status = Command::new("systemctl")
                .args(["stop", "lanlink"])
                .status()
                .map_err(|e| format!("停止 systemd 服务失败: {e}"))?;
            if !status.success() {
                return Err(format!("systemctl stop lanlink 返回失败: {status}"));
            }
            pal.ok("已停止 systemd 后台服务 (lanlink.service)");
            return Ok(());
        }
        if is_procd_active() {
            let status = Command::new("/etc/init.d/lanlink")
                .arg("stop")
                .status()
                .map_err(|e| format!("停止 OpenWrt procd 服务失败: {e}"))?;
            if !status.success() {
                return Err(format!("/etc/init.d/lanlink stop 返回失败: {status}"));
            }
            pal.ok("已停止 OpenWrt procd 后台服务 (/etc/init.d/lanlink)");
            return Ok(());
        }
    }
    if let Some(c) = client {
        c.shutdown_daemon()
            .map_err(|e| format!("停止后台守护进程失败: {e}"))?;
        pal.ok("已停止 LanLink 后台守护进程");
    } else if let Some(c) = DaemonClient::try_connect(data_dir) {
        c.shutdown_daemon()
            .map_err(|e| format!("停止后台守护进程失败: {e}"))?;
        pal.ok("已停止 LanLink 后台守护进程");
    } else {
        pal.info("后台守护进程当前未运行。");
    }
    Ok(())
}
