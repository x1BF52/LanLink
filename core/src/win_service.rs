use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::WindowsServiceStatus;

pub const SERVICE_NAME: &str = "LanLinkService";
#[cfg(windows)]
pub const SERVICE_DISPLAY_NAME: &str = "LanLink Virtual LAN Service";
#[cfg(windows)]
pub const SERVICE_DESCRIPTION: &str =
    "LanLink 无人值守虚拟局域网后台服务（开机锁屏前自动连接预设房间，支持桌面端热挂载管理）";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ServiceMeta {
    pub version: String,
    pub user_data_dir: String,
    #[serde(default)]
    pub installer_sid: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
}

/// Root directory for Windows Service deployment (`C:\ProgramData\LanLink`).
pub fn service_root_dir() -> PathBuf {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
        // Never trust the mutable `%PROGRAMDATA%` environment variable for a SYSTEM service
        // deployment root; derive it from the OS-reported Windows directory drive instead.
        let mut size: u32 = 260;
        for _ in 0..2 {
            let mut buf = vec![0u16; size as usize];
            let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), size) };
            if len == 0 {
                break;
            }
            let len_usize = len as usize;
            if len_usize < buf.len() {
                let win_dir = String::from_utf16_lossy(&buf[..len_usize]);
                let trimmed = win_dir.trim();
                let bytes = trimmed.as_bytes();
                if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                    let drive = (bytes[0] as char).to_ascii_uppercase();
                    return PathBuf::from(format!("{drive}:\\ProgramData\\LanLink"));
                }
                break;
            }
            if len_usize > 32_768 {
                break;
            }
            size = len;
        }
        PathBuf::from(r"C:\ProgramData\LanLink")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/var/lib/lanlink")
    }
}

pub fn service_bin_dir() -> PathBuf {
    service_root_dir().join("service")
}

pub fn service_data_dir() -> PathBuf {
    service_root_dir().join("data")
}

pub fn service_token_path() -> PathBuf {
    service_bin_dir().join("service_token.txt")
}

pub fn service_meta_path() -> PathBuf {
    service_bin_dir().join("service_meta.json")
}

pub fn headless_token_path(data_dir: &Path) -> PathBuf {
    data_dir.join("headless_token.txt")
}

pub fn generate_runtime_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn read_trimmed_token(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim().to_string();
    (trimmed.len() >= 32 && trimmed.len() <= 256 && !trimmed.chars().any(char::is_control))
        .then_some(trimmed)
}

/// Parse `sc.exe query` output into `(installed, running, strictly_stopped)` across localized Windows.
pub fn parse_sc_query_state_full(output: &str) -> (bool, bool, bool) {
    let upper = output.to_ascii_uppercase();
    if upper.contains("1060") || upper.contains("DOES NOT EXIST") || upper.trim().is_empty() {
        return (false, false, true);
    }
    let mut installed = false;
    let mut running = false;
    let mut stopped = false;
    for line in upper.lines() {
        let trimmed = line.trim();
        if trimmed.contains("SERVICE_NAME")
            || trimmed.contains("TYPE")
            || trimmed.contains("STATE")
            || trimmed.contains("WIN32_OWN_PROCESS")
            || trimmed.contains(SERVICE_NAME.to_ascii_uppercase().as_str())
        {
            installed = true;
        }
        if let Some((left, right)) = trimmed.split_once(':') {
            let is_state_label = left.contains("STATE")
                || left.contains("状态")
                || left.contains("狀態");
            let mut toks = right.split_whitespace();
            let first_tok = toks.next().unwrap_or("");
            let second_tok = toks.next().unwrap_or("");
            let is_state_token = matches!(
                second_tok,
                "STOPPED" | "START_PENDING" | "STOP_PENDING" | "RUNNING" | "PAUSED"
            );
            if is_state_token && matches!(first_tok, "1" | "2" | "3" | "4" | "5" | "6" | "7") {
                installed = true;
                if first_tok == "4" || second_tok == "RUNNING" {
                    running = true;
                } else if first_tok == "1" || second_tok == "STOPPED" {
                    stopped = true;
                }
            } else if is_state_label {
                installed = true;
                if first_tok == "4" || right.contains("RUNNING") {
                    running = true;
                } else if first_tok == "1" || right.contains("STOPPED") {
                    stopped = true;
                }
            }
        }
    }
    (installed, running, stopped)
}

/// Parse `sc.exe query` output into `(installed, running)` across localized Windows.
pub fn parse_sc_query_state(output: &str) -> (bool, bool) {
    let (installed, running, _) = parse_sc_query_state_full(output);
    (installed, running)
}

fn service_bin_arg_path(path: &Path, label: &str) -> Result<String, String> {
    let s = path
        .to_str()
        .ok_or_else(|| format!("{label} 不是有效 UTF-8 路径"))?;
    if s.is_empty() || s.ends_with('\\') || s.chars().any(|c| c == '"' || c.is_control()) {
        return Err(format!(
            "{label} 包含非法引号、控制字符或尾部反斜杠，已拒绝构造服务 binPath"
        ));
    }
    Ok(s.to_string())
}

/// Build the `sc.exe create` binPath command string for `LanLinkService`.
pub fn format_service_bin_path(
    exe_path: &Path,
    data_dir: &Path,
    easytier_dir: &Path,
    port: u16,
) -> Result<String, String> {
    let exe = service_bin_arg_path(exe_path, "服务可执行文件路径")?;
    let data = service_bin_arg_path(data_dir, "服务数据目录")?;
    let easytier = service_bin_arg_path(easytier_dir, "EasyTier 目录")?;
    if port != 17890 {
        Ok(format!(
            "\"{exe}\" --service --port {port} --data-dir \"{data}\" --easytier-dir \"{easytier}\""
        ))
    } else {
        Ok(format!(
            "\"{exe}\" --service --data-dir \"{data}\" --easytier-dir \"{easytier}\""
        ))
    }
}

/// Return the current OS user SID on Windows (None on Unix), used so non-elevated users can
/// always read their own `headless_token.txt` after ACL hardening.
pub fn current_user_sid() -> Option<String> {
    #[cfg(windows)]
    {
        win_impl::current_user_sid()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Atomically write a secret runtime token file (and lock ACLs on Windows / mode 0600 on Unix).
///
/// When `grant_sid_full` is `false` (SYSTEM/Admin-managed `service_token.txt`), `grant_sid` gets
/// read-only `(R)` access while `SYSTEM` and `Administrators` retain `(F)`.
/// When `grant_sid_full` is `true` (user-owned `headless_token.txt` written by a non-elevated
/// process), `grant_sid` (or `OWNER RIGHTS` fallback `S-1-3-4`) gets `(F)` so the non-elevated
/// process can write, rename, and delete its own token while all other local accounts have zero access.
pub fn write_runtime_token_file(
    path: &Path,
    token: &str,
    grant_sid: Option<&str>,
    grant_sid_full: bool,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&tmp)
        .map_err(|e| format!("创建令牌临时文件失败: {e}"))?;
    // Lock ACLs on the empty temporary file BEFORE writing any secret bytes so the token is
    // never exposed with inherited directory permissions (e.g. Users:RX) even for a single millisecond.
    // Keep the initial write handle open across ACL hardening so we write directly into the exact
    // inode/file without a reopen race or filtered-token reopen denial.
    #[cfg(windows)]
    {
        if let Err(e) = win_impl::restrict_token_file_acl(&tmp, grant_sid, grant_sid_full) {
            drop(f);
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (grant_sid, grant_sid_full);
    }
    if let Err(e) = f.write_all(token.as_bytes()) {
        drop(f);
        let _ = fs::remove_file(&tmp);
        return Err(format!("写入令牌文件失败: {e}"));
    }
    let _ = f.sync_all();
    drop(f);
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("替换令牌文件失败: {e}"));
    }
    Ok(())
}

/// Copy `config.json`, `.secret.key`, and optional `plugins/` JSON files between two data directories
/// transactionally via a staging folder, verifying that the staged `.secret.key` can decrypt all
/// rooms in the staged `config.json` before replacing the destination files.
/// Reject symlinks (cross-platform) and Windows reparse points (junctions, mount points, etc.)
/// using `symlink_metadata` so the link itself is inspected and never followed.
fn reject_reparse_point(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let is_link = meta.file_type().is_symlink();
            #[cfg(windows)]
            let is_reparse = {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
                is_link || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
            };
            #[cfg(not(windows))]
            let is_reparse = is_link;
            if is_reparse {
                Err(format!(
                    "拒绝操作符号链接或目录联接点以防提权劫持: {}",
                    path.display()
                ))
            } else {
                Ok(())
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("检查路径属性失败 ({}): {e}", path.display())),
    }
}

