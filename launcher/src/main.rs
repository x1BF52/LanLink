#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::process::Command;

const PAYLOAD_ZIP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));
const PAYLOAD_HASH: &str = env!("LANLINK_PAYLOAD_HASH");

/// On Windows, check if an existing LanLink window is already running (even if hidden in the tray).
/// If found, show, restore & focus it instead of spawning a competing second window.
#[cfg(windows)]
fn focus_existing_window_if_running() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };
    let title: Vec<u16> = "LanLink\0".encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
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

fn runtime_root() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(appdata).join("LanLink").join("runtime");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".lanlink").join("runtime");
    }
    std::env::temp_dir().join("LanLink").join("runtime")
}

fn extract_zip_to(bytes: &[u8], dest: &Path) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    let reader = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = dest.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = fs::File::create(&out_path)?;
            io::copy(&mut entry, &mut out_file)?;
        }
    }
    Ok(())
}

fn cleanup_old_versions(root: &Path, keep_dir_name: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name != keep_dir_name && !name.starts_with(".staging-") {
                    // Best-effort cleanup; Windows naturally refuses removal if files are in use.
                    let _ = fs::remove_dir_all(&path);
                }
            }
        }
    }
}

fn ensure_extracted(root: &Path) -> io::Result<PathBuf> {
    let target_dir = root.join(PAYLOAD_HASH);
    let marker = target_dir.join(".ready");
    let app_exe = target_dir.join(if cfg!(windows) {
        "lanlink_app.exe"
    } else {
        "lanlink_app"
    });

    if marker.is_file() && app_exe.is_file() {
        return Ok(app_exe);
    }

    fs::create_dir_all(root)?;
    let staging = root.join(format!(".staging-{}-{}", PAYLOAD_HASH, std::process::id()));
    let _ = fs::remove_dir_all(&staging);

    extract_zip_to(PAYLOAD_ZIP, &staging)?;
    fs::write(staging.join(".ready"), PAYLOAD_HASH)?;

    if target_dir.exists() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    if fs::rename(&staging, &target_dir).is_err() {
        let _ = fs::remove_dir_all(&staging);
        if !app_exe.is_file() {
            return Err(io::Error::other(
                "concurrent extraction failed to produce lanlink_app executable",
            ));
        }
    }

    cleanup_old_versions(root, PAYLOAD_HASH);
    Ok(app_exe)
}

fn main() {
    if focus_existing_window_if_running() {
        return;
    }

    let root = runtime_root();
    let app_exe = match ensure_extracted(&root) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("LanLink launcher extraction failed: {e}");
            std::process::exit(1);
        }
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cmd = Command::new(&app_exe);
    if let Some(dir) = app_exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.args(args);

    if let Err(e) = cmd.spawn() {
        eprintln!("Failed to launch {}: {e}", app_exe.display());
        std::process::exit(1);
    }
}
