#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

const PAYLOAD_ZIP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));
const PAYLOAD_HASH: &str = env!("LANLINK_PAYLOAD_HASH");
include!(concat!(env!("OUT_DIR"), "/manifest.rs"));

/// On Windows, check if an existing LanLink window is currently present.
#[cfg(windows)]
fn has_existing_window() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class_name: Vec<u16> = "FLUTTER_RUNNER_WIN32_WINDOW\0".encode_utf16().collect();
    let title: Vec<u16> = "LanLink\0".encode_utf16().collect();
    unsafe { !FindWindowW(class_name.as_ptr(), title.as_ptr()).is_null() }
}

#[cfg(not(windows))]
fn has_existing_window() -> bool {
    false
}

/// On Windows, check if an existing LanLink window is already running (even if hidden in the tray).
/// If found, show, restore & focus it instead of spawning a competing second window.
#[cfg(windows)]
fn focus_existing_window_if_running() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, FindWindowW, IsIconic, SetForegroundWindow, ShowWindow,
        ASFW_ANY, SW_RESTORE, SW_SHOW,
    };
    let class_name: Vec<u16> = "FLUTTER_RUNNER_WIN32_WINDOW\0".encode_utf16().collect();
    let title: Vec<u16> = "LanLink\0".encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(class_name.as_ptr(), title.as_ptr());
        if !hwnd.is_null() {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            ShowWindow(hwnd, SW_SHOW);
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
            return true;
        }
    }
    false
}

#[cfg(not(windows))]
fn focus_existing_window_if_running() -> bool {
    false
}

/// Windows Named Mutex guard preventing concurrent double-click extraction/launch races.
#[cfg(windows)]
struct NamedMutexGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
    already_existed: bool,
}

#[cfg(windows)]
enum MutexAcquireResult {
    Acquired(NamedMutexGuard),
    TimedOut,
    Failed,
}

#[cfg(windows)]
impl NamedMutexGuard {
    fn acquire(name: &str, timeout_ms: u32) -> MutexAcquireResult {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        const WAIT_OBJECT_0: u32 = 0x0000_0000;
        const WAIT_ABANDONED: u32 = 0x0000_0080;
        const WAIT_TIMEOUT: u32 = 0x0000_0102;

        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
            if handle.is_null() {
                return MutexAcquireResult::Failed;
            }
            let already_existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let wait_res = WaitForSingleObject(handle, timeout_ms);
            if wait_res != WAIT_OBJECT_0 && wait_res != WAIT_ABANDONED {
                CloseHandle(handle);
                return if wait_res == WAIT_TIMEOUT {
                    MutexAcquireResult::TimedOut
                } else {
                    MutexAcquireResult::Failed
                };
            }
            MutexAcquireResult::Acquired(Self {
                handle,
                already_existed,
            })
        }
    }
}

#[cfg(windows)]
impl Drop for NamedMutexGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::ReleaseMutex;
        unsafe {
            let _ = ReleaseMutex(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
fn is_elevated_admin() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token.is_null() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elev as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        let _ = CloseHandle(token);
        ok != 0 && elev.TokenIsElevated != 0
    }
}

fn reject_reparse_point(path: &Path) -> io::Result<()> {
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
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("refusing to use symlink/reparse path: {}", path.display()),
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Query the OS Windows directory via `GetSystemWindowsDirectoryW` (never environment variables).
/// Declared directly so the launcher does not require the `Win32_System_SystemInformation` feature.
#[cfg(windows)]
fn system_windows_dir() -> Option<PathBuf> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemWindowsDirectoryW(lp_buffer: *mut u16, u_size: u32) -> u32;
    }
    let mut size: u32 = 260;
    for _ in 0..4 {
        let mut buf = vec![0u16; size as usize];
        let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), size) } as usize;
        if len == 0 {
            return None;
        }
        if len < buf.len() {
            let s = String::from_utf16(&buf[..len]).ok()?;
            let bytes = s.as_bytes();
            if bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && (bytes[2] == b'\\' || bytes[2] == b'/')
                && !s.chars().any(char::is_control)
            {
                return Some(PathBuf::from(s));
            }
            return None;
        }
        if len >= 32_768 {
            return None;
        }
        size = (len as u32).saturating_add(1).max(size.saturating_add(1));
    }
    None
}

