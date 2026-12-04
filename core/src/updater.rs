use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::models::UpdateInfo;

const GITHUB_REPO: &str = "x1BF52/LanLink";
const GITHUB_API_LATEST: &str = "https://api.github.com/repos/x1BF52/LanLink/releases/latest";
const GITHUB_WEB_LATEST: &str = "https://github.com/x1BF52/LanLink/releases/latest";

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

/// Query latest LanLink GitHub Release through verified China mirrors with direct GitHub fallback.
pub async fn check_for_update(custom_mirror: Option<String>) -> Result<UpdateInfo, String> {
    tokio::task::spawn_blocking(move || check_for_update_blocking(custom_mirror.as_deref()))
        .await
        .map_err(|e| format!("检查更新任务异常: {e}"))?
}

fn check_for_update_blocking(custom_mirror: Option<&str>) -> Result<UpdateInfo, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(7))
        .build();
    let ua = format!("LanLink/{current}");

    let mut endpoints: Vec<(String, String)> = Vec::new();
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        endpoints.push(("自定义镜像".to_string(), format!("{prefix}{GITHUB_API_LATEST}")));
    }
    endpoints.push((
        "gh-proxy.com".to_string(),
        format!("https://gh-proxy.com/{GITHUB_API_LATEST}"),
    ));
    endpoints.push((
        "hk.gh-proxy.com".to_string(),
        format!("https://hk.gh-proxy.com/{GITHUB_API_LATEST}"),
    ));
    endpoints.push(("GitHub API".to_string(), GITHUB_API_LATEST.to_string()));
    // Fallback via ghfast.top JSON redirect on releases/latest (in case api.github.com is rate-limited)
    endpoints.push((
        "ghfast.top".to_string(),
        format!("https://ghfast.top/{GITHUB_WEB_LATEST}"),
    ));

    let mut last_err = String::from("所有更新源均连接超时");
    for (label, url) in endpoints {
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
        if tag.is_empty() {
            continue;
        }
        let latest = tag.trim_start_matches(['v', 'V']).to_string();
        let has_update = is_newer_version(&current, &latest);

        let exe_asset = rel
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("LanLink.exe"));
        let download_url = exe_asset
            .map(|a| a.browser_download_url.clone())
            .unwrap_or_else(|| {
                format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/LanLink.exe")
            });
        let release_url = rel
            .html_url
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"));

        return Ok(UpdateInfo {
            current_version: current,
            latest_version: latest,
            has_update,
            release_notes: rel.body.trim().chars().take(1500).collect(),
            download_url,
            release_url,
            asset_name: "LanLink.exe".to_string(),
            published_at: rel.published_at,
            checked_via: label,
        });
    }

    Err(format!("检查更新失败（{last_err}）"))
}

/// Download the latest single-file `LanLink.exe` via accelerated mirrors, verify Windows PE header
/// and file size, and (on Windows portable SFX launches) schedule automatic replacement + relaunch.
pub async fn download_and_apply_update(
    data_dir: PathBuf,
    info: UpdateInfo,
    custom_mirror: Option<String>,
    launcher_exe_override: Option<PathBuf>,
) -> Result<ApplyUpdateResponse, String> {
    tokio::task::spawn_blocking(move || {
        download_and_apply_blocking(
            &data_dir,
            &info,
            custom_mirror.as_deref(),
            launcher_exe_override.as_deref(),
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
) -> Result<ApplyUpdateResponse, String> {
    if info.download_url.trim().is_empty() {
        return Err("未找到新版本下载地址".into());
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

    let mut candidates: Vec<(String, String)> = Vec::new();
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        candidates.push((
            "自定义镜像".to_string(),
            format!("{prefix}{}", info.download_url),
        ));
    }
    for &(label, prefix) in DEFAULT_GH_DOWNLOAD_MIRRORS {
        candidates.push((label.to_string(), format!("{prefix}{}", info.download_url)));
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(60))
        .build();
    let ua = format!("LanLink/{}", env!("CARGO_PKG_VERSION"));

    let mut used_mirror = String::new();
    let mut last_err = String::from("所有下载镜像均失败");

    for (label, url) in candidates {
        let _ = fs::remove_file(&part_path);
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

        let mut reader = resp.into_reader();
        let mut header = [0u8; 2];
        if reader.read_exact(&mut header).is_err() || &header != b"MZ" {
            last_err = format!("{label}: 返回内容不是有效的 Windows 可执行文件（可能镜像限流）");
            continue;
        }

        let write_res = (|| -> std::io::Result<u64> {
            let mut f = File::create(&part_path)?;
            f.write_all(&header)?;
            let copied = std::io::copy(&mut reader, &mut f)?;
            f.sync_all()?;
            Ok(copied + 2)
        })();

        match write_res {
            Ok(total_bytes) if expected_len.is_some_and(|exp| total_bytes != exp) => {
                let _ = fs::remove_file(&part_path);
                last_err = format!(
                    "{label}: 下载不完整 ({total_bytes} / {} 字节)，已切换下一镜像",
                    expected_len.unwrap_or(0)
                );
            }
            Ok(total_bytes) if total_bytes >= 1024 * 1024 => {
                if fs::rename(&part_path, &final_path).is_err() {
                    // Fallback copy if target already exists and locked
                    let _ = fs::copy(&part_path, &final_path);
                    let _ = fs::remove_file(&part_path);
                }
                used_mirror = label;
                break;
            }
            Ok(total_bytes) => {
                let _ = fs::remove_file(&part_path);
                last_err = format!("{label}: 下载文件过小 ({total_bytes} 字节)，已跳过");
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
            let script = format!(
                "$src = '{src_esc}'\n\
                 $dst = '{dst_esc}'\n\
                 Start-Sleep -Milliseconds 1200\n\
                 $replaced = $false\n\
                 for ($i = 0; $i -lt 20; $i++) {{\n\
                     try {{\n\
                         Copy-Item -Path $src -Destination $dst -Force -ErrorAction Stop\n\
                         $replaced = $true\n\
                         break\n\
                     }} catch {{\n\
                         Start-Sleep -Milliseconds 500\n\
                     }}\n\
                 }}\n\
                 if ($replaced) {{\n\
                     Start-Process -FilePath $dst\n\
                 }} else {{\n\
                     Start-Process -FilePath $src\n\
                 }}\n"
            );
            let script_arg = script_path.to_string_lossy().into_owned();
            if fs::write(&script_path, script).is_ok()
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
                    "已通过 {used_mirror} 下载 v{}，正在自动替换原 LanLink.exe 并重启...",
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
        let _ = Command::new(&final_path).spawn();
        let message = format!(
            "已通过 {used_mirror} 下载新版至 {} 并启动新版！",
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
        let _ = launcher_exe_override;
        let message = format!(
            "已通过 {used_mirror} 下载新版至 {}",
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
}
