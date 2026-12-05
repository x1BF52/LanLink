use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::{UpdateInfo, UpdateProgress};

const GITHUB_REPO: &str = "x1BF52/LanLink";
const GITHUB_API_LATEST: &str = "https://api.github.com/repos/x1BF52/LanLink/releases/latest";
const GITHUB_WEB_LATEST: &str = "https://github.com/x1BF52/LanLink/releases/latest";
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/x1BF52/LanLink/releases/download/";

/// Verified working public GitHub acceleration mirrors (probed live against LanLink Releases).
/// Always falls back to official direct GitHub if mirrors are unavailable.
const DEFAULT_GH_DOWNLOAD_MIRRORS: &[(&str, &str)] = &[
    ("gh-proxy.com", "https://gh-proxy.com/"),
    ("hk.gh-proxy.com", "https://hk.gh-proxy.com/"),
    ("ghfast.top", "https://ghfast.top/"),
    ("GitHub 直连", ""),
];

#[derive(Debug, Clone, Serialize)]
pub struct ApplyUpdateResponse {
    pub ok: bool,
    pub will_restart: bool,
    pub downloaded_path: String,
    pub mirror_used: String,
    pub message: String,
}

#[derive(Deserialize)]
struct GhReleaseAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Deserialize)]
struct GhReleaseApi {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GhReleaseAsset>,
}

/// Compare two semver-like strings (`v0.5.1` vs `0.6.0`). Returns true if `latest` > `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let clean = s
            .trim()
            .trim_start_matches('v')
            .trim_start_matches('V')
            .split(['-', '+'])
            .next()
            .unwrap_or("");
        let mut parts = clean.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(latest) > parse(current)
}

fn normalize_mirror_prefix(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return None;
    }
    Some(if trimmed.ends_with('/') {
        trimmed.to_string()
    } else {
        format!("{trimmed}/")
    })
}

/// Parse a SHA-256 hex digest from GitHub API `"sha256:<64hex>"` or a `.sha256` file `"<64hex>  LanLink.exe"`.
pub fn parse_sha256_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let token = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed)
        .split_whitespace()
        .next()?;
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

fn is_pinned_release_url(url: &str) -> bool {
    url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
        && !url.contains("..")
        && !url.chars().any(char::is_control)
}

/// Query latest LanLink GitHub Release:
/// prefers official GitHub API first (short 3.5s timeout), automatically falling back
/// to verified China mirrors when direct GitHub access is blocked or slow.
pub async fn check_for_update(custom_mirror: Option<String>) -> Result<UpdateInfo, String> {
    tokio::task::spawn_blocking(move || check_for_update_blocking(custom_mirror.as_deref()))
        .await
        .map_err(|e| format!("检查更新任务异常: {e}"))?
}