/// Atomically move `from` onto `to` when possible. If `rename` fails, never `fs::copy` directly
/// through `to` (which may have been swapped to a symlink): write a fresh sibling temp file and
/// atomically rename that over `to` after re-checking `to` is not a reparse point.
fn commit_staged_file_no_follow(from: &Path, to: &Path) -> Result<(), String> {
    reject_reparse_point(to)?;
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let parent = to
        .parent()
        .ok_or_else(|| format!("目标路径缺少父目录: {}", to.display()))?;
    let tmp = parent.join(format!(
        ".sync-commit-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let copy_res: std::io::Result<()> = (|| {
        let mut src_f = fs::File::open(from)?;
        let mut dst_f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        std::io::copy(&mut src_f, &mut dst_f)?;
        dst_f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = copy_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("暂存替换文件写入失败 ({}): {e}", to.display()));
    }
    if let Err(e) = reject_reparse_point(to) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, to) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("原子替换目标文件失败 ({}): {e}", to.display()));
    }
    Ok(())
}

pub fn sync_data_dir_files(src: &Path, dst: &Path) -> Result<(), String> {
    reject_reparse_point(src)?;
    reject_reparse_point(dst)?;
    if src == dst {
        return Ok(());
    }
    fs::create_dir_all(dst).map_err(|e| format!("创建数据目录 {} 失败: {e}", dst.display()))?;
    reject_reparse_point(dst)?;

    let stage_dir = dst.join(format!(".sync-stage-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&stage_dir)
        .map_err(|e| format!("创建数据同步暂存目录 {} 失败: {e}", stage_dir.display()))?;
    reject_reparse_point(&stage_dir)?;

    let result = (|| -> Result<(), String> {
        let mut staged_core_files: Vec<&str> = Vec::new();
        for fname in ["config.json", ".secret.key"] {
            let s = src.join(fname);
            let d = dst.join(fname);
            reject_reparse_point(&s)?;
            reject_reparse_point(&d)?;
            if s.is_file() {
                fs::copy(&s, stage_dir.join(fname))
                    .map_err(|e| format!("暂存 {fname} 到 {} 失败: {e}", stage_dir.display()))?;
                staged_core_files.push(fname);
            }
        }

        // Read-only verify staged config.json + .secret.key decrypt cleanly together before touching dst.
        // Never use ConfigStore::load_with_warning() here because it may mutate/rewrite config.json!
        if !staged_core_files.is_empty() {
            crate::config::ConfigStore::verify_dir_readonly(&stage_dir)?;
        }

        // Stage plugins strictly before committing
        let mut staged_plugins: Vec<std::ffi::OsString> = Vec::new();
        let src_plugins = src.join("plugins");
        reject_reparse_point(&src_plugins)?;
        if src_plugins.is_dir() {
            let stage_plugins = stage_dir.join("plugins");
            fs::create_dir_all(&stage_plugins)
                .map_err(|e| format!("创建暂存插件目录失败: {e}"))?;
            reject_reparse_point(&stage_plugins)?;
            let entries = fs::read_dir(&src_plugins)
                .map_err(|e| format!("读取源插件目录 {} 失败: {e}", src_plugins.display()))?;
            for entry in entries {
                let entry = entry.map_err(|e| format!("遍历源插件目录失败: {e}"))?;
                let p = entry.path();
                reject_reparse_point(&p)?;
                if p.is_file() {
                    let name = entry.file_name();
                    fs::copy(&p, stage_plugins.join(&name))
                        .map_err(|e| format!("暂存插件 {} 失败: {e}", name.to_string_lossy()))?;
                    staged_plugins.push(name);
                }
            }
        }

        // Back up previous destination core files into stage_dir (same volume, fresh names),
        // commit staged files, and roll back via atomic no-follow replacement on any failure.
        let mut backups: Vec<(&str, PathBuf)> = Vec::new();
        for &fname in &staged_core_files {
            let dst_file = dst.join(fname);
            reject_reparse_point(&dst_file)?;
            if dst_file.is_file() {
                let bak = stage_dir.join(format!("backup-{fname}"));
                fs::copy(&dst_file, &bak)
                    .map_err(|e| format!("备份旧 {fname} 失败，已中止迁移: {e}"))?;
                backups.push((fname, bak));
            }
        }

        let commit_core = (|| -> Result<(), String> {
            for &fname in &staged_core_files {
                let from = stage_dir.join(fname);
                let to = dst.join(fname);
                commit_staged_file_no_follow(&from, &to)
                    .map_err(|e| format!("提交 {fname} 到 {} 失败: {e}", dst.display()))?;
            }
            Ok(())
        })();

        if let Err(commit_err) = commit_core {
            for (fname, bak) in &backups {
                let to = dst.join(fname);
                if let Err(rb_err) = commit_staged_file_no_follow(bak, &to) {
                    tracing::warn!("数据同步回滚 {fname} 失败 ({}): {rb_err}", to.display());
                }
            }
            return Err(commit_err);
        }

        if !staged_plugins.is_empty() {
            let dst_plugins = dst.join("plugins");
            reject_reparse_point(&dst_plugins)?;
            fs::create_dir_all(&dst_plugins)
                .map_err(|e| format!("创建目标插件目录 {} 失败: {e}", dst_plugins.display()))?;
            reject_reparse_point(&dst_plugins)?;
            let stage_plugins = stage_dir.join("plugins");
            for name in staged_plugins {
                let from = stage_plugins.join(&name);
                let to = dst_plugins.join(&name);
                reject_reparse_point(&to)?;
                commit_staged_file_no_follow(&from, &to).map_err(|e| {
                    format!("提交插件 {} 失败: {e}", name.to_string_lossy())
                })?;
            }
        }

        Ok(())
    })();

    if let Err(e) = fs::remove_dir_all(&stage_dir) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("清理数据同步暂存目录失败 ({}): {e}", stage_dir.display());
        }
    }
    result
}

pub fn read_service_meta() -> Option<ServiceMeta> {
    let raw = fs::read_to_string(service_meta_path()).ok()?;
    serde_json::from_str::<ServiceMeta>(&raw).ok()
}

/// Returns names of required EasyTier runtime files missing from `bin_dir`.
pub fn missing_required_service_files(bin_dir: &Path) -> Vec<String> {
    ["easytier-core.exe", "Packet.dll", "wintun.dll"]
        .into_iter()
        .filter(|name| {
            let p = bin_dir.join(name);
            fs::metadata(&p)
                .map(|m| !m.is_file() || m.len() == 0)
                .unwrap_or(true)
        })
        .map(String::from)
        .collect()
}

fn sha256_file(path: &Path) -> Option<[u8; 32]> {
    let mut f = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize().into())
}

