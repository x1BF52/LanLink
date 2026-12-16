use crate::ui::Palette;

#[cfg(unix)]
use std::fs::{self, OpenOptions};
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use lanlink_core::network::is_elevated_admin;

#[cfg(unix)]
const RELEASE_MIRROR_PREFIXES: &[&str] = &[
    "",
    "https://edgeone.gh-proxy.com/",
    "https://gh-proxy.com/",
    "https://hk.gh-proxy.com/",
    "https://ghfast.top/",
];

#[cfg(unix)]
fn is_safe_root_script(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            meta.file_type().is_file()
                && meta.uid() == 0
                && (meta.mode() & 0o022) == 0
        }
        Err(_) => false,
    }
}

#[cfg(unix)]
fn find_cached_install_script() -> Option<PathBuf> {
    let elevated = is_elevated_admin();
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from("/usr/local/lib/lanlink/install-linux.sh")];
    // Never load scripts from `$HOME` when running elevated (e.g. `sudo -E`) to prevent local privilege escalation.
    if !elevated {
        if let Ok(h) = std::env::var("HOME") {
            candidates.push(PathBuf::from(h).join(".local/lib/lanlink/install-linux.sh"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            candidates.push(p.join("install-linux.sh"));
        }
    }
    candidates.into_iter().find(|p| {
        if elevated {
            is_safe_root_script(p)
        } else {
            p.is_file()
        }
    })
}

#[cfg(unix)]
fn resolve_signed_release_tag(agent: &ureq::Agent, requested: Option<&str>) -> Result<String, String> {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        let tag = if raw.starts_with('v') {
            raw.to_string()
        } else {
            format!("v{raw}")
        };
        if !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err("版本号包含非法字符".to_string());
        }
        return Ok(tag);
    }

    let api_urls = [
        "https://api.github.com/repos/x1BF52/LanLink/releases?per_page=10",
        "https://api.github.com/repos/x1BF52/LanLink/releases/latest",
    ];
    for api in api_urls {
        if let Ok(resp) = agent
            .get(api)
            .set("User-Agent", "LanLink-CLI")
            .set("Accept", "application/vnd.github+json")
            .call()
        {
            if let Some(val) = resp
                .into_string()
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            {
                let items: Vec<&serde_json::Value> = if let Some(arr) = val.as_array() {
                    arr.iter().collect()
                } else {
                    vec![&val]
                };
                for rel in items {
                    if rel.get("draft").and_then(|v| v.as_bool()) == Some(true) {
                        continue;
                    }
                    let has_sig = rel
                        .get("assets")
                        .and_then(|v| v.as_array())
                        .is_some_and(|assets| {
                            assets.iter().any(|a| {
                                matches!(
                                    a.get("name").and_then(|n| n.as_str()),
                                    Some("SHA256SUMS.sig") | Some("install-linux.sh.sig")
                                )
                            })
                        });
                    if !has_sig {
                        continue;
                    }
                    if let Some(tag) = rel.get("tag_name").and_then(|t| t.as_str()) {
                        let t = tag.trim();
                        if !t.is_empty()
                            && t.chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                        {
                            return Ok(t.to_string());
                        }
                    }
                }
            }
        }
    }
    Err("未能从 GitHub Release 获取带 Ed25519 签名的安装脚本版本，请检查网络或使用 --version 指定版本".to_string())
}

#[cfg(unix)]
fn read_http_bytes_bounded(resp: ureq::Response, max_bytes: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(max_bytes + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    Some(buf)
}

#[cfg(unix)]
struct VerifiedInstallPlan {
    script_path: PathBuf,
    tag: String,
    expected_tarball_sha256: Option<String>,
}

#[cfg(unix)]
fn current_linux_cli_tarball_name() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Some("LanLink-cli-linux-x86_64.tar.gz"),
        "aarch64" => Some("LanLink-cli-linux-arm64.tar.gz"),
        _ => None,
    }
}