fn check_for_update_blocking(custom_mirror: Option<&str>) -> Result<UpdateInfo, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let ua = format!("LanLink/{current}");

    let mut endpoints: Vec<(String, String, u64)> = Vec::new();
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        endpoints.push((
            "自定义镜像".to_string(),
            format!("{prefix}{GITHUB_API_LATEST}"),
            6,
        ));
    }
    // 1. Official GitHub API first with crisp 3.5s timeout (authoritative metadata + asset digest)
    endpoints.push(("GitHub 官方".to_string(), GITHUB_API_LATEST.to_string(), 4));
    // 2. Domestic mirror fallbacks when direct GitHub is unreachable
    endpoints.push((
        "gh-proxy.com".to_string(),
        format!("https://gh-proxy.com/{GITHUB_API_LATEST}"),
        6,
    ));
    endpoints.push((
        "hk.gh-proxy.com".to_string(),
        format!("https://hk.gh-proxy.com/{GITHUB_API_LATEST}"),
        6,
    ));
    // 3. Fallback via ghfast.top JSON redirect on releases/latest
    endpoints.push((
        "ghfast.top".to_string(),
        format!("https://ghfast.top/{GITHUB_WEB_LATEST}"),
        6,
    ));

    let mut last_err = String::from("所有更新源均连接超时");
    for (label, url, timeout_secs) in endpoints {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(if timeout_secs <= 4 { 3500 } else { 5000 }))
            .timeout(Duration::from_secs(timeout_secs))
            .build();
        let resp = match agent
            .get(&url)
            .set("User-Agent", &ua)
            .set("Accept", "application/json")
            .call()
        {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("{label}: {e}");
                continue;
            }
        };
        let Ok(text) = resp.into_string() else {
            last_err = format!("{label}: 读取响应失败");
            continue;
        };
        let Ok(rel) = serde_json::from_str::<GhReleaseApi>(&text) else {
            last_err = format!("{label}: 响应非有效 Release JSON");
            continue;
        };
        let tag = rel.tag_name.trim().to_string();
        if tag.is_empty()
            || !tag
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            continue;
        }
        let latest = tag.trim_start_matches(['v', 'V']).to_string();
        let has_update = is_newer_version(&current, &latest);

        let canonical_exe_url =
            format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/LanLink.exe");
        let exe_asset = rel
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("LanLink.exe"));
        let download_url = exe_asset
            .map(|a| a.browser_download_url.clone())
            .filter(|u| is_pinned_release_url(u))
            .unwrap_or(canonical_exe_url);

        let sha256 = exe_asset
            .and_then(|a| a.digest.as_deref())
            .and_then(parse_sha256_hex);
        let sha256_url = rel
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("LanLink.exe.sha256"))
            .map(|a| a.browser_download_url.clone())
            .filter(|u| is_pinned_release_url(u))
            .or_else(|| {
                Some(format!(
                    "https://github.com/{GITHUB_REPO}/releases/download/{tag}/LanLink.exe.sha256"
                ))
            });

        let release_url = rel
            .html_url
            .filter(|s| s.starts_with(&format!("https://github.com/{GITHUB_REPO}/")))
            .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"));

        return Ok(UpdateInfo {
            current_version: current,
            latest_version: latest,
            has_update,
            release_notes: rel.body.trim().chars().take(1500).collect(),
            download_url,
            release_url,
            asset_name: "LanLink.exe".to_string(),
            sha256,
            sha256_url,
            published_at: rel.published_at,
            checked_via: label,
        });
    }

    Err(format!("检查更新失败（{last_err}）"))
}

fn fetch_expected_sha256(
    sha256_url: &str,
    custom_mirror: Option<&str>,
    ua: &str,
) -> Option<(String, bool)> {
    if !is_pinned_release_url(sha256_url) {
        return None;
    }
    // 1. Prefer authoritative official GitHub checksum first
    let direct_agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(3500))
        .timeout(Duration::from_secs(5))
        .build();
    if let Ok(resp) = direct_agent.get(sha256_url).set("User-Agent", ua).call() {
        if let Ok(text) = resp.into_string() {
            if let Some(hash) = parse_sha256_hex(&text) {
                return Some((hash, true));
            }
        }
    }

    // 2. Fallback to mirrors (marked non-authoritative so binary can be verified across mirrors)
    let mut mirror_urls: Vec<String> = Vec::new();
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        mirror_urls.push(format!("{prefix}{sha256_url}"));
    }
    for &(_, prefix) in DEFAULT_GH_DOWNLOAD_MIRRORS {
        if !prefix.is_empty() {
            mirror_urls.push(format!("{prefix}{sha256_url}"));
        }
    }
    for url in mirror_urls {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout(Duration::from_secs(6))
            .build();
        if let Ok(resp) = agent.get(&url).set("User-Agent", ua).call() {
            if let Ok(text) = resp.into_string() {
                if let Some(hash) = parse_sha256_hex(&text) {
                    return Some((hash, false));
                }
            }
        }
    }
    None
}

pub type UpdateProgressCallback = Arc<dyn Fn(UpdateProgress) + Send + Sync>;