/// Fast-path equality check (length first, then SHA-256) so reinstalling/upgrading the Windows
/// service avoids rewriting unchanged 24MB binaries and triggering redundant Windows Defender scans.
pub fn files_identical_sha256(src: &Path, dst: &Path) -> bool {
    let (Ok(sm), Ok(dm)) = (fs::metadata(src), fs::metadata(dst)) else {
        return false;
    };
    if !sm.is_file() || !dm.is_file() || sm.len() != dm.len() {
        return false;
    }
    match (sha256_file(src), sha256_file(dst)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Query real-time Windows Service installation & running status.
pub fn query_windows_service_status(active_run_mode: &str) -> WindowsServiceStatus {
    let active_in_this_core = active_run_mode == "service";
    #[cfg(windows)]
    {
        let (installed, running) = win_impl::query_sc_status();
        let meta = read_service_meta();
        let installed_version = meta.map(|m| m.version);
        let cur_ver = env!("CARGO_PKG_VERSION");
        let missing_files = if installed {
            missing_required_service_files(&service_bin_dir().join("bin"))
        } else {
            Vec::new()
        };
        let needs_repair = installed && !missing_files.is_empty();
        let version_mismatch = installed
            && installed_version
                .as_deref()
                .is_some_and(|v| !v.is_empty() && v != cur_ver);
        WindowsServiceStatus {
            supported: true,
            installed,
            running: running || active_in_this_core,
            active_in_this_core,
            run_mode: active_run_mode.to_string(),
            installed_version,
            version_mismatch,
            needs_repair,
            missing_files,
        }
    }
    #[cfg(not(windows))]
    {
        WindowsServiceStatus {
            supported: false,
            installed: false,
            running: false,
            active_in_this_core,
            run_mode: active_run_mode.to_string(),
            installed_version: None,
            version_mismatch: false,
            needs_repair: false,
            missing_files: Vec::new(),
        }
    }
}

/// Prepare and register `LanLinkService`, returning `(needs_handoff_shutdown, message)`.
/// Must be called from an elevated Windows process; spawns a detached helper to start the
/// service right after this core releases port 17890.
pub fn install_or_upgrade_windows_service(
    current_data_dir: &Path,
    easytier_dir: Option<&Path>,
    is_elevated_admin: bool,
    active_run_mode: &str,
) -> Result<(bool, String), String> {
    #[cfg(windows)]
    {
        if !is_elevated_admin {
            return Err("NEEDS_ELEVATION:安装或升级 Windows 系统服务需要管理员权限".to_string());
        }
        win_impl::install_service_blocking(current_data_dir, easytier_dir, active_run_mode)
    }
    #[cfg(not(windows))]
    {
        let _ = (current_data_dir, easytier_dir, is_elevated_admin, active_run_mode);
        Err("Windows 系统服务仅支持 Windows 平台（Linux 请使用一键安装脚本的 systemd 服务）".to_string())
    }
}

/// Uninstall `LanLinkService`, syncing room/config data back to the user's portable data directory.
pub fn uninstall_windows_service(
    current_data_dir: &Path,
    is_elevated_admin: bool,
    active_run_mode: &str,
) -> Result<(bool, String), String> {
    #[cfg(windows)]
    {
        if !is_elevated_admin {
            return Err("NEEDS_ELEVATION:卸载 Windows 系统服务需要管理员权限".to_string());
        }
        win_impl::uninstall_service_blocking(current_data_dir, active_run_mode)
    }
    #[cfg(not(windows))]
    {
        let _ = (current_data_dir, is_elevated_admin, active_run_mode);
        Err("Windows 系统服务仅支持 Windows 平台".to_string())
    }
}

/// Entry point for `lanlink-core.exe --service` (must run on the process main thread before Tokio).
pub fn run_windows_service_dispatcher(
    port: u16,
    data_dir: PathBuf,
    easytier_dir: Option<PathBuf>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::run_scm_dispatcher(port, data_dir, easytier_dir)
    }
    #[cfg(not(windows))]
    {
        let _ = (port, data_dir, easytier_dir);
        Err("`--service` 仅支持 Windows 平台".to_string())
    }
}

/// Helper invoked detached during install/upgrade: waits for old core PID to release port 17890,
/// then starts (or restarts) `LanLinkService`.
pub fn run_helper_start_service(wait_pid: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::helper_start_service(wait_pid)
    }
    #[cfg(not(windows))]
    {
        let _ = wait_pid;
        Ok(())
    }
}

/// Helper invoked detached during uninstall: stops & deletes `LanLinkService` cleanly.
pub fn run_helper_uninstall_service(wait_pid: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::helper_uninstall_service(wait_pid)
    }
    #[cfg(not(windows))]
    {
        let _ = wait_pid;
        Ok(())
    }
}