#[cfg(windows)]
fn system_windows_dir_or_fallback() -> PathBuf {
    system_windows_dir().unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

#[cfg(windows)]
fn lock_elevated_dir_owner_and_acl(icacls: &Path, dir: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let run = |args: &[&str], label: &str| -> io::Result<()> {
        let out = Command::new(icacls)
            .arg(dir)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("failed to invoke icacls ({label}) for {}: {e}", dir.display()),
                )
            })?;
        if !out.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "failed to {label} for {} (icacls exit {:?})",
                    dir.display(),
                    out.status.code()
                ),
            ));
        }
        Ok(())
    };

    // Take ownership BEFORE stripping/resetting DACLs so a pre-created standard-user directory
    // under `C:\ProgramData` cannot retain implicit `WRITE_DAC` / `FILE_DELETE_CHILD` rights.
    run(&["/setowner", "*S-1-5-32-544"], "set owner to Administrators")?;
    run(&["/reset"], "reset inherited DACL")?;
    run(
        &[
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)F",
            "*S-1-5-32-544:(OI)(CI)F",
            "*S-1-5-32-545:(OI)(CI)RX",
        ],
        "lock elevated dir ACL",
    )
}

#[cfg(windows)]
fn harden_elevated_runtime_root(root: &Path) -> io::Result<()> {
    let icacls = system_windows_dir_or_fallback()
        .join("System32")
        .join("icacls.exe");
    let icacls_bin = if icacls.is_file() {
        icacls
    } else {
        PathBuf::from(r"C:\Windows\System32\icacls.exe")
    };

    if let Some(parent) = root.parent() {
        reject_reparse_point(parent)?;
    }
    reject_reparse_point(root)?;
    fs::create_dir_all(root)?;
    if let Some(parent) = root.parent() {
        reject_reparse_point(parent)?;
        lock_elevated_dir_owner_and_acl(&icacls_bin, parent)?;
    }
    reject_reparse_point(root)?;
    lock_elevated_dir_owner_and_acl(&icacls_bin, root)?;
    Ok(())
}

fn runtime_root() -> PathBuf {
    #[cfg(windows)]
    {
        // Security: when running elevated, NEVER execute extracted binaries/DLLs from the
        // standard-user-writable `%LOCALAPPDATA%` directory (blocks TOCTOU privilege escalation),
        // and derive ProgramData from `GetSystemWindowsDirectoryW` (never `SystemDrive`/`SystemRoot`).
        if is_elevated_admin() {
            let win_dir = system_windows_dir_or_fallback();
            let letter = win_dir
                .to_string_lossy()
                .chars()
                .next()
                .filter(|c| c.is_ascii_alphabetic())
                .unwrap_or('C');
            return PathBuf::from(format!("{letter}:\\"))
                .join("ProgramData")
                .join("LanLink")
                .join("runtime-admin");
        }
        if let Ok(appdata) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(appdata).join("LanLink").join("runtime");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".lanlink").join("runtime");
    }
    std::env::temp_dir().join("LanLink").join("runtime")
}

const MAX_ZIP_ENTRIES: usize = 256;
const MAX_EXTRACT_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const ZIP_MODE_SYMLINK: u32 = 0o120000;
const ZIP_MODE_TYPE_MASK: u32 = 0o170000;

fn extract_zip_to(bytes: &[u8], dest: &Path) -> io::Result<()> {
    extract_zip_to_with_limits(
        bytes,
        dest,
        MAX_ZIP_ENTRIES,
        MAX_EXTRACT_TOTAL_BYTES,
    )
}