/// Download the latest single-file `LanLink.exe` via accelerated mirrors, verify Windows PE header,
/// file size, and SHA-256 checksum, and (on Windows portable SFX launches) schedule automatic
/// replacement + relaunch cleanly after the current GUI process exits.
pub async fn download_and_apply_update(
    data_dir: PathBuf,
    info: UpdateInfo,
    custom_mirror: Option<String>,
    launcher_exe_override: Option<PathBuf>,
    parent_gui_pid: Option<u32>,
    on_progress: Option<UpdateProgressCallback>,
) -> Result<ApplyUpdateResponse, String> {
    tokio::task::spawn_blocking(move || {
        download_and_apply_blocking(
            &data_dir,
            &info,
            custom_mirror.as_deref(),
            launcher_exe_override.as_deref(),
            parent_gui_pid,
            on_progress.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("下载更新任务异常: {e}"))?
}

fn download_and_apply_blocking(
    data_dir: &Path,
    info: &UpdateInfo,
    custom_mirror: Option<&str>,
    launcher_exe_override: Option<&Path>,
    parent_gui_pid: Option<u32>,
    on_progress: Option<&(dyn Fn(UpdateProgress) + Send + Sync)>,
) -> Result<ApplyUpdateResponse, String> {
    let emit = |downloaded_bytes: u64, total_bytes: Option<u64>, mirror: &str, stage: &str| {
        if let Some(cb) = on_progress {
            cb(UpdateProgress {
                downloaded_bytes,
                total_bytes,
                mirror: mirror.to_string(),
                stage: stage.to_string(),
            });
        }
    };
    if !is_pinned_release_url(info.download_url.trim()) {
        return Err("更新下载地址未通过安全校验（仅允许官方 GitHub Release 路径）".into());
    }

    let updates_dir = data_dir.join("updates");
    fs::create_dir_all(&updates_dir).map_err(|e| format!("创建更新目录失败: {e}"))?;

    let safe_ver: String = info
        .latest_version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let final_path = updates_dir.join(format!("LanLink-v{safe_ver}.exe"));
    let part_path = updates_dir.join(format!(
        "LanLink-v{safe_ver}.{}.part",
        uuid::Uuid::new_v4()
    ));

    let ua = format!("LanLink/{}", env!("CARGO_PKG_VERSION"));
    let expected_sha256_info: Option<(String, bool)> = info
        .sha256
        .as_deref()
        .and_then(parse_sha256_hex)
        .map(|h| (h, info.checked_via == "GitHub 官方"))
        .or_else(|| {
            info.sha256_url
                .as_deref()
                .and_then(|u| fetch_expected_sha256(u, custom_mirror, &ua))
        });
    let expected_sha256 = expected_sha256_info.as_ref().map(|(h, _)| h.clone());
    let sha_authoritative = expected_sha256_info.is_some_and(|(_, auth)| auth);

    let mut candidates: Vec<(String, String, bool)> = Vec::new();
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        candidates.push((
            "自定义镜像".to_string(),
            format!("{prefix}{}", info.download_url),
            false,
        ));
    }
    for &(label, prefix) in DEFAULT_GH_DOWNLOAD_MIRRORS {
        candidates.push((
            label.to_string(),
            format!("{prefix}{}", info.download_url),
            prefix.is_empty(),
        ));
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(60))
        .build();

    let mut used_mirror = String::new();
    let mut sha_verified = false;
    let mut last_err = String::from("所有下载镜像均失败");

    for (label, url, is_official_direct) in candidates {
        // Never install an unverified binary from a third-party mirror if SHA-256 could not be obtained.
        if !is_official_direct && expected_sha256.is_none() {
            last_err = format!(
                "{label}: 未获取到 SHA-256 校验值，已跳过第三方镜像以防篡改"
            );
            continue;
        }
        let _ = fs::remove_file(&part_path);
        emit(0, None, &label, "connecting");
        let resp = match agent.get(&url).set("User-Agent", &ua).call() {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("{label}: {e}");
                continue;
            }
        };

        let expected_len = resp
            .header("Content-Length")
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&n| n >= 1024 * 1024);
        emit(0, expected_len, &label, "downloading");

        let mut reader = resp.into_reader();
        let mut header = [0u8; 2];
        if reader.read_exact(&mut header).is_err() || &header != b"MZ" {
            last_err = format!("{label}: 返回内容不是有效的 Windows 可执行文件（可能镜像限流）");
            continue;
        }

        let write_res = (|| -> std::io::Result<(u64, String)> {
            let mut f = File::create(&part_path)?;
            let mut hasher = Sha256::new();
            f.write_all(&header)?;
            hasher.update(header);
            let mut total: u64 = 2;
            let mut last_emit = Instant::now();
            let mut last_emit_bytes: u64 = 0;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..n])?;
                hasher.update(&buf[..n]);
                total = total.saturating_add(n as u64);
                if last_emit.elapsed() >= Duration::from_millis(120)
                    || total.saturating_sub(last_emit_bytes) >= 256 * 1024
                {
                    emit(total, expected_len, &label, "downloading");
                    last_emit = Instant::now();
                    last_emit_bytes = total;
                }
            }
            emit(total, expected_len.or(Some(total)), &label, "verifying");
            f.sync_all()?;
            Ok((total, hex::encode(hasher.finalize())))
        })();

        match write_res {
            Ok((total_bytes, _)) if expected_len.is_some_and(|exp| total_bytes != exp) => {
                let _ = fs::remove_file(&part_path);
                last_err = format!(
                    "{label}: 下载不完整 ({total_bytes} / {} 字节)，已切换下一镜像",
                    expected_len.unwrap_or(0)
                );
            }
            Ok((total_bytes, _)) if total_bytes < 1024 * 1024 => {
                let _ = fs::remove_file(&part_path);
                last_err = format!("{label}: 下载文件过小 ({total_bytes} 字节)，已跳过");
            }
            Ok((_, actual_sha)) => {
                if let Some(ref exp_sha) = expected_sha256 {
                    if actual_sha != *exp_sha {
                        let _ = fs::remove_file(&part_path);
                        last_err = format!(
                            "{label}: SHA-256 完整性校验不匹配，已拒绝该镜像文件"
                        );
                        continue;
                    }
                    sha_verified = true;
                }
                if fs::rename(&part_path, &final_path).is_err() {
                    // Fallback copy if target already exists and locked
                    if let Err(e) = fs::copy(&part_path, &final_path) {
                        let _ = fs::remove_file(&part_path);
                        last_err = format!("{label}: 落盘失败 ({e})");
                        continue;
                    }
                    let _ = fs::remove_file(&part_path);
                }
                used_mirror = label;
                break;
            }
            Err(e) => {
                let _ = fs::remove_file(&part_path);
                last_err = format!("{label}: 写入失败 ({e})");
            }
        }
    }

    if used_mirror.is_empty() || !final_path.is_file() {
        return Err(format!("自动下载新版失败（{last_err}），可改用浏览器打开 Release 页面下载"));
    }

    let verify_tag = if sha_verified && sha_authoritative {
        "（官方 SHA-256 校验通过）"
    } else if sha_verified {
        "（SHA-256 校验通过）"
    } else {
        "（GitHub 官方 HTTPS 直连）"
    };

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let launcher_exe = launcher_exe_override
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| {
                std::env::var("LANLINK_LAUNCHER_EXE")
                    .ok()
                    .map(PathBuf::from)
                    .filter(|p| p.is_file())
            });

        if let Some(target_exe) = launcher_exe {
            let script_path = updates_dir.join("apply-update.ps1");
            let src_esc = final_path.to_string_lossy().replace('\'', "''");
            let dst_esc = target_exe.to_string_lossy().replace('\'', "''");
            let gui_pid = parent_gui_pid.unwrap_or(0);
            // Write with UTF-8 BOM so Windows PowerShell 5.1 decodes Chinese paths reliably!
            let script = format!(
                "\u{FEFF}$src = '{src_esc}'\n\
                 $dst = '{dst_esc}'\n\
                 $guiPid = {gui_pid}\n\
                 if ($guiPid -gt 0) {{\n\
                     for ($w = 0; $w -lt 60; $w++) {{\n\
                         if (-not (Get-Process -Id $guiPid -ErrorAction SilentlyContinue)) {{ break }}\n\
                         Start-Sleep -Milliseconds 300\n\
                     }}\n\
                     Start-Sleep -Milliseconds 300\n\
                 }} else {{\n\
                     Start-Sleep -Milliseconds 1800\n\
                 }}\n\
                 $replaced = $false\n\
                 for ($i = 0; $i -lt 20; $i++) {{\n\
                     try {{\n\
                         Copy-Item -LiteralPath $src -Destination $dst -Force -ErrorAction Stop\n\
                         $replaced = $true\n\
                         break\n\
                     }} catch {{\n\
                         Start-Sleep -Milliseconds 500\n\
                     }}\n\
                 }}\n\
                 if ($replaced) {{\n\
                     Start-Process -FilePath $dst -ArgumentList '--after-update'\n\
                 }} else {{\n\
                     Start-Process -FilePath $src -ArgumentList '--after-update'\n\
                 }}\n"
            );
            let script_arg = script_path.to_string_lossy().into_owned();
            if fs::write(&script_path, script.as_bytes()).is_ok()
                && Command::new("powershell")
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-WindowStyle",
                        "Hidden",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                        script_arg.as_str(),
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .is_ok()
            {
                let message = format!(
                    "已通过 {used_mirror} 下载 v{}{verify_tag}，正在自动替换原 LanLink.exe 并重启...",
                    info.latest_version
                );
                return Ok(ApplyUpdateResponse {
                    ok: true,
                    will_restart: true,
                    downloaded_path: final_path.display().to_string(),
                    mirror_used: used_mirror,
                    message,
                });
            }
        }

        // Portable ZIP launch or read-only folder: launch downloaded single-file EXE directly
        let _ = Command::new(&final_path).arg("--after-update").spawn();
        let message = format!(
            "已通过 {used_mirror} 下载新版{verify_tag}至 {} 并启动新版！",
            final_path.display()
        );
        Ok(ApplyUpdateResponse {
            ok: true,
            will_restart: true,
            downloaded_path: final_path.display().to_string(),
            mirror_used: used_mirror,
            message,
        })
    }

    #[cfg(not(windows))]
    {
        let _ = (launcher_exe_override, parent_gui_pid);
        let message = format!(
            "已通过 {used_mirror} 下载新版{verify_tag}至 {}",
            final_path.display()
        );
        Ok(ApplyUpdateResponse {
            ok: true,
            will_restart: false,
            downloaded_path: final_path.display().to_string(),
            mirror_used: used_mirror,
            message,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("0.5.1", "0.6.0"));
        assert!(is_newer_version("0.5.1", "v0.5.2"));
        assert!(is_newer_version("0.5.1", "1.0.0"));
        assert!(!is_newer_version("0.6.0", "0.6.0"));
        assert!(!is_newer_version("0.6.0", "0.5.9"));
        assert!(!is_newer_version("0.6.0", "v0.5.1+14"));
    }

    #[test]
    fn test_sha256_parsing_and_url_pinning() {
        let hex64 = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
        assert_eq!(parse_sha256_hex(&format!("sha256:{hex64}")).as_deref(), Some(hex64));
        assert_eq!(parse_sha256_hex(&format!("{}  LanLink.exe\n", hex64.to_uppercase())).as_deref(), Some(hex64));
        assert!(parse_sha256_hex("not-a-hash").is_none());
        assert!(is_pinned_release_url(
            "https://github.com/x1BF52/LanLink/releases/download/v0.8.1/LanLink.exe"
        ));
        assert!(!is_pinned_release_url("https://evil.com/LanLink.exe"));
    }
}