/// Elevated CLI mode (`--upgrade-service`): run directly by the newly bundled `lanlink-core.exe`
/// to stop any older `LanLinkService`, update `C:\ProgramData\LanLink\service\` binaries & DLLs
/// (including `Packet.dll` / `wintun.dll`) while preserving existing room configs & service token,
/// and restart `LanLinkService`.
pub fn run_upgrade_service_cli(
    data_dir: &Path,
    easytier_dir: Option<&Path>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        if !crate::network::is_elevated_admin() {
            return Err("NEEDS_ELEVATION:`--upgrade-service` 需要管理员权限运行".to_string());
        }
        let (_, _) = win_impl::install_service_blocking_inner(
            data_dir,
            easytier_dir,
            "upgrade_cli",
            false,
        )?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (data_dir, easytier_dir);
        Err("`--upgrade-service` 仅支持 Windows 平台".to_string())
    }
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
    use tokio::sync::Notify;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, NO_ERROR};
    use windows_sys::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
        SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING,
        SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };

    use crate::autostart::{apply_autostart_os, is_valid_sid, parse_sid_from_whoami_csv};
    use crate::easytier::discover_easytier_binaries;
    use crate::win_util::{
        decode_windows_output, system32_tool, to_wide_null, CREATE_NO_WINDOW, DETACHED_PROCESS,
    };

    struct ServiceBootConfig {
        port: u16,
        data_dir: PathBuf,
        easytier_dir: Option<PathBuf>,
    }

    static SERVICE_BOOT_CFG: OnceLock<ServiceBootConfig> = OnceLock::new();
    static SERVICE_SHUTDOWN: OnceLock<Arc<Notify>> = OnceLock::new();
    static SERVICE_STATUS_HANDLE_CELL: Mutex<usize> = Mutex::new(0);
    static SERVICE_CHECKPOINT: AtomicU32 = AtomicU32::new(1);

    fn run_hidden(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
        let resolved = system32_tool(program);
        Command::new(&resolved)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("执行 {program} 失败: {e}"))
    }

    pub fn query_sc_status_full() -> (bool, bool, bool) {
        let Ok(out) = run_hidden("sc.exe", &["query", SERVICE_NAME]) else {
            return (false, false, true);
        };
        let combined = format!(
            "{}\n{}",
            decode_windows_output(&out.stdout),
            decode_windows_output(&out.stderr)
        );
        if !out.status.success() && combined.contains("1060") {
            return (false, false, true);
        }
        parse_sc_query_state_full(&combined)
    }

    pub fn query_sc_status() -> (bool, bool) {
        let (installed, running, _) = query_sc_status_full();
        (installed, running)
    }

    /// Query the current Windows user's SID (used to grant read/access permissions on token/data files).
    pub(crate) fn current_user_sid() -> Option<String> {
        let out = run_hidden("whoami.exe", &["/user", "/fo", "csv", "/nh"]).ok()?;
        if !out.status.success() {
            return None;
        }
        let text = decode_windows_output(&out.stdout);
        parse_sid_from_whoami_csv(&text)
    }

    /// Lock `service_token.txt` / `headless_token.txt` so ONLY SYSTEM, Administrators, and the
    /// specific installing/owner user SID can access it (prevents other local accounts from accessing API).
    /// `grant_sid_full = false` gives the user `(R)` (for SYSTEM-owned `service_token.txt`);
    /// `grant_sid_full = true` gives the user `(F)` (for user-owned `headless_token.txt`).
    pub fn restrict_token_file_acl(
        path: &Path,
        grant_sid: Option<&str>,
        grant_sid_full: bool,
    ) -> Result<(), String> {
        let path_str = path.to_string_lossy().into_owned();
        // Reset first to strip any pre-existing explicit ACEs before applying a protected DACL.
        let reset_out = run_hidden("icacls.exe", &[&path_str, "/reset"])
            .map_err(|e| format!("重置令牌文件 ACL 失败 ({}): {e}", path.display()))?;
        if !reset_out.status.success() {
            return Err(format!(
                "重置令牌文件 ACL 失败 (icacls exit {:?}, {}): {}",
                reset_out.status.code(),
                path.display(),
                String::from_utf8_lossy(&reset_out.stderr).trim()
            ));
        }
        let perm = if grant_sid_full { "(F)" } else { "(R)" };
        let mut args: Vec<String> = vec![
            path_str,
            "/inheritance:r".to_string(),
            "/grant:r".to_string(),
            "*S-1-5-18:(F)".to_string(),
            "/grant:r".to_string(),
            "*S-1-5-32-544:(F)".to_string(),
        ];
        if let Some(sid) = grant_sid.filter(|s| is_valid_sid(s)) {
            args.push("/grant:r".to_string());
            args.push(format!("*{sid}:{perm}"));
        } else if grant_sid_full {
            // Fallback to OWNER RIGHTS (S-1-3-4) if `whoami /user` is unavailable so a non-elevated
            // headless process never locks itself out of its own token file while still blocking others.
            args.push("/grant:r".to_string());
            args.push("*S-1-3-4:(F)".to_string());
        }
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        match run_hidden("icacls.exe", &arg_refs) {
            Ok(out) if !out.status.success() => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let out_s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                return Err(format!(
                    "无法锁定令牌文件权限 ({}): {} {}",
                    path.display(),
                    err,
                    out_s
                ));
            }
            Err(e) => {
                return Err(format!(
                    "执行 icacls 锁定令牌文件权限失败 ({}): {e}",
                    path.display()
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// Take Administrators ownership of a file or directory before stripping inherited ACLs so a
    /// standard user who pre-created it under `C:\ProgramData` cannot retain implicit `WRITE_DAC` rights.
    fn set_owner_administrators(path: &Path) -> Result<(), String> {
        reject_reparse_point(path)?;
        let path_str = path.to_string_lossy().into_owned();
        let out = run_hidden("icacls.exe", &[&path_str, "/setowner", "*S-1-5-32-544"])
            .map_err(|e| format!("重置所有者失败 (icacls /setowner, {}): {e}", path.display()))?;
        if !out.status.success() {
            return Err(format!(
                "重置所有者失败 ({} icacls exit {:?}): {}",
                path.display(),
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }

    fn run_icacls_checked(args: &[&str], label: &str) -> Result<(), String> {
        let out = run_hidden("icacls.exe", args)
            .map_err(|e| format!("{label} 执行 icacls 失败: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "{label} 失败 (icacls exit {:?}): {} {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).trim(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }

    /// Reject any pre-existing symlinks / junctions / reparse entries inside a service directory.
    fn reject_existing_service_entries_non_reparse(dir: &Path) -> Result<(), String> {
        reject_reparse_point(dir)?;
        let entries = fs::read_dir(dir)
            .map_err(|e| format!("读取服务目录失败 ({}): {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("遍历服务目录失败: {e}"))?;
            reject_reparse_point(&entry.path())?;
        }
        Ok(())
    }

    /// After installing binaries, clear any pre-planted explicit ACEs and ownership on every `.exe`/`.dll`
    /// in `dir` and restore inheritance from the already-hardened parent directory.
    fn reset_service_binaries_acl(dir: &Path) -> Result<(), String> {
        reject_reparse_point(dir)?;
        let entries = fs::read_dir(dir)
            .map_err(|e| format!("读取服务二进制目录失败 ({}): {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("遍历服务二进制目录失败: {e}"))?;
            let path = entry.path();
            let is_binary = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("dll"));
            if !is_binary {
                continue;
            }
            reject_reparse_point(&path)?;
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                continue;
            }
            set_owner_administrators(&path)?;
            let p_str = path.to_string_lossy().into_owned();
            run_icacls_checked(&[&p_str, "/reset"], "重置二进制文件 ACL")?;
            run_icacls_checked(&[&p_str, "/inheritance:e"], "启用二进制文件权限继承")?;
        }
        Ok(())
    }

    /// Lock service binary directory so non-admins cannot plant/overwrite `lanlink-core.exe` or `easytier-core.exe`.
    fn restrict_service_bin_dir_acl(dir: &Path) -> Result<(), String> {
        reject_reparse_point(dir)?;
        set_owner_administrators(dir)?;
        let dir_str = dir.to_string_lossy().into_owned();
        // `/reset` clears any pre-planted explicit ACEs before `/inheritance:r` + `/grant:r` builds a clean DACL.
        run_icacls_checked(&[&dir_str, "/reset"], "重置服务目录 ACL")?;
        let out = run_hidden(
            "icacls.exe",
            &[
                &dir_str,
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-18:(OI)(CI)(F)",
                "/grant:r",
                "*S-1-5-32-544:(OI)(CI)(F)",
                "/grant:r",
                "*S-1-5-32-545:(OI)(CI)(RX)",
            ],
        )
        .map_err(|e| format!("加固服务程序目录权限失败 (icacls): {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "加固服务程序目录权限失败 (icacls exit {:?}): {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }

    /// Lock service data directory so SYSTEM, Administrators, and installing user can access configs.
    fn restrict_service_data_dir_acl(dir: &Path, installer_sid: Option<&str>) -> Result<(), String> {
        reject_reparse_point(dir)?;
        set_owner_administrators(dir)?;
        let dir_str = dir.to_string_lossy().into_owned();
        run_icacls_checked(&[&dir_str, "/reset"], "重置服务数据目录 ACL")?;
        let mut args: Vec<String> = vec![
            dir_str,
            "/inheritance:r".to_string(),
            "/grant:r".to_string(),
            "*S-1-5-18:(OI)(CI)(F)".to_string(),
            "/grant:r".to_string(),
            "*S-1-5-32-544:(OI)(CI)(F)".to_string(),
        ];
        if let Some(sid) = installer_sid.filter(|s| is_valid_sid(s)) {
            args.push("/grant:r".to_string());
            args.push(format!("*{sid}:(OI)(CI)(F)"));
        }
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = run_hidden("icacls.exe", &arg_refs)
            .map_err(|e| format!("加固服务数据目录权限失败 (icacls): {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "加固服务数据目录权限失败 (icacls exit {:?}): {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }

    fn wait_pid_exit(pid: u32, max_ms: u32) {
        if pid == 0 {
            return;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                let _ = WaitForSingleObject(h, max_ms);
                CloseHandle(h);
            }
        }
    }

    fn copy_file_atomically(src: &Path, dst: &Path) -> std::io::Result<()> {
        reject_reparse_point(dst)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
        let parent = dst.parent().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "目标路径缺少父目录")
        })?;
        let file_name = dst.file_name().and_then(|n| n.to_str()).unwrap_or("deploy");
        let tmp = parent.join(format!(
            ".{file_name}.{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        if let Err(e) = fs::copy(src, &tmp) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if fs::rename(&tmp, dst).is_err() {
            // Pre-existing targets with hostile DACLs can block rename-over; parent directory ACL
            // has already been hardened (granting Administrators FILE_DELETE_CHILD), and `dst` was
            // verified non-reparse above, so unlink once and retry the atomic rename.
            reject_reparse_point(dst)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
            let _ = fs::remove_file(dst);
            if let Err(e) = fs::rename(&tmp, dst) {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
        Ok(())
    }

    fn current_process_port() -> Option<u16> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            if arg == "--port" {
                return args.get(i + 1).and_then(|v| v.parse::<u16>().ok());
            }
            if let Some(v) = arg.strip_prefix("--port=") {
                return v.parse::<u16>().ok();
            }
            i += 1;
        }
        None
    }

    fn spawn_detached_helper(exe: &Path, flag: &str, pid_arg: u32) -> Result<(), String> {
        Command::new(exe)
            .args([flag, &pid_arg.to_string()])
            .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("拉起后台服务切换辅助进程失败: {e}"))?;
        Ok(())
    }

    pub fn install_service_blocking(
        current_data_dir: &Path,
        easytier_dir: Option<&Path>,
        active_run_mode: &str,
    ) -> Result<(bool, String), String> {
        install_service_blocking_inner(current_data_dir, easytier_dir, active_run_mode, true)
    }

    pub fn install_service_blocking_inner(
        current_data_dir: &Path,
        easytier_dir: Option<&Path>,
        active_run_mode: &str,
        sync_user_data: bool,
    ) -> Result<(bool, String), String> {
        let cur_exe = std::env::current_exe()
            .map_err(|e| format!("无法获取当前核心程序路径: {e}"))?;
        let bins = discover_easytier_binaries(easytier_dir);
        let et_core = bins
            .core_path
            .ok_or_else(|| "未找到 easytier-core.exe，无法安装系统服务".to_string())?;
        let et_dir = et_core
            .parent()
            .ok_or_else(|| "无法定位 EasyTier 目录".to_string())?;

        let svc_dir = service_bin_dir();
        let svc_et_dir = svc_dir.join("bin");
        let svc_data = service_data_dir();

        // Pre-flight checks BEFORE stopping any running service so invalid inputs / missing DLLs /
        // mismatched config+key never leave a previously healthy service permanently stopped.
        if active_run_mode != "service" {
            let src_missing = missing_required_service_files(et_dir);
            if !src_missing.is_empty() {
                return Err(format!(
                    "源目录缺少必需组件 {}，已取消服务安装/升级",
                    src_missing.join("、")
                ));
            }
        }
        if (sync_user_data || !svc_data.join("config.json").is_file()) && current_data_dir != svc_data
        {
            crate::config::ConfigStore::verify_dir_readonly(current_data_dir)?;
        }

        // Check SCM registration FIRST: on a fresh install (`!already_installed`), NEVER inherit
        // pre-existing `service_meta.json` or `service_token.txt` that an unprivileged local user
        // could have pre-planted under `C:\ProgramData\LanLink`!
        let (already_installed, already_running, already_stopped) = query_sc_status_full();
        let prev_meta = if already_installed {
            read_service_meta()
        } else {
            None
        };
        // On an existing service upgrade, preserve `prev_meta.installer_sid` first so a standard user
        // who elevates via a separate Administrator UAC account does not lose read access to
        // `C:\ProgramData\LanLink\data` and `service_token.txt`.
        let installer_sid = prev_meta
            .as_ref()
            .and_then(|m| m.installer_sid.clone())
            .filter(|s| s != "S-1-5-18" && is_valid_sid(s))
            .or_else(|| current_user_sid().filter(|s| s != "S-1-5-18" && is_valid_sid(s)));

        // If service is already running or stopping from another instance, wait for true SERVICE_STOPPED.
        // Never overwrite service binaries while the old service process is still running.
        let mut stopped_running_service = false;
        if (already_running || (already_installed && !already_stopped)) && active_run_mode != "service" {
            let _ = run_hidden("sc.exe", &["stop", SERVICE_NAME]);
            let mut reached_stopped = false;
            for _ in 0..120 {
                let (inst, _, stopped) = query_sc_status_full();
                if !inst || stopped {
                    reached_stopped = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            if !reached_stopped {
                return Err(
                    "停止 LanLinkService 超时（18 秒内未进入 STOPPED），已中止安装以防覆盖运行中的二进制"
                        .to_string(),
                );
            }
            if already_running {
                stopped_running_service = true;
            }
        }

        let deploy_res: Result<(bool, String), String> = (|| {

        let svc_root = service_root_dir();
        reject_reparse_point(&svc_root)?;
        reject_reparse_point(&svc_dir)?;
        reject_reparse_point(&svc_et_dir)?;
        reject_reparse_point(&svc_data)?;

        fs::create_dir_all(&svc_et_dir)
            .map_err(|e| format!("创建服务目录 {} 失败: {e}", svc_et_dir.display()))?;
        fs::create_dir_all(&svc_data)
            .map_err(|e| format!("创建服务数据目录 {} 失败: {e}", svc_data.display()))?;

        // Lock root, binary, EasyTier bin AND data directory owners/ACLs BEFORE copying executables or `.secret.key`
        // so secrets/binaries are never exposed under inherited Users permissions or pre-created owner hijacks.
        restrict_service_bin_dir_acl(&svc_root)?;
        restrict_service_bin_dir_acl(&svc_dir)?;
        restrict_service_bin_dir_acl(&svc_et_dir)?;
        restrict_service_data_dir_acl(&svc_data, installer_sid.as_deref())?;

        // Even after directory ACLs are locked, pre-planted target files could still carry their own
        // reparse points or attacker-controlled ACLs. Verify existing entries are never reparse points.
        reject_existing_service_entries_non_reparse(&svc_dir)?;
        reject_existing_service_entries_non_reparse(&svc_et_dir)?;

        // Copy core + EasyTier binaries & ALL runtime DLLs (Packet.dll, wintun.dll, etc.).
        // On first install (`!already_installed`) NEVER trust pre-existing identical files — force
        // overwrite every target so pre-planted content/ACLs cannot survive a fast-path skip.
        let target_core = svc_dir.join("lanlink-core.exe");
        reject_reparse_point(&target_core)?;
        let backup_dir = svc_root.join(format!("upgrade-bak-{}", uuid::Uuid::new_v4()));
        reject_reparse_point(&backup_dir)?;
        let mut replaced_files: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
        let mut copy_with_rollback = |src: &Path, dst: &Path, label: &str| -> Result<(), String> {
            reject_reparse_point(dst)?;
            if already_installed && files_identical_sha256(src, dst) {
                return Ok(());
            }
            let prev_backup = if already_installed && dst.is_file() {
                reject_reparse_point(&backup_dir)?;
                fs::create_dir_all(&backup_dir)
                    .map_err(|e| format!("创建升级回滚备份目录失败: {e}"))?;
                let bak_name = format!(
                    "{}-{}",
                    replaced_files.len(),
                    dst.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                );
                let bak_path = backup_dir.join(bak_name);
                fs::copy(dst, &bak_path)
                    .map_err(|e| format!("备份旧版 {label} 失败，已中止升级: {e}"))?;
                Some(bak_path)
            } else {
                None
            };
            copy_file_atomically(src, dst)
                .map_err(|e| format!("复制 {label} 到服务目录失败: {e}"))?;
            replaced_files.push((dst.to_path_buf(), prev_backup));
            Ok(())
        };

        let copy_res: Result<(), String> = (|| {
            if active_run_mode != "service" {
                // Wait briefly if Windows is still releasing the old service exe image mapping.
                for _ in 0..25 {
                    if !target_core.is_file()
                        || OpenOptions::new().write(true).open(&target_core).is_ok()
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(120));
                }
                copy_with_rollback(&cur_exe, &target_core, "lanlink-core.exe")?;
                let entries = fs::read_dir(et_dir)
                    .map_err(|e| format!("读取 EasyTier 目录 {} 失败: {e}", et_dir.display()))?;
                for entry in entries.flatten() {
                    let src_f = entry.path();
                    if !src_f.is_file() {
                        continue;
                    }
                    let Some(fname) = src_f.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let lower = fname.to_ascii_lowercase();
                    let should_copy = lower == "easytier-core.exe"
                        || lower == "easytier-cli.exe"
                        || lower.ends_with(".dll");
                    if should_copy {
                        let dst_f = svc_et_dir.join(fname);
                        copy_with_rollback(&src_f, &dst_f, fname)?;
                    }
                }
            }
            let missing = missing_required_service_files(&svc_et_dir);
            if !missing.is_empty() {
                return Err(format!(
                    "服务目录缺少必需组件 {}（请使用新版程序点击修复/升级服务）",
                    missing.join("、")
                ));
            }
            // Strip any residual explicit ACEs/foreign ownership on target executables & DLLs
            // (including unchanged files skipped on upgrade) and restore parent inheritance.
            reset_service_binaries_acl(&svc_dir)?;
            reset_service_binaries_acl(&svc_et_dir)?;
            Ok(())
        })();

        if let Err(err) = copy_res {
            for (dst, prev_bak) in replaced_files.into_iter().rev() {
                if reject_reparse_point(&dst).is_err() {
                    tracing::warn!("升级回滚跳过异常目标路径: {}", dst.display());
                    continue;
                }
                match prev_bak {
                    Some(bak) => {
                        if let Err(rb_err) = copy_file_atomically(&bak, &dst) {
                            tracing::warn!("升级回滚恢复 {} 失败: {rb_err}", dst.display());
                        }
                    }
                    None => {
                        if let Err(rb_err) = fs::remove_file(&dst) {
                            if rb_err.kind() != std::io::ErrorKind::NotFound {
                                tracing::warn!("升级回滚删除 {} 失败: {rb_err}", dst.display());
                            }
                        }
                    }
                }
            }
            if let Err(e) = fs::remove_dir_all(&backup_dir) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("清理升级回滚目录失败 ({}): {e}", backup_dir.display());
                }
            }
            return Err(err);
        }
        if let Err(e) = fs::remove_dir_all(&backup_dir) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("清理升级备份目录失败 ({}): {e}", backup_dir.display());
            }
        }

        // Sync user's rooms/config/secret key into C:\ProgramData\LanLink\data
        // (in `--upgrade-service` mode, preserve existing service config.json if already populated)
        if sync_user_data || !svc_data.join("config.json").is_file() {
            sync_data_dir_files(current_data_dir, &svc_data)?;
        }

        // Harden data directory ACL before writing token & registering SYSTEM service (fail closed on error).
        restrict_service_data_dir_acl(&svc_data, installer_sid.as_deref())?;

        // Preserve existing valid token ONLY when upgrading an already-installed SCM service;
        // on fresh install ALWAYS mint a brand-new 256-bit token so pre-planted files are never trusted.
        let token = if already_installed {
            read_trimmed_token(&service_token_path()).unwrap_or_else(generate_runtime_token)
        } else {
            generate_runtime_token()
        };
        write_runtime_token_file(&service_token_path(), &token, installer_sid.as_deref(), false)?;
        cleanup_stale_uninstall_helpers();

        let user_data_dir_str = prev_meta
            .as_ref()
            .map(|m| m.user_data_dir.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| current_data_dir.to_string_lossy().into_owned());
        let service_port = current_process_port()
            .or_else(|| prev_meta.as_ref().and_then(|m| m.port))
            .unwrap_or(17890);
        let meta = ServiceMeta {
            version: env!("CARGO_PKG_VERSION").to_string(),
            user_data_dir: user_data_dir_str,
            installer_sid: installer_sid.clone(),
            port: Some(service_port),
        };
        let meta_bytes =
            serde_json::to_vec_pretty(&meta).map_err(|e| format!("序列化服务元数据失败: {e}"))?;
        let meta_path = service_meta_path();
        reject_reparse_point(&meta_path)?;
        let meta_tmp = svc_root.join(format!("service_meta.{}.tmp", uuid::Uuid::new_v4()));
        {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&meta_tmp)
                .map_err(|e| format!("创建服务元数据临时文件失败: {e}"))?;
            f.write_all(&meta_bytes)
                .and_then(|_| f.sync_all())
                .map_err(|e| format!("写入服务元数据失败: {e}"))?;
        }
        if let Err(e) = fs::rename(&meta_tmp, &meta_path) {
            let _ = fs::remove_file(&meta_tmp);
            return Err(format!("提交服务元数据失败: {e}"));
        }

        let bin_path_arg =
            format_service_bin_path(&target_core, &svc_data, &svc_et_dir, service_port)?;

        let sc_out = if already_installed {
            run_hidden(
                "sc.exe",
                &[
                    "config",
                    SERVICE_NAME,
                    "binPath=",
                    &bin_path_arg,
                    "start=",
                    "auto",
                    "depend=",
                    "Tcpip",
                    "DisplayName=",
                    SERVICE_DISPLAY_NAME,
                ],
            )?
        } else {
            run_hidden(
                "sc.exe",
                &[
                    "create",
                    SERVICE_NAME,
                    "binPath=",
                    &bin_path_arg,
                    "start=",
                    "auto",
                    "depend=",
                    "Tcpip",
                    "DisplayName=",
                    SERVICE_DISPLAY_NAME,
                ],
            )?
        };
        if !sc_out.status.success() {
            let detail = format!(
                "{} {}",
                String::from_utf8_lossy(&sc_out.stdout).trim(),
                String::from_utf8_lossy(&sc_out.stderr).trim()
            );
            return Err(format!("注册 Windows 系统服务失败: {detail}"));
        }

        let _ = run_hidden("sc.exe", &["description", SERVICE_NAME, SERVICE_DESCRIPTION]);
        let _ = run_hidden(
            "sc.exe",
            &[
                "failure",
                SERVICE_NAME,
                "reset=",
                "86400",
                "actions=",
                "restart/5000/restart/10000/restart/30000",
            ],
        );

        // Clean up Registry Run / Task Scheduler logon entries so Windows never launches LanLink twice
        let _ = apply_autostart_os(false, true, false, false, true, None, current_data_dir, false);

        if active_run_mode == "service" {
            return Ok((false, "Windows 系统服务配置已同步更新".to_string()));
        }
        if active_run_mode == "upgrade_cli" {
            let start_out = run_hidden("sc.exe", &["start", SERVICE_NAME])
                .map_err(|e| format!("升级后启动 Windows 服务失败: {e}"))?;
            if !start_out.status.success() {
                let (_, running) = query_sc_status();
                if !running {
                    return Err(format!(
                        "Windows 服务已更新但重启失败 (sc start exit {:?}): {} {}",
                        start_out.status.code(),
                        String::from_utf8_lossy(&start_out.stdout).trim(),
                        String::from_utf8_lossy(&start_out.stderr).trim()
                    ));
                }
            }
            return Ok((false, "Windows 系统服务已原地升级并重启".to_string()));
        }

        // Spawn elevated detached helper to wait for THIS core to release port 17890, then start LanLinkService!
        let my_pid = std::process::id();
        spawn_detached_helper(&target_core, "--helper-start-service", my_pid)?;
        Ok((
            true,
            "Windows 系统服务已安装，正在无缝切换至后台服务运行（开机锁屏前自动连网）".to_string(),
        ))
        })();

        if deploy_res.is_err() && stopped_running_service {
            match run_hidden("sc.exe", &["start", SERVICE_NAME]) {
                Ok(out) if out.status.success() => {}
                Ok(out) => {
                    tracing::warn!(
                        "安装失败后回滚启动 {SERVICE_NAME} 失败 (sc start exit {:?}): {} {}",
                        out.status.code(),
                        String::from_utf8_lossy(&out.stdout).trim(),
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                }
                Err(e) => {
                    tracing::warn!("安装失败后回滚启动 {SERVICE_NAME} 执行失败: {e}");
                }
            }
        }
        deploy_res
    }

    pub fn uninstall_service_blocking(
        current_data_dir: &Path,
        active_run_mode: &str,
    ) -> Result<(bool, String), String> {
        let _ = current_data_dir;
        let meta = read_service_meta();
        let svc_data = service_data_dir();
        if let Some(ref m) = meta {
            if !m.user_data_dir.trim().is_empty() {
                let user_dir = PathBuf::from(&m.user_data_dir);
                if svc_data.is_dir() && user_dir != svc_data {
                    sync_data_dir_files(&svc_data, &user_dir).map_err(|e| {
                        format!("卸载前同步服务配置回本地用户目录失败，已中止卸载以防丢失房间数据: {e}")
                    })?;
                }
            }
        }

        if active_run_mode == "service" {
            cleanup_stale_uninstall_helpers();
            // Stage detached uninstall helper inside a fresh ACL-locked directory under the controlled
            // service_root_dir() (NEVER attacker-influenced %TEMP%), as a sibling of `service\` so
            // `service\` can still be deleted cleanly by the running helper.
            let svc_root = service_root_dir();
            reject_reparse_point(&svc_root)?;
            fs::create_dir_all(&svc_root)
                .map_err(|e| format!("创建服务根目录 {} 失败: {e}", svc_root.display()))?;
            restrict_service_bin_dir_acl(&svc_root)?;

            let cur_exe = std::env::current_exe()
                .map_err(|e| format!("无法获取服务程序路径: {e}"))?;
            let helper_dir = svc_root.join(format!(
                "lanlink-svc-uninstall-{}",
                uuid::Uuid::new_v4().simple()
            ));
            fs::create_dir(&helper_dir)
                .map_err(|e| format!("创建卸载辅助目录失败: {e}"))?;
            let prepare_res: Result<(), String> = (|| {
                restrict_service_bin_dir_acl(&helper_dir)?;
                let helper_exe = helper_dir.join("lanlink-core-uninstall.exe");
                copy_file_atomically(&cur_exe, &helper_exe)
                    .map_err(|e| format!("创建卸载辅助程序失败: {e}"))?;
                if !files_identical_sha256(&cur_exe, &helper_exe) {
                    return Err("卸载辅助程序完整性校验失败".to_string());
                }
                Ok(())
            })();
            if let Err(e) = prepare_res {
                if let Err(rm_err) = fs::remove_dir_all(&helper_dir) {
                    tracing::warn!(
                        "卸载准备失败后清理辅助目录失败 ({}): {rm_err}",
                        helper_dir.display()
                    );
                }
                return Err(e);
            }
            let helper_exe = helper_dir.join("lanlink-core-uninstall.exe");
            let my_pid = std::process::id();
            if let Err(e) = spawn_detached_helper(&helper_exe, "--helper-uninstall-service", my_pid) {
                if let Err(rm_err) = fs::remove_dir_all(&helper_dir) {
                    tracing::warn!(
                        "卸载拉起失败后清理辅助目录失败 ({}): {rm_err}",
                        helper_dir.display()
                    );
                }
                return Err(e);
            }
            return Ok((
                true,
                "正在停止并卸载 LanLink 系统服务（房间配置已同步回本地用户目录）".to_string(),
            ));
        }

        let _ = run_hidden("sc.exe", &["stop", SERVICE_NAME]);
        let mut stopped_cleanly = false;
        for _ in 0..40 {
            let (inst, _, stopped) = query_sc_status_full();
            if !inst || stopped {
                stopped_cleanly = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if !stopped_cleanly {
            return Err("停止 LanLinkService 超时，服务仍在运行中，请稍后重试卸载".to_string());
        }
        let del_out = run_hidden("sc.exe", &["delete", SERVICE_NAME])
            .map_err(|e| format!("执行 sc delete 失败: {e}"))?;
        let (still_installed, _) = query_sc_status();
        if !del_out.status.success() && still_installed {
            return Err(format!(
                "卸载服务失败 (sc delete exit {:?}): {} {}",
                del_out.status.code(),
                String::from_utf8_lossy(&del_out.stdout).trim(),
                String::from_utf8_lossy(&del_out.stderr).trim()
            ));
        }
        let svc_bin = service_bin_dir();
        if reject_reparse_point(&svc_bin).is_ok() {
            if let Err(e) = fs::remove_dir_all(&svc_bin) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("卸载后清理服务程序目录失败 ({}): {e}", svc_bin.display());
                }
            }
        } else {
            tracing::warn!("卸载后跳过清理异常服务程序目录（疑似重解析点）: {}", svc_bin.display());
        }
        cleanup_stale_uninstall_helpers();
        Ok((false, "已卸载 LanLink Windows 系统服务".to_string()))
    }

    /// Best-effort cleanup of stale `lanlink-svc-uninstall-*` staging directories under
    /// `service_root_dir()` (and legacy `%TEMP%` leftovers from older builds), always skipping
    /// the currently executing helper's own directory and any reparse points.
    fn cleanup_stale_uninstall_helpers() {
        let cur_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        for base in [service_root_dir(), std::env::temp_dir()] {
            if reject_reparse_point(&base).is_err() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&base) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !name.starts_with("lanlink-svc-uninstall-") {
                    continue;
                }
                if cur_dir.as_ref().is_some_and(|cur| cur == &path) {
                    continue;
                }
                if reject_reparse_point(&path).is_err()
                    || !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir())
                {
                    continue;
                }
                if let Err(e) = fs::remove_dir_all(&path) {
                    tracing::warn!("清理过期卸载辅助目录失败 ({}): {e}", path.display());
                }
            }
        }
    }

    pub fn helper_start_service(wait_pid: u32) -> Result<(), String> {
        wait_pid_exit(wait_pid, 16_000);
        let listen_port = read_service_meta()
            .and_then(|m| m.port)
            .unwrap_or(17890);
        // Ensure listen port is released before starting LanLinkService so bind() never races.
        for _ in 0..25 {
            if std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], listen_port)),
                Duration::from_millis(80),
            )
            .is_err()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(120));
        }
        std::thread::sleep(Duration::from_millis(100));
        let mut started = false;
        let mut last_err = String::new();
        for attempt in 0..3 {
            match run_hidden("sc.exe", &["start", SERVICE_NAME]) {
                Ok(out) if out.status.success() => {
                    started = true;
                    break;
                }
                Ok(out) => {
                    let (_, running) = query_sc_status();
                    if running {
                        started = true;
                        break;
                    }
                    last_err = format!(
                        "{} {}",
                        String::from_utf8_lossy(&out.stdout).trim(),
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                }
                Err(e) => {
                    last_err = e;
                }
            }
            if attempt < 2 {
                std::thread::sleep(Duration::from_millis(600));
            }
        }
        if !started {
            return Err(format!("启动 {SERVICE_NAME} 服务失败: {last_err}"));
        }
        Ok(())
    }

    pub fn helper_uninstall_service(wait_pid: u32) -> Result<(), String> {
        let _ = run_hidden("sc.exe", &["stop", SERVICE_NAME]);
        wait_pid_exit(wait_pid, 12_000);
        for _ in 0..40 {
            let (inst, _, stopped) = query_sc_status_full();
            if !inst || stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let del_out = run_hidden("sc.exe", &["delete", SERVICE_NAME]);
        let (still_installed, _) = query_sc_status();
        if still_installed {
            if let Ok(out) = del_out {
                tracing::warn!(
                    "helper_uninstall_service sc delete exit {:?}: {} {}",
                    out.status.code(),
                    String::from_utf8_lossy(&out.stdout).trim(),
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
        }
        std::thread::sleep(Duration::from_millis(350));
        let svc_bin = service_bin_dir();
        if reject_reparse_point(&svc_bin).is_ok() {
            if let Err(e) = fs::remove_dir_all(&svc_bin) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        "helper_uninstall_service 删除服务目录失败 ({}): {e}",
                        svc_bin.display()
                    );
                }
            }
        } else {
            tracing::warn!(
                "helper_uninstall_service 跳过删除异常服务目录（疑似重解析点）: {}",
                svc_bin.display()
            );
        }
        cleanup_stale_uninstall_helpers();
        Ok(())
    }

    fn report_status(handle: SERVICE_STATUS_HANDLE, state: u32, wait_hint: u32) {
        if handle.is_null() {
            return;
        }
        let controls = if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        };
        let checkpoint = if state == SERVICE_RUNNING || state == SERVICE_STOPPED {
            0
        } else {
            SERVICE_CHECKPOINT.fetch_add(1, AtomicOrdering::Relaxed)
        };
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: controls,
            dwWin32ExitCode: NO_ERROR,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: checkpoint,
            dwWaitHint: wait_hint,
        };
        unsafe {
            let _ = SetServiceStatus(handle, &status);
        }
    }

    unsafe extern "system" fn service_control_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut c_void,
        _context: *mut c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                let raw = *SERVICE_STATUS_HANDLE_CELL
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let handle = raw as SERVICE_STATUS_HANDLE;
                report_status(handle, SERVICE_STOP_PENDING, 20_000);
                if let Some(notify) = SERVICE_SHUTDOWN.get() {
                    notify.notify_one();
                }
                ERROR_SUCCESS
            }
            SERVICE_CONTROL_INTERROGATE => ERROR_SUCCESS,
            _ => ERROR_SUCCESS,
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
        let shutdown = Arc::new(Notify::new());
        let _ = SERVICE_SHUTDOWN.set(shutdown.clone());

        let wide_name = to_wide_null(SERVICE_NAME);
        let handle = RegisterServiceCtrlHandlerExW(
            wide_name.as_ptr(),
            Some(service_control_handler),
            std::ptr::null(),
        );
        if handle.is_null() {
            return;
        }
        *SERVICE_STATUS_HANDLE_CELL
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = handle as usize;
        report_status(handle, SERVICE_START_PENDING, 30_000);

        let Some(cfg) = SERVICE_BOOT_CFG.get() else {
            report_status(handle, SERVICE_STOPPED, 0);
            return;
        };

        let meta = read_service_meta();
        let token_path = service_token_path();
        let mut maybe_token = read_trimmed_token(&token_path);
        if maybe_token.is_none() && token_path.exists() {
            // Retry briefly if an AV scanner transiently holds a lock on `service_token.txt`
            // so we never rotate the token out from under an already-authenticated GUI.
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(80));
                maybe_token = read_trimmed_token(&token_path);
                if maybe_token.is_some() {
                    break;
                }
            }
        }
        let token = match maybe_token {
            Some(existing) => existing,
            None => {
                let fresh = generate_runtime_token();
                if let Err(e) = write_runtime_token_file(
                    &token_path,
                    &fresh,
                    meta.as_ref().and_then(|m| m.installer_sid.as_deref()),
                    false,
                ) {
                    tracing::error!("LanLinkService failed to write runtime token: {e}");
                    report_status(handle, SERVICE_STOPPED, 0);
                    return;
                }
                fresh
            }
        };

        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(_) => {
                report_status(handle, SERVICE_STOPPED, 0);
                return;
            }
        };

        let (ready_tx, ready_rx) =
            std::sync::mpsc::channel::<Result<Arc<crate::state::AppState>, String>>();
        let port = cfg.port;
        let data_dir = cfg.data_dir.clone();
        let easytier_dir = cfg.easytier_dir.clone();
        let handle_raw = handle as usize;

        let shutdown_for_ready = shutdown.clone();
        rt.block_on(async move {
            tokio::spawn(async move {
                let wait_res = tokio::task::spawn_blocking(move || {
                    for _ in 0..10 {
                        match ready_rx.recv_timeout(Duration::from_secs(3)) {
                            Ok(res) => return Some(res),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                // Keep bumping SCM START_PENDING checkpoint during slow boot / AV scan.
                                report_status(
                                    handle_raw as SERVICE_STATUS_HANDLE,
                                    SERVICE_START_PENDING,
                                    15_000,
                                );
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                        }
                    }
                    None
                })
                .await;
                match wait_res {
                    Ok(Some(Ok(state))) => {
                        // Only report SERVICE_RUNNING once HTTP listener & AppState actually bound cleanly.
                        report_status(handle_raw as SERVICE_STATUS_HANDLE, SERVICE_RUNNING, 0);
                        // Brief pre-logon NIC settle before connecting auto-start rooms
                        tokio::time::sleep(Duration::from_millis(2500)).await;
                        let _ = state.run_autostart_rooms().await;
                    }
                    _ => {
                        // Startup failed or timed out: signal shutdown so the server future exits
                        // cleanly instead of running forever while SCM stays stuck in START_PENDING.
                        tracing::error!("LanLinkService failed to reach ready state before reporting RUNNING");
                        shutdown_for_ready.notify_one();
                    }
                }
            });

            let _ = crate::run_core_server_with_mode(
                port,
                data_dir,
                easytier_dir,
                None,
                Some(token),
                None,
                "service".to_string(),
                shutdown,
                Some(ready_tx),
                false,
            )
            .await;
        });

        report_status(handle, SERVICE_STOPPED, 0);
    }

    pub fn run_scm_dispatcher(
        port: u16,
        data_dir: PathBuf,
        easytier_dir: Option<PathBuf>,
    ) -> Result<(), String> {
        let _ = SERVICE_BOOT_CFG.set(ServiceBootConfig {
            port,
            data_dir,
            easytier_dir,
        });
        let mut wide_name = to_wide_null(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: wide_name.as_mut_ptr(),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: std::ptr::null_mut(),
                lpServiceProc: None,
            },
        ];
        let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        if ok == 0 {
            Err("StartServiceCtrlDispatcherW 失败（--service 仅可由 Windows 服务管理器启动）".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_sc_query_state_multilingual() {
        let en_running = r#"
SERVICE_NAME: LanLinkService
        TYPE               : 10  WIN32_OWN_PROCESS
        STATE              : 4  RUNNING
                                (STOPPABLE, NOT_PAUSABLE, ACCEPTS_SHUTDOWN)
"#;
        assert_eq!(parse_sc_query_state(en_running), (true, true));

        let zh_stopped = r#"
SERVICE_NAME: LanLinkService
        TYPE               : 10  WIN32_OWN_PROCESS
        STATE              : 1  STOPPED
"#;
        assert_eq!(parse_sc_query_state(zh_stopped), (true, false));

        let not_found = "[SC] EnumQueryServicesStatus:OpenService 失败 1060:\n指定的服务未安装。";
        assert_eq!(parse_sc_query_state(not_found), (false, false));
    }

    #[test]
    fn test_format_service_bin_path() {
        let s = format_service_bin_path(
            Path::new(r"C:\ProgramData\LanLink\service\lanlink-core.exe"),
            Path::new(r"C:\ProgramData\LanLink\data"),
            Path::new(r"C:\ProgramData\LanLink\service\bin"),
            17890,
        )
        .unwrap();
        assert_eq!(
            s,
            r#""C:\ProgramData\LanLink\service\lanlink-core.exe" --service --data-dir "C:\ProgramData\LanLink\data" --easytier-dir "C:\ProgramData\LanLink\service\bin""#
        );
        let custom = format_service_bin_path(
            Path::new(r"C:\ProgramData\LanLink\service\lanlink-core.exe"),
            Path::new(r"C:\ProgramData\LanLink\data"),
            Path::new(r"C:\ProgramData\LanLink\service\bin"),
            17990,
        )
        .unwrap();
        assert_eq!(
            custom,
            r#""C:\ProgramData\LanLink\service\lanlink-core.exe" --service --port 17990 --data-dir "C:\ProgramData\LanLink\data" --easytier-dir "C:\ProgramData\LanLink\service\bin""#
        );
        assert!(format_service_bin_path(
            Path::new(r#"C:\bad"path\core.exe"#),
            Path::new(r"C:\data"),
            Path::new(r"C:\bin"),
            17890,
        )
        .is_err());
        assert!(format_service_bin_path(
            Path::new("C:\\bad\npath\\core.exe"),
            Path::new(r"C:\data"),
            Path::new(r"C:\bin"),
            17890,
        )
        .is_err());
        assert!(format_service_bin_path(
            Path::new(r"C:\bin\core.exe"),
            Path::new(r"C:\data\"),
            Path::new(r"C:\bin"),
            17890,
        )
        .is_err());
    }

    #[test]
    fn test_sync_data_dir_files_and_runtime_token() {
        let root = std::env::temp_dir().join(format!("lanlink_svc_test_{}", uuid::Uuid::new_v4()));
        let src = root.join("src");
        let dst = root.join("dst");
        fs::create_dir_all(src.join("plugins")).unwrap();
        let src_store = crate::config::ConfigStore::new(src.clone()).unwrap();
        let (cfg, warn) = src_store.load_with_warning().unwrap();
        assert!(warn.is_none());
        src_store.save(&cfg).unwrap();
        let src_cfg_raw = fs::read_to_string(src.join("config.json")).unwrap();
        let src_key_raw = fs::read(src.join(".secret.key")).unwrap();
        fs::write(src.join("plugins").join("custom.json"), r#"[]"#).unwrap();

        sync_data_dir_files(&src, &dst).unwrap();
        assert_eq!(fs::read_to_string(dst.join("config.json")).unwrap(), src_cfg_raw);
        assert_eq!(fs::read(dst.join(".secret.key")).unwrap(), src_key_raw);
        assert!(dst.join("plugins").join("custom.json").is_file());

        // Corrupt source key -> sync must reject mismatched config+key and keep dst intact
        fs::write(src.join(".secret.key"), [7u8; 32]).unwrap();
        assert!(sync_data_dir_files(&src, &dst).is_err());
        assert_eq!(fs::read(dst.join(".secret.key")).unwrap(), src_key_raw);

        let tok_path = root.join("token.txt");
        let tok = generate_runtime_token();
        assert_eq!(tok.len(), 64);
        write_runtime_token_file(&tok_path, &tok, None, true).unwrap();
        assert_eq!(read_trimmed_token(&tok_path).as_deref(), Some(tok.as_str()));

        let bin_dir = root.join("svc_bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join("easytier-core.exe"), b"core").unwrap();
        fs::write(bin_dir.join("wintun.dll"), b"wintun").unwrap();
        assert_eq!(
            missing_required_service_files(&bin_dir),
            vec!["Packet.dll".to_string()]
        );
        fs::write(bin_dir.join("Packet.dll"), b"packet").unwrap();
        assert!(missing_required_service_files(&bin_dir).is_empty());

        let dup = root.join("Packet_copy.dll");
        fs::write(&dup, b"packet").unwrap();
        assert!(files_identical_sha256(&bin_dir.join("Packet.dll"), &dup));
        fs::write(&dup, b"packet2").unwrap();
        assert!(!files_identical_sha256(&bin_dir.join("Packet.dll"), &dup));

        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn test_sync_data_dir_files_rejects_symlinks() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("lanlink_svc_sym_{}", uuid::Uuid::new_v4()));
        let src = root.join("src");
        let outside = root.join("outside");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("key"), b"outside-secret").unwrap();

        symlink(outside.join("key"), src.join(".secret.key")).unwrap();
        assert!(sync_data_dir_files(&src, &root.join("dst1")).is_err());
        fs::remove_file(src.join(".secret.key")).unwrap();

        symlink(&outside, src.join("plugins")).unwrap();
        assert!(sync_data_dir_files(&src, &root.join("dst2")).is_err());
        fs::remove_file(src.join("plugins")).unwrap();

        let dst_link = root.join("dst_link");
        symlink(&outside, &dst_link).unwrap();
        assert!(sync_data_dir_files(&src, &dst_link).is_err());

        let _ = fs::remove_dir_all(root);
    }
}