fn extract_zip_to_with_limits(
    bytes: &[u8],
    dest: &Path,
    max_entries: usize,
    max_total_bytes: u64,
) -> io::Result<()> {
    reject_reparse_point(dest)?;
    fs::create_dir_all(dest)?;
    reject_reparse_point(dest)?;
    let reader = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;

    if archive.len() > max_entries {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("zip entry count {} exceeds limit {max_entries}", archive.len()),
        ));
    }

    let mut total_written: u64 = 0;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & ZIP_MODE_TYPE_MASK) == ZIP_MODE_SYMLINK)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("refusing symlink entry in zip: {}", entry.name()),
            ));
        }
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsafe zip entry path: {}", entry.name()),
            ));
        };
        let out_path = dest.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
            reject_reparse_point(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            reject_reparse_point(&out_path)?;
            if entry.size() > max_total_bytes.saturating_sub(total_written) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "zip uncompressed size exceeds safety limit",
                ));
            }
            let mut out_file = fs::File::create(&out_path)?;
            let remaining = max_total_bytes - total_written;
            let copied = {
                let mut limited = (&mut entry).take(remaining.saturating_add(1));
                io::copy(&mut limited, &mut out_file)?
            };
            if copied > remaining {
                drop(out_file);
                let _ = fs::remove_file(&out_path);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "zip stream exceeded total uncompressed byte limit",
                ));
            }
            total_written += copied;
        }
    }
    Ok(())
}

fn is_stale_staging_dir(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return false;
    }
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age > Duration::from_secs(300))
}

fn is_payload_hash_dir(name: &str) -> bool {
    name.len() == 12 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Show a native Windows error dialog so silent GUI-subsystem failures never appear as "no response".
#[cfg(windows)]
fn show_error_dialog(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let title: Vec<u16> = "LanLink 启动失败\0".encode_utf16().collect();
    let body: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(windows))]
fn show_error_dialog(message: &str) {
    eprintln!("LanLink launcher error: {message}");
}

/// On Windows, check whether an older extracted runtime directory still has a running
/// `lanlink_app.exe` or `lanlink-core.exe` by attempting to open it for write access.
/// Windows denies write-open on active mapped executables, preventing us from deleting
/// non-mapped assets (`icudtl.dat`, `data/`) out from under a tray-hidden older version.
fn is_version_dir_in_use(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        for exe_name in ["lanlink_app.exe", "lanlink-core.exe"] {
            let p = dir.join(exe_name);
            if p.is_file() && fs::OpenOptions::new().write(true).open(&p).is_err() {
                return true;
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        false
    }
}

fn cleanup_old_versions(root: &Path, keep_dir_name: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // Inspect links themselves (`symlink_metadata`) and never traverse/delete into a link target.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() || reject_reparse_point(&path).is_err() {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name == keep_dir_name {
                continue;
            }
            if name.starts_with(".staging-") {
                // Clean up orphaned staging folders left behind by crashed prior launches (>5 min old)
                if is_stale_staging_dir(&path) {
                    let _ = fs::remove_dir_all(&path);
                }
            } else if is_payload_hash_dir(name) {
                // Skip any older version folder that still has a running executable!
                if !is_version_dir_in_use(&path) {
                    let _ = fs::remove_dir_all(&path);
                }
            }
        }
    }
}

fn verify_file_sha256(path: &Path, expected_hex: &str) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    hex::encode(hasher.finalize()) == expected_hex
}

fn is_bundle_intact(target_dir: &Path) -> bool {
    let marker = target_dir.join(".ready");
    let Ok(marker_content) = fs::read_to_string(&marker) else {
        return false;
    };
    if marker_content.trim() != PAYLOAD_HASH {
        return false;
    }
    for &(rel_path, expected_sha) in BUNDLE_FILE_HASHES {
        let mut full = target_dir.to_path_buf();
        for comp in rel_path.split('/') {
            full.push(comp);
        }
        if !verify_file_sha256(&full, expected_sha) {
            return false;
        }
    }
    #[cfg(windows)]
    {
        target_dir.join("lanlink_app.exe").is_file()
            && target_dir.join("lanlink-core.exe").is_file()
            && target_dir.join("flutter_windows.dll").is_file()
            && target_dir.join("data").join("icudtl.dat").is_file()
            && target_dir.join("bin").join("easytier-core.exe").is_file()
            && target_dir.join("bin").join("Packet.dll").is_file()
            && target_dir.join("bin").join("wintun.dll").is_file()
    }
    #[cfg(not(windows))]
    {
        target_dir.join("lanlink_app").is_file()
    }
}