#[cfg(unix)]
fn fetch_install_script_to_temp(version: Option<&str>) -> Result<VerifiedInstallPlan, String> {
    use sha2::{Digest, Sha256};

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .build();

    let tag = resolve_signed_release_tag(&agent, version)?;
    let base_canonical = format!("https://github.com/x1BF52/LanLink/releases/download/{tag}");
    let script_canonical = format!("{base_canonical}/install-linux.sh");
    let sums_canonical = format!("{base_canonical}/SHA256SUMS");
    let sums_sig_canonical = format!("{base_canonical}/SHA256SUMS.sig");
    let legacy_sig_canonical = format!("{script_canonical}.sig");

    let mut prefixes: Vec<String> = Vec::new();
    if let Ok(mirror) = std::env::var("LANLINK_MIRROR") {
        let m = mirror.trim().trim_end_matches('/');
        if m.starts_with("https://") {
            prefixes.push(format!("{m}/"));
        }
    }
    for p in RELEASE_MIRROR_PREFIXES {
        prefixes.push((*p).to_string());
    }

    let mut last_err = "所有镜像均下载失败".to_string();
    for prefix in &prefixes {
        let script_url = format!("{prefix}{script_canonical}");
        let Ok(resp) = agent.get(&script_url).set("User-Agent", "LanLink-CLI").call() else {
            continue;
        };
        let Some(body_bytes) = read_http_bytes_bounded(resp, 512 * 1024) else {
            last_err = format!("镜像 {script_url} 返回的脚本体积异常");
            continue;
        };
        let Ok(body_str) = std::str::from_utf8(&body_bytes) else {
            last_err = format!("镜像 {script_url} 返回的内容非有效文本");
            continue;
        };
        let valid_shebang =
            body_str.starts_with("#!/bin/sh") || body_str.starts_with("#!/usr/bin/env bash");
        if !valid_shebang || !body_str.contains("LanLink") {
            last_err = format!("镜像 {script_url} 返回的内容非有效安装脚本");
            continue;
        }
        let sha_hex = hex::encode(Sha256::digest(&body_bytes));

        // 1. Prefer unified SHA256SUMS + SHA256SUMS.sig (verifies BOTH install-linux.sh AND the
        //    architecture-matched CLI tarball against the embedded Ed25519 public key!)
        let sums_url = format!("{prefix}{sums_canonical}");
        let sums_sig_url = format!("{prefix}{sums_sig_canonical}");
        let mut verified = false;
        let mut expected_tarball_sha256: Option<String> = None;
        if let (Ok(m_resp), Ok(s_resp)) = (
            agent.get(&sums_url).set("User-Agent", "LanLink-CLI").call(),
            agent
                .get(&sums_sig_url)
                .set("User-Agent", "LanLink-CLI")
                .call(),
        ) {
            if let (Some(sums_bytes), Ok(sig_text)) = (
                read_http_bytes_bounded(m_resp, 256 * 1024),
                s_resp.into_string(),
            ) {
                match lanlink_core::updater::verify_sha256sums_manifest_for_tag(
                    &sums_bytes,
                    &sig_text,
                    "install-linux.sh",
                    Some(&tag),
                ) {
                    Ok(expected_sha) if expected_sha == sha_hex => {
                        if let Some(tar_name) = current_linux_cli_tarball_name() {
                            match lanlink_core::updater::verify_sha256sums_manifest_for_tag(
                                &sums_bytes,
                                &sig_text,
                                tar_name,
                                Some(&tag),
                            ) {
                                Ok(tar_sha) => {
                                    expected_tarball_sha256 = Some(tar_sha);
                                    verified = true;
                                }
                                Err(e) => {
                                    last_err = format!(
                                        "官方签名清单中缺少当前架构安装包 {tar_name} 的校验条目: {e}"
                                    );
                                    continue;
                                }
                            }
                        } else {
                            verified = true;
                        }
                    }
                    Ok(_) => {
                        last_err =
                            "安装脚本 SHA-256 与官方签名清单 SHA256SUMS 不一致（已拒绝执行）"
                                .to_string();
                        continue;
                    }
                    Err(e) => {
                        last_err =
                            format!("SHA256SUMS 官方 Ed25519 签名校验失败（已拒绝执行）: {e}");
                        continue;
                    }
                }
            }
        }

        // 2. Fallback to legacy per-file install-linux.sh.sig (e.g. v0.9.1-rc15)
        if !verified {
            let legacy_sig_url = format!("{prefix}{legacy_sig_canonical}");
            let Ok(sig_resp) = agent
                .get(&legacy_sig_url)
                .set("User-Agent", "LanLink-CLI")
                .call()
            else {
                last_err = format!("未能下载官方签名文件 ({sums_sig_url})");
                continue;
            };
            let Ok(sig_text) = sig_resp.into_string() else {
                last_err = "读取签名文件内容失败".to_string();
                continue;
            };
            if let Err(e) = lanlink_core::updater::verify_release_signature(&sha_hex, &sig_text) {
                last_err = format!("安装脚本 Ed25519 官方签名校验失败（已拒绝执行）: {e}");
                continue;
            }
        }

        use std::os::unix::fs::OpenOptionsExt;
        let out = std::env::temp_dir()
            .join(format!("lanlink-install-{}.sh", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&out)
            .map_err(|e| format!("创建临时更新脚本失败: {e}"))?;
        file.write_all(&body_bytes)
            .map_err(|e| format!("写入临时更新脚本失败: {e}"))?;
        let _ = file.sync_all();
        return Ok(VerifiedInstallPlan {
            script_path: out,
            tag,
            expected_tarball_sha256,
        });
    }
    Err(format!(
        "下载并验签在线安装/更新脚本失败: {last_err}"
    ))
}

pub(crate) fn do_update_command(version: Option<String>, pal: Palette) -> Result<(), String> {
    #[cfg(not(unix))]
    {
        let _ = (version, pal);
        Err("命令行一键更新仅支持 Linux/Unix，Windows 请使用桌面客户端内热更新".to_string())
    }
    #[cfg(unix)]
    {
        pal.info("正在拉取并校验 Ed25519 官方签名清单与更新脚本，执行平滑升级（保留全部房间配置）...");
        let plan = fetch_install_script_to_temp(version.as_deref())?;
        let mut cmd = Command::new("sh");
        cmd.arg(&plan.script_path)
            .arg("--update")
            .arg("--version")
            .arg(&plan.tag);
        if let Some(ref expected_sha) = plan.expected_tarball_sha256 {
            cmd.arg("--expected-sha256").arg(expected_sha);
        }
        let status = cmd
            .status()
            .map_err(|e| format!("执行更新脚本失败: {e}"))?;
        let _ = fs::remove_file(&plan.script_path);
        if status.success() {
            Ok(())
        } else {
            Err("更新流程未完成，请查看上方输出信息".to_string())
        }
    }
}

pub(crate) fn do_uninstall_command(keep_data: bool, pal: Palette) -> Result<(), String> {
    #[cfg(not(unix))]
    {
        let _ = (keep_data, pal);
        Err("命令行一键卸载仅支持 Linux/Unix".to_string())
    }
    #[cfg(unix)]
    {
        let (script, is_temp) = if let Some(cached) = find_cached_install_script() {
            (cached, false)
        } else {
            pal.info("本地未找到卸载脚本缓存，正在拉取并验签官方卸载脚本...");
            (fetch_install_script_to_temp(None)?.script_path, true)
        };
        let mut cmd = Command::new("sh");
        cmd.arg(&script).arg("--uninstall");
        if keep_data {
            cmd.arg("--keep-data");
        }
        let status = cmd
            .status()
            .map_err(|e| format!("执行卸载脚本失败: {e}"))?;
        if is_temp {
            let _ = fs::remove_file(&script);
        }
        if status.success() {
            Ok(())
        } else {
            Err("卸载流程未完成".to_string())
        }
    }
}