fn ensure_extracted(root: &Path) -> io::Result<PathBuf> {
    // Global runtime mutex serializes extraction & version cleanup across different versions.
    #[cfg(windows)]
    let _extract_lock = {
        let mutex_name = if is_elevated_admin() {
            "Global\\LanLink_AdminRuntime_Lock_v1"
        } else {
            "Local\\LanLink_Runtime_Lock_v1"
        };
        let res = match NamedMutexGuard::acquire(mutex_name, 30_000) {
            MutexAcquireResult::Failed if is_elevated_admin() => {
                NamedMutexGuard::acquire("Local\\LanLink_AdminRuntime_Lock_v1", 30_000)
            }
            other => other,
        };
        match res {
            MutexAcquireResult::Acquired(g) => g,
            MutexAcquireResult::TimedOut => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for another LanLink instance to finish extracting runtime",
                ));
            }
            MutexAcquireResult::Failed => {
                return Err(io::Error::other(
                    "failed to create runtime synchronization mutex",
                ));
            }
        }
    };

    #[cfg(windows)]
    if is_elevated_admin() {
        harden_elevated_runtime_root(root)?;
    }

    let target_dir = root.join(PAYLOAD_HASH);
    let app_exe = target_dir.join(if cfg!(windows) {
        "lanlink_app.exe"
    } else {
        "lanlink_app"
    });

    reject_reparse_point(root)?;
    fs::create_dir_all(root)?;
    reject_reparse_point(root)?;
    reject_reparse_point(&target_dir)?;
    if is_bundle_intact(&target_dir) {
        cleanup_old_versions(root, PAYLOAD_HASH);
        return Ok(app_exe);
    }
    if fs::symlink_metadata(&target_dir).is_ok() && is_version_dir_in_use(&target_dir) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "active runtime directory failed integrity verification while in use",
        ));
    }

    let staging = root.join(format!(".staging-{}-{}", PAYLOAD_HASH, std::process::id()));
    reject_reparse_point(&staging)?;
    if let Err(e) = fs::remove_dir_all(&staging) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    reject_reparse_point(&staging)?;

    let stage_res = (|| -> io::Result<()> {
        extract_zip_to(PAYLOAD_ZIP, &staging)?;
        reject_reparse_point(&staging)?;
        fs::write(staging.join(".ready"), PAYLOAD_HASH)?;
        if !is_bundle_intact(&staging) {
            return Err(io::Error::other(
                "freshly extracted runtime failed SHA-256 integrity verification",
            ));
        }
        Ok(())
    })();
    if let Err(e) = stage_res {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }

    reject_reparse_point(&target_dir)?;
    if fs::symlink_metadata(&target_dir).is_ok() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    if fs::rename(&staging, &target_dir).is_err() {
        let _ = fs::remove_dir_all(&staging);
        if !is_bundle_intact(&target_dir) {
            return Err(io::Error::other(
                "concurrent extraction failed to produce intact lanlink_app bundle",
            ));
        }
    }

    cleanup_old_versions(root, PAYLOAD_HASH);
    Ok(app_exe)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn skip_json_ws(bytes: &[u8], pos: &mut usize) {
    while let Some(b) = bytes.get(*pos) {
        if matches!(*b, b' ' | b'\t' | b'\r' | b'\n') {
            *pos += 1;
        } else {
            break;
        }
    }
}

fn eat_json_byte(bytes: &[u8], pos: &mut usize, expected: u8) -> bool {
    if bytes.get(*pos) == Some(&expected) {
        *pos += 1;
        true
    } else {
        false
    }
}

fn parse_json_hex4(bytes: &[u8], pos: &mut usize) -> Option<u16> {
    let end = pos.checked_add(4)?;
    let slice = bytes.get(*pos..end)?;
    let text = std::str::from_utf8(slice).ok()?;
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u16::from_str_radix(text, 16).ok()?;
    *pos = end;
    Some(value)
}

fn parse_json_string(bytes: &[u8], pos: &mut usize) -> Option<String> {
    if !eat_json_byte(bytes, pos, b'"') {
        return None;
    }
    let mut out = String::new();
    while let Some(&b) = bytes.get(*pos) {
        *pos += 1;
        match b {
            b'"' => return Some(out),
            b'\\' => {
                let esc = *bytes.get(*pos)?;
                *pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = parse_json_hex4(bytes, pos)?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if !eat_json_byte(bytes, pos, b'\\')
                                || !eat_json_byte(bytes, pos, b'u')
                            {
                                return None;
                            }
                            let low = parse_json_hex4(bytes, pos)?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return None;
                            }
                            let combined = 0x10000
                                + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            out.push(char::from_u32(combined)?);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return None;
                        } else {
                            out.push(char::from_u32(code as u32)?);
                        }
                    }
                    _ => return None,
                }
            }
            0x00..=0x1F => return None,
            0x20..=0x7F => out.push(b as char),
            _ => {
                let start = *pos - 1;
                let rest = std::str::from_utf8(bytes.get(start..)?).ok()?;
                let ch = rest.chars().next()?;
                *pos = start + ch.len_utf8();
                out.push(ch);
            }
        }
    }
    None
}

fn skip_json_number(bytes: &[u8], pos: &mut usize) -> Option<()> {
    eat_json_byte(bytes, pos, b'-');
    match bytes.get(*pos) {
        Some(b'0') => *pos += 1,
        Some(b'1'..=b'9') => {
            *pos += 1;
            while bytes.get(*pos).is_some_and(|b| b.is_ascii_digit()) {
                *pos += 1;
            }
        }
        _ => return None,
    }
    if eat_json_byte(bytes, pos, b'.') {
        let mut frac_digits = 0usize;
        while bytes.get(*pos).is_some_and(|b| b.is_ascii_digit()) {
            *pos += 1;
            frac_digits += 1;
        }
        if frac_digits == 0 {
            return None;
        }
    }
    if bytes
        .get(*pos)
        .is_some_and(|b| matches!(*b, b'e' | b'E'))
    {
        *pos += 1;
        if bytes.get(*pos).is_some_and(|b| matches!(*b, b'+' | b'-')) {
            *pos += 1;
        }
        let mut exp_digits = 0usize;
        while bytes.get(*pos).is_some_and(|b| b.is_ascii_digit()) {
            *pos += 1;
            exp_digits += 1;
        }
        if exp_digits == 0 {
            return None;
        }
    }
    Some(())
}

fn skip_json_value(bytes: &[u8], pos: &mut usize, depth: u32) -> Option<()> {
    if depth > 32 {
        return None;
    }
    skip_json_ws(bytes, pos);
    match bytes.get(*pos) {
        Some(b'"') => {
            let _ = parse_json_string(bytes, pos)?;
            Some(())
        }
        Some(b'{') => {
            *pos += 1;
            skip_json_ws(bytes, pos);
            if eat_json_byte(bytes, pos, b'}') {
                return Some(());
            }
            loop {
                skip_json_ws(bytes, pos);
                let _ = parse_json_string(bytes, pos)?;
                skip_json_ws(bytes, pos);
                if !eat_json_byte(bytes, pos, b':') {
                    return None;
                }
                skip_json_value(bytes, pos, depth + 1)?;
                skip_json_ws(bytes, pos);
                if eat_json_byte(bytes, pos, b'}') {
                    break;
                }
                if !eat_json_byte(bytes, pos, b',') {
                    return None;
                }
            }
            Some(())
        }
        Some(b'[') => {
            *pos += 1;
            skip_json_ws(bytes, pos);
            if eat_json_byte(bytes, pos, b']') {
                return Some(());
            }
            loop {
                skip_json_value(bytes, pos, depth + 1)?;
                skip_json_ws(bytes, pos);
                if eat_json_byte(bytes, pos, b']') {
                    break;
                }
                if !eat_json_byte(bytes, pos, b',') {
                    return None;
                }
            }
            Some(())
        }
        Some(b't') if bytes.get(*pos..*pos + 4) == Some(b"true") => {
            *pos += 4;
            Some(())
        }
        Some(b'f') if bytes.get(*pos..*pos + 5) == Some(b"false") => {
            *pos += 5;
            Some(())
        }
        Some(b'n') if bytes.get(*pos..*pos + 4) == Some(b"null") => {
            *pos += 4;
            Some(())
        }
        Some(b'-' | b'0'..=b'9') => skip_json_number(bytes, pos),
        _ => None,
    }
}

/// Strictly verify a top-level JSON object whose `"service"` string field equals `"lanlink-core"`
/// (not a substring inside another string value or nested object). Uses zero external deps.
fn body_is_lanlink_service(body: &[u8]) -> bool {
    let mut pos = 0usize;
    skip_json_ws(body, &mut pos);
    if !eat_json_byte(body, &mut pos, b'{') {
        return false;
    }
    skip_json_ws(body, &mut pos);
    if eat_json_byte(body, &mut pos, b'}') {
        return false;
    }
    let mut found_service = false;
    loop {
        skip_json_ws(body, &mut pos);
        let Some(key) = parse_json_string(body, &mut pos) else {
            return false;
        };
        skip_json_ws(body, &mut pos);
        if !eat_json_byte(body, &mut pos, b':') {
            return false;
        }
        skip_json_ws(body, &mut pos);
        if key == "service" {
            let Some(val) = parse_json_string(body, &mut pos) else {
                return false;
            };
            if val != "lanlink-core" {
                return false;
            }
            found_service = true;
        } else if skip_json_value(body, &mut pos, 0).is_none() {
            return false;
        }
        skip_json_ws(body, &mut pos);
        if eat_json_byte(body, &mut pos, b'}') {
            break;
        }
        if !eat_json_byte(body, &mut pos, b',') {
            return false;
        }
    }
    skip_json_ws(body, &mut pos);
    found_service && pos == body.len()
}

/// Validate an HTTP health-check response: status line `HTTP/1.x 200 ...` and a JSON body
/// separated by the header/boundary blank line with `"service" == "lanlink-core"`.
fn is_lanlink_health_response(resp: &[u8]) -> bool {
    let Some((header_end, sep_len)) = find_subslice(resp, b"\r\n\r\n")
        .map(|i| (i, 4usize))
        .or_else(|| find_subslice(resp, b"\n\n").map(|i| (i, 2usize)))
    else {
        return false;
    };
    let Ok(headers) = std::str::from_utf8(&resp[..header_end]) else {
        return false;
    };
    let status_line = headers.lines().next().unwrap_or("");
    if !status_line.starts_with("HTTP/1.") || !status_line.contains(" 200 ") {
        return false;
    }
    let mut tokens = status_line.split_whitespace();
    let Some(version) = tokens.next() else {
        return false;
    };
    let Some(code) = tokens.next() else {
        return false;
    };
    if !version.starts_with("HTTP/1.") || code != "200" {
        return false;
    }
    body_is_lanlink_service(&resp[header_end + sep_len..])
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let after_update = raw_args.iter().any(|a| a == "--after-update");
    let is_headless = raw_args.iter().any(|a| a == "--headless");
    let is_autostart = raw_args.iter().any(|a| a == "--autostart" || a == "--silent");
    let args: Vec<String> = raw_args
        .into_iter()
        .filter(|a| a != "--after-update")
        .collect();

    #[cfg(windows)]
    let _launch_guard = match NamedMutexGuard::acquire("Local\\LanLink_Launcher_Lock_v1", 20_000) {
        MutexAcquireResult::Acquired(g) => g,
        MutexAcquireResult::TimedOut => {
            if is_headless {
                eprintln!("LanLink headless launch timed out waiting for launcher mutex");
            } else {
                show_error_dialog("另一个 LanLink 实例正在启动或更新中，请稍候片刻后再试。");
            }
            std::process::exit(1);
        }
        MutexAcquireResult::Failed => {
            if is_headless {
                eprintln!("LanLink headless launch failed to create launcher mutex");
            } else {
                show_error_dialog("创建启动互斥锁失败，请重试或检查系统权限。");
            }
            std::process::exit(1);
        }
    };

    if is_headless {
        // Parse optional `--port`, `--data-dir`, `--easytier-dir` so headless mode honors custom flags.
        let mut target_port: u16 = 17890;
        let mut custom_data_dir: Option<String> = None;
        let mut custom_easytier_dir: Option<String> = None;
        let mut i = 0usize;
        while i < args.len() {
            match args[i].as_str() {
                "--port" if i + 1 < args.len() => {
                    if let Ok(p) = args[i + 1].parse::<u16>() {
                        if p > 0 {
                            target_port = p;
                        }
                    }
                    i += 2;
                }
                "--data-dir" if i + 1 < args.len() => {
                    custom_data_dir = Some(args[i + 1].clone());
                    i += 2;
                }
                "--easytier-dir" if i + 1 < args.len() => {
                    custom_easytier_dir = Some(args[i + 1].clone());
                    i += 2;
                }
                _ => {
                    i += 1;
                }
            }
        }

        let is_lanlink_core_up = |port: u16| -> bool {
            let Ok(mut stream) = std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_millis(200),
            ) else {
                return false;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_millis(350)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
            let req = format!(
                "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            );
            if std::io::Write::write_all(&mut stream, req.as_bytes()).is_err() {
                return false;
            }
            let mut resp = Vec::with_capacity(512);
            let mut chunk = [0u8; 512];
            while resp.len() < 4096 {
                match std::io::Read::read(&mut stream, &mut chunk) {
                    Ok(0) => break,
                    Ok(n) => resp.extend_from_slice(&chunk[..n]),
                    Err(_) => break,
                }
            }
            is_lanlink_health_response(&resp)
        };

        if after_update {
            // Wait up to 8s for the previous headless core to finish graceful shutdown after an update.
            for _ in 0..40 {
                if !is_lanlink_core_up(target_port) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        // Always probe whether a LanLink core daemon is already listening on `target_port`
        // so duplicate scheduled/headless triggers never spawn a conflicting core instance.
        if is_lanlink_core_up(target_port) {
            return;
        }
        // Pure headless launch: extract bundle and start ONLY `lanlink-core.exe` (zero Flutter RAM!).
        let root = runtime_root();
        let app_exe = match ensure_extracted(&root) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("LanLink headless extraction failed: {e}");
                std::process::exit(1);
            }
        };
        let core_exe = app_exe.parent().map(|d| {
            d.join(if cfg!(windows) {
                "lanlink-core.exe"
            } else {
                "lanlink-core"
            })
        });
        let Some(core_path) = core_exe.filter(|p| p.is_file()) else {
            eprintln!("LanLink headless core executable missing");
            std::process::exit(1);
        };
        let mut cmd = Command::new(&core_path);
        if let Some(dir) = core_path.parent() {
            cmd.current_dir(dir);
        }
        cmd.arg("--headless");
        if target_port != 17890 {
            cmd.arg("--port").arg(target_port.to_string());
        }
        if let Some(ref dd) = custom_data_dir {
            cmd.arg("--data-dir").arg(dd);
        }
        if let Some(ref ed) = custom_easytier_dir {
            cmd.arg("--easytier-dir").arg(ed);
        }
        if is_autostart {
            cmd.arg("--autostart");
        }
        if let Ok(self_exe) = std::env::current_exe() {
            cmd.arg("--launcher-exe").arg(self_exe);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if let Err(e) = cmd.spawn() {
            eprintln!("LanLink headless core spawn failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    if after_update {
        // Wait for the previous GUI window to finish tearing down instead of focusing it & exiting!
        for _ in 0..40 {
            if !has_existing_window() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    } else if is_autostart {
        // If LanLink is already running (e.g. user launched manually before the boot trigger fired),
        // exit silently without stealing focus or popping up a hidden tray window.
        if has_existing_window() {
            return;
        }
    } else {
        if focus_existing_window_if_running() {
            return;
        }

        #[cfg(windows)]
        if _launch_guard.already_existed {
            // Another launcher instance was already starting up; wait for its window and focus it.
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(150));
                if focus_existing_window_if_running() {
                    return;
                }
            }
            if focus_existing_window_if_running() {
                return;
            }
        }
    }

    let root = runtime_root();
    let app_exe = match ensure_extracted(&root) {
        Ok(p) => p,
        Err(e) => {
            show_error_dialog(&format!(
                "解压运行文件失败：{e}\n\n请检查磁盘空间或安全软件是否拦截了 %LOCALAPPDATA%\\LanLink\\runtime 目录。"
            ));
            std::process::exit(1);
        }
    };

    let mut cmd = Command::new(&app_exe);
    if let Some(dir) = app_exe.parent() {
        cmd.current_dir(dir);
    }
    if let Ok(self_exe) = std::env::current_exe() {
        cmd.env("LANLINK_LAUNCHER_EXE", self_exe);
    }
    if after_update {
        cmd.env("LANLINK_AFTER_UPDATE", "1");
    }
    cmd.args(args);

    if let Err(e) = cmd.spawn() {
        show_error_dialog(&format!(
            "无法启动主程序 {}：{e}\n\n请检查安全软件是否误删了运行文件。",
            app_exe.display()
        ));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "lanlink_launcher_test_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    #[test]
    fn test_health_response_status_and_json_service() {
        let ok = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"status\":\"ok\",\"service\":\"lanlink-core\"}";
        assert!(is_lanlink_health_response(ok));

        for bad in [
            &b"HTTP/1.1 201 Created\r\n\r\n{\"service\":\"lanlink-core\"}"[..],
            &b"HTTP/1.1 2000 Weird\r\n\r\n{\"service\":\"lanlink-core\"}"[..],
            &b"HTTP/1.1 200 OK\r\n\r\n{\"service\":\"other\"}"[..],
            &b"HTTP/1.1 200 OK\r\n\r\n{\"service\":\"lanlink-core-evil\"}"[..],
            &b"HTTP/1.1 200 OK\r\n\r\n{\"note\":\"\\\"service\\\":\\\"lanlink-core\\\"\"}"[..],
            &b"HTTP/1.1 200 OK\r\n\r\n{\"nested\":{\"service\":\"lanlink-core\"}}"[..],
            &b"HTTP/1.1 200 OK\r\nX-Hint: {\"service\":\"lanlink-core\"}\r\n\r\n{\"ok\":true}"[..],
            &b"HTTP/1.1 200 OK\r\n\r\n{\"service\":\"lanlink-core\",}"[..],
        ] {
            assert!(
                !is_lanlink_health_response(bad),
                "response should be rejected: {:?}",
                String::from_utf8_lossy(bad)
            );
        }

        // Escaped unicode for the service value should decode cleanly (`lanlink-core`).
        assert!(is_lanlink_health_response(
            b"HTTP/1.1 200 OK\r\n\r\n{\"service\":\"lanlink\\u002dcore\"}"
        ));
    }

    #[test]
    fn test_extract_zip_rejects_traversal_and_enforces_limits() {
        let zip_bytes = make_zip(&[("bin/hello.txt", b"hello")]);
        let root = temp_dir("extract");
        let ok_dest = root.join("ok");
        extract_zip_to(&zip_bytes, &ok_dest).unwrap();
        assert_eq!(
            fs::read(ok_dest.join("bin/hello.txt")).unwrap(),
            b"hello"
        );

        assert!(extract_zip_to_with_limits(&zip_bytes, &root.join("too_few_entries"), 0, 1024).is_err());
        assert!(extract_zip_to_with_limits(&zip_bytes, &root.join("too_few_bytes"), 10, 4).is_err());

        let traversal = make_zip(&[("../evil.txt", b"bad")]);
        assert!(extract_zip_to(&traversal, &root.join("trav")).is_err());
        assert!(!root.join("evil.txt").exists());

        // Forge a Unix S_IFLNK mode in the central directory external attributes.
        let mut symlink_zip = make_zip(&[("evil-link", b"/tmp/target")]);
        let cd_idx = find_subslice(&symlink_zip, b"PK\x01\x02").expect("central directory");
        symlink_zip[cd_idx + 5] = 3; // Unix creator OS
        let attrs = (0o120777u32) << 16;
        symlink_zip[cd_idx + 38..cd_idx + 42].copy_from_slice(&attrs.to_le_bytes());
        let link_dest = root.join("links");
        assert!(extract_zip_to(&symlink_zip, &link_dest).is_err());
        assert!(fs::symlink_metadata(link_dest.join("evil-link")).is_err());

        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn test_cleanup_old_versions_skips_symlinks() {
        use std::os::unix::fs::symlink;
        let root = temp_dir("cleanup");
        let outside = root.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), b"keep").unwrap();
        let link = root.join("0123456789ab");
        symlink(&outside, &link).unwrap();

        cleanup_old_versions(&root, "ffffffffffff");
        assert!(outside.join("keep.txt").is_file());
        assert!(fs::symlink_metadata(&link).is_ok());

        let _ = fs::remove_dir_all(root);
    }
}
