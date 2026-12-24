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
    "https://gh-proxy.org/",
    "https://hk.gh-proxy.com/",
    "https://cdn.gh-proxy.org/",
    "https://edgeone.gh-proxy.com/",
    "https://gh-proxy.com/",
    "",
];

#[cfg(unix)]
fn is_safe_root_script(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            ft.is_file() && !ft.is_symlink() && meta.uid() == 0 && (meta.mode() & 0o022) == 0
        }
        Err(_) => false,
    }
}

#[cfg(unix)]
fn is_safe_root_dir(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            ft.is_dir() && !ft.is_symlink() && meta.uid() == 0 && (meta.mode() & 0o022) == 0
        }
        Err(_) => false,
    }
}

#[cfg(unix)]
fn is_safe_elevated_cached_script(path: &Path) -> bool {
    is_safe_root_script(path) && path.parent().is_some_and(is_safe_root_dir)
}

#[cfg(unix)]
fn find_cached_install_script() -> Option<PathBuf> {
    let elevated = is_elevated_admin();
    // Elevated mode must only execute scripts from fixed, root-owned system directories.
    let mut candidates: Vec<PathBuf> = vec![
        PathBuf::from("/usr/local/lib/lanlink/install-linux.sh"),
        PathBuf::from("/usr/lib/lanlink-cli/install-linux.sh"),
    ];
    // Never load scripts from `$HOME` or `exe.parent()` when elevated (e.g. `sudo -E`)
    // to prevent local privilege escalation.
    if !elevated {
        if let Ok(h) = std::env::var("HOME") {
            if !h.trim().is_empty() {
                candidates.push(PathBuf::from(h).join(".local/lib/lanlink/install-linux.sh"));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(p) = exe.parent() {
                candidates.push(p.join("install-linux.sh"));
            }
        }
    }
    candidates.into_iter().find(|p| {
        if elevated {
            is_safe_elevated_cached_script(p)
        } else {
            fs::symlink_metadata(p)
                .map(|m| m.file_type().is_file() && !m.file_type().is_symlink())
                .unwrap_or(false)
        }
    })
}

#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVerParts {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<String>,
}

#[cfg(unix)]
fn parse_semver_numeric(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if raw.len() > 1 && raw.starts_with('0') {
        return None;
    }
    raw.parse::<u64>().ok()
}

#[cfg(unix)]
fn is_valid_semver_id(id: &str, strict_numeric_leading_zero: bool) -> bool {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return false;
    }
    if strict_numeric_leading_zero
        && id.bytes().all(|b| b.is_ascii_digit())
        && parse_semver_numeric(id).is_none()
    {
        return false;
    }
    true
}

#[cfg(unix)]
fn parse_semver(raw: &str) -> Option<SemVerParts> {
    let s = raw.trim();
    let body = s
        .strip_prefix('v')
        .or_else(|| s.strip_prefix('V'))
        .unwrap_or(s);
    let (core_pre, build_opt) = match body.split_once('+') {
        Some((c, b)) => (c, Some(b)),
        None => (body, None),
    };
    if let Some(build) = build_opt {
        if !build.split('.').all(|id| is_valid_semver_id(id, false)) {
            return None;
        }
    }
    let (core_str, pre_opt) = match core_pre.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (core_pre, None),
    };
    let mut nums = core_str.split('.');
    let major = parse_semver_numeric(nums.next()?)?;
    let minor = parse_semver_numeric(nums.next()?)?;
    let patch = parse_semver_numeric(nums.next()?)?;
    if nums.next().is_some() {
        return None;
    }
    let pre = match pre_opt {
        Some(p) => {
            let ids: Vec<&str> = p.split('.').collect();
            if !ids.iter().all(|id| is_valid_semver_id(id, true)) {
                return None;
            }
            ids.into_iter().map(str::to_string).collect()
        }
        None => Vec::new(),
    };
    Some(SemVerParts {
        major,
        minor,
        patch,
        pre,
    })
}

#[cfg(unix)]
fn cmp_prerelease(a: &[String], b: &[String]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater, // release > prerelease
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (x, y) in a.iter().zip(b.iter()) {
        if x == y {
            continue;
        }
        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(nx), Ok(ny)) => nx.cmp(&ny),
            (Ok(_), Err(_)) => Ordering::Less, // numeric identifiers < alphanumeric
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(unix)]
fn cmp_semver(a: &SemVerParts, b: &SemVerParts) -> std::cmp::Ordering {
    (a.major, a.minor, a.patch)
        .cmp(&(b.major, b.minor, b.patch))
        .then_with(|| cmp_prerelease(&a.pre, &b.pre))
}

#[cfg(unix)]
fn validate_tag_syntax(tag: &str) -> Result<(), String> {
    if tag.is_empty() {
        return Err("版本标签不能为空".to_string());
    }
    if tag.starts_with('-') {
        return Err("版本标签不能以 '-' 开头".to_string());
    }
    if tag.len() > 128
        || !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err("版本号包含非法字符或过长".to_string());
    }
    let body = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(tag);
    if body.starts_with('-') || parse_semver(tag).is_none() {
        return Err("版本标签不是有效的 SemVer（例如 v0.10.0）".to_string());
    }
    Ok(())
}

#[cfg(unix)]
fn compare_with_current_version(tag: &str) -> Result<std::cmp::Ordering, String> {
    let current_raw = env!("CARGO_PKG_VERSION");
    let target = parse_semver(tag)
        .ok_or_else(|| format!("目标版本标签 ({tag}) 不是有效的 SemVer 版本"))?;
    let current = parse_semver(current_raw)
        .ok_or_else(|| format!("当前程序版本 ({current_raw}) 不是有效的 SemVer 版本"))?;
    Ok(cmp_semver(&target, &current))
}

#[cfg(unix)]
fn ensure_not_downgrade(tag: &str) -> Result<(), String> {
    if compare_with_current_version(tag)? == std::cmp::Ordering::Less {
        return Err(format!(
            "检测到目标版本 ({tag}) 低于当前版本 (v{})，已拒绝降级！仅允许升级到更高版本或执行同版本修复",
            env!("CARGO_PKG_VERSION")
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn resolve_signed_release_tag(agent: &ureq::Agent, requested: Option<&str>) -> Result<String, String> {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        if raw.starts_with('-') {
            return Err("版本标签不能以 '-' 开头".to_string());
        }
        let tag = if let Some(rest) = raw.strip_prefix('v') {
            format!("v{rest}")
        } else if let Some(rest) = raw.strip_prefix('V') {
            format!("v{rest}")
        } else {
            format!("v{raw}")
        };
        validate_tag_syntax(&tag)?;
        ensure_not_downgrade(&tag)?;
        return Ok(tag);
    }

    let api_urls = [
        "https://api.github.com/repos/x1BF52/LanLink/releases?per_page=10",
        "https://api.github.com/repos/x1BF52/LanLink/releases/latest",
    ];
    let mut last_api_err: Option<String> = None;
    let mut saw_downgrade = false;
    for api in api_urls {
        let Ok(resp) = agent
            .get(api)
            .set("User-Agent", "LanLink-CLI")
            .set("Accept", "application/vnd.github+json")
            .call()
        else {
            last_api_err = Some(format!("请求 GitHub Releases API ({api}) 失败"));
            continue;
        };
        let Some(bytes) = read_http_bytes_bounded(resp, 1024 * 1024) else {
            last_api_err = Some(format!("GitHub API ({api}) 响应超过 1 MiB 或读取失败"));
            continue;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            last_api_err = Some(format!("GitHub API ({api}) 返回的 JSON 无效"));
            continue;
        };
        let items: Vec<&serde_json::Value> = if let Some(arr) = val.as_array() {
            arr.iter().collect()
        } else {
            vec![&val]
        };
        for rel in items {
            if rel.get("draft").and_then(|v| v.as_bool()) == Some(true)
                || rel.get("prerelease").and_then(|v| v.as_bool()) == Some(true)
            {
                continue;
            }
            let has_sig = rel
                .get("assets")
                .and_then(|v| v.as_array())
                .is_some_and(|assets| {
                    assets
                        .iter()
                        .any(|a| a.get("name").and_then(|n| n.as_str()) == Some("SHA256SUMS.sig"))
                });
            if !has_sig {
                continue;
            }
            if let Some(tag) = rel.get("tag_name").and_then(|t| t.as_str()) {
                let t = tag.trim();
                if validate_tag_syntax(t).is_err() {
                    continue;
                }
                if ensure_not_downgrade(t).is_err() {
                    saw_downgrade = true;
                    continue;
                }
                return Ok(t.to_string());
            }
        }
    }
    if saw_downgrade {
        return Err(format!(
            "GitHub 上带签名的最新版本低于当前版本 (v{})，已拒绝降级；请检查网络或使用 --version 指定更高版本",
            env!("CARGO_PKG_VERSION")
        ));
    }
    let detail = last_api_err.unwrap_or_else(|| "未找到带签名资产的正式 Release".to_string());
    Err(format!(
        "未能从 GitHub Release 获取带 Ed25519 签名的安装脚本版本（{detail}），请检查网络或使用 --version 指定版本"
    ))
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
fn is_valid_origin_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && matches!(port.parse::<u16>(), Ok(1..=u16::MAX))
}

/// Validates a strict HTTPS origin: `https://host[:port]` (optional single trailing `/`),
/// with no credentials, path, query, fragment, or ambiguous authority characters.
#[cfg(unix)]
fn is_valid_https_origin(raw: &str) -> bool {
    if raw.is_empty()
        || raw.len() > 2048
        || raw.trim() != raw
        || !raw.starts_with("https://")
        || raw.chars().any(|c| {
            !c.is_ascii()
                || c.is_control()
                || c.is_whitespace()
                || matches!(c, '@' | '?' | '#' | '\\' | '%' | '"' | '\'')
        })
    {
        return false;
    }
    let rest = &raw["https://".len()..];
    let (authority, suffix) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if !suffix.is_empty() && suffix != "/" {
        return false;
    }
    if authority.is_empty() {
        return false;
    }

    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(close) = bracketed.find(']') else {
            return false;
        };
        if bracketed[..close].parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        let after = &bracketed[close + 1..];
        return after.is_empty()
            || after
                .strip_prefix(':')
                .is_some_and(is_valid_origin_port);
    }

    if authority.matches(':').count() > 1 {
        return false;
    }
    let (host, port_opt) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if port_opt.is_some_and(|p| !is_valid_origin_port(p)) {
        return false;
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let domain = host.strip_suffix('.').unwrap_or(host);
    if domain.is_empty() || domain.len() > 253 || !domain.is_ascii() {
        return false;
    }
    for label in domain.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
    }
    if let Some(last) = domain.rsplit('.').next() {
        if last.bytes().all(|b| b.is_ascii_digit())
            || (last.len() > 2
                && last.as_bytes()[..2].eq_ignore_ascii_case(b"0x")
                && last.as_bytes()[2..].iter().all(|b| b.is_ascii_hexdigit()))
        {
            return false;
        }
    }
    true
}

#[cfg(unix)]
struct TempScriptGuard {
    dir: PathBuf,
    path: PathBuf,
}

#[cfg(unix)]
impl Drop for TempScriptGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(unix)]
fn write_verified_script_temp(body: &[u8]) -> Result<TempScriptGuard, String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

    let base = std::env::temp_dir();
    let euid = unsafe { libc::geteuid() };
    for _ in 0..8 {
        let dir = base.join(format!(".lanlink-update-{}", uuid::Uuid::new_v4()));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("创建私有临时目录失败: {e}")),
        }
        let script_path = dir.join("install-linux.sh");
        let setup: Result<(), String> = (|| {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("设置私有临时目录权限失败: {e}"))?;
            let dmeta = fs::symlink_metadata(&dir)
                .map_err(|e| format!("检查私有临时目录失败: {e}"))?;
            let dft = dmeta.file_type();
            if !dft.is_dir()
                || dft.is_symlink()
                || dmeta.uid() != euid
                || (dmeta.mode() & 0o777) != 0o700
            {
                return Err("私有临时目录属主、权限或非符号链接校验失败".to_string());
            }

            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&script_path)
                .map_err(|e| format!("创建临时更新脚本失败: {e}"))?;
            file.write_all(body)
                .map_err(|e| format!("写入临时更新脚本失败: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("同步临时更新脚本失败: {e}"))?;
            drop(file);

            let fmeta = fs::symlink_metadata(&script_path)
                .map_err(|e| format!("检查临时更新脚本失败: {e}"))?;
            let fft = fmeta.file_type();
            if !fft.is_file()
                || fft.is_symlink()
                || fmeta.uid() != euid
                || (fmeta.mode() & 0o077) != 0
            {
                return Err("临时更新脚本属主、权限或非符号链接校验失败".to_string());
            }
            Ok(())
        })();

        match setup {
            Ok(()) => {
                return Ok(TempScriptGuard {
                    dir,
                    path: script_path,
                });
            }
            Err(e) => {
                let _ = fs::remove_file(&script_path);
                let _ = fs::remove_dir(&dir);
                return Err(e);
            }
        }
    }
    Err("多次尝试创建私有临时目录均发生名称冲突".to_string())
}

#[cfg(unix)]
struct VerifiedInstallPlan {
    temp_script: TempScriptGuard,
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

    let mut prefixes: Vec<String> = Vec::new();
    if let Ok(mirror) = std::env::var("LANLINK_MIRROR") {
        let m = mirror.trim();
        if !m.is_empty() {
            if m != mirror || !is_valid_https_origin(m) {
                return Err(
                    "LANLINK_MIRROR 非法：必须是合法的 HTTPS origin（如 https://mirror.example.com），不允许路径、凭据、查询参数或非 HTTPS 协议"
                        .to_string(),
                );
            }
            prefixes.push(format!("{}/", m.trim_end_matches('/')));
        }
    }
    for p in RELEASE_MIRROR_PREFIXES {
        prefixes.push((*p).to_string());
    }

    let mut last_err: Option<String> = None;
    for prefix in &prefixes {
        let script_url = format!("{prefix}{script_canonical}");
        let Ok(resp) = agent.get(&script_url).set("User-Agent", "LanLink-CLI").call() else {
            last_err = Some(format!("从镜像 {script_url} 请求安装脚本失败"));
            continue;
        };
        let Some(body_bytes) = read_http_bytes_bounded(resp, 512 * 1024) else {
            last_err = Some(format!("镜像 {script_url} 返回的脚本体积异常"));
            continue;
        };
        let Ok(body_str) = std::str::from_utf8(&body_bytes) else {
            last_err = Some(format!("镜像 {script_url} 返回的内容非有效文本"));
            continue;
        };
        let valid_shebang =
            body_str.starts_with("#!/bin/sh") || body_str.starts_with("#!/usr/bin/env bash");
        if !valid_shebang || !body_str.contains("LanLink") {
            last_err = Some(format!("镜像 {script_url} 返回的内容非有效安装脚本"));
            continue;
        }
        let sha_hex = hex::encode(Sha256::digest(&body_bytes));

        // 1. Prefer unified SHA256SUMS + SHA256SUMS.sig (verifies BOTH install-linux.sh AND the
        //    architecture-matched CLI tarball against the embedded Ed25519 public key!)
        let sums_url = format!("{prefix}{sums_canonical}");
        let sums_sig_url = format!("{prefix}{sums_sig_canonical}");
        let mut verified = false;
        let mut expected_tarball_sha256: Option<String> = None;
        match (
            agent.get(&sums_url).set("User-Agent", "LanLink-CLI").call(),
            agent
                .get(&sums_sig_url)
                .set("User-Agent", "LanLink-CLI")
                .call(),
        ) {
            (Ok(m_resp), Ok(s_resp)) => {
                match (
                    read_http_bytes_bounded(m_resp, 256 * 1024),
                    read_http_bytes_bounded(s_resp, 4 * 1024),
                ) {
                    (Some(sums_bytes), Some(sig_bytes)) => match String::from_utf8(sig_bytes) {
                        Ok(sig_text) => {
                            match lanlink_core::updater::verify_sha256sums_manifest_for_tag(
                                &sums_bytes,
                                &sig_text,
                                "install-linux.sh",
                                Some(&tag),
                            ) {
                                Ok(expected_sha) if expected_sha == sha_hex => {
                                    let Some(tar_name) = current_linux_cli_tarball_name() else {
                                        return Err("当前 CPU 架构无官方签名 Linux CLI 安装包，已拒绝自动升级".to_string());
                                    };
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
                                            last_err = Some(format!(
                                                "官方签名清单中缺少当前架构安装包 {tar_name} 的校验条目: {e}"
                                            ));
                                        }
                                    }
                                }
                                Ok(_) => {
                                    last_err = Some(
                                        "安装脚本 SHA-256 与官方签名清单 SHA256SUMS 不一致（已拒绝执行）"
                                            .to_string(),
                                    );
                                }
                                Err(e) => {
                                    last_err = Some(format!(
                                        "SHA256SUMS 官方 Ed25519 签名校验失败（已拒绝执行）: {e}"
                                    ));
                                }
                            }
                        }
                        Err(_) => {
                            last_err =
                                Some("SHA256SUMS.sig 包含无效 UTF-8 内容".to_string());
                        }
                    },
                    _ => {
                        last_err = Some(format!(
                            "镜像 {sums_sig_url} 的 SHA256SUMS 或签名读取失败或超出大小上限"
                        ));
                    }
                }
            }
            _ => {
                last_err = Some(format!("未能从镜像下载官方 SHA256SUMS 清单 ({sums_url}) 或签名"));
            }
        }

        if !verified {
            continue;
        }

        let temp_script = write_verified_script_temp(&body_bytes)?;
        return Ok(VerifiedInstallPlan {
            temp_script,
            tag,
            expected_tarball_sha256,
        });
    }
    let detail = last_err.unwrap_or_else(|| "所有镜像均下载失败".to_string());
    Err(format!(
        "下载并验签在线安装/更新脚本失败: {detail}"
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
        // Defense-in-depth: re-check resolved tag before handing control to `sh`.
        ensure_not_downgrade(&plan.tag)?;
        if compare_with_current_version(&plan.tag)? == std::cmp::Ordering::Equal {
            pal.info(&format!(
                "目标版本 {} 与当前版本相同，将执行同版本修复重装。",
                plan.tag
            ));
        }
        let mut cmd = Command::new("sh");
        cmd.arg(&plan.temp_script.path)
            .arg("--update")
            .arg("--version")
            .arg(&plan.tag);
        if let Some(ref expected_sha) = plan.expected_tarball_sha256 {
            cmd.arg("--expected-sha256").arg(expected_sha);
        }
        let status = cmd
            .status()
            .map_err(|e| format!("执行更新脚本失败: {e}"))?;
        // `plan.temp_script` Drop guard removes the script and its private 0700 directory.
        if status.success() {
            Ok(())
        } else {
            Err("更新流程未完成，请查看上方输出信息".to_string())
        }
    }
}

#[cfg(unix)]
fn run_uninstall_script(script: &Path, keep_data: bool) -> Result<(), String> {
    let mut cmd = Command::new("sh");
    cmd.arg(script).arg("--uninstall");
    if keep_data {
        cmd.arg("--keep-data");
    }
    let status = cmd
        .status()
        .map_err(|e| format!("执行卸载脚本失败: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("卸载流程未完成".to_string())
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
        if let Some(cached) = find_cached_install_script() {
            return run_uninstall_script(&cached, keep_data);
        }
        pal.info("本地未找到可信卸载脚本缓存，正在拉取与当前版本匹配并已验签的卸载脚本...");
        let plan = fetch_install_script_to_temp(Some(env!("CARGO_PKG_VERSION")))?;
        // `plan` stays alive for the entire script execution; its guard cleans up on scope exit.
        run_uninstall_script(&plan.temp_script.path, keep_data)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_handles_prerelease_and_downgrade() {
        let release = parse_semver("v0.10.0").unwrap();
        let rc = parse_semver("0.10.0-rc.1").unwrap();
        let prev = parse_semver("0.9.9").unwrap();
        assert_eq!(cmp_semver(&release, &rc), std::cmp::Ordering::Greater);
        assert_eq!(cmp_semver(&rc, &prev), std::cmp::Ordering::Greater);
        assert!(parse_semver("01.0.0").is_none());
        assert!(validate_tag_syntax("-v0.10.0").is_err());
    }

    #[test]
    fn mirror_origin_validation_is_strict() {
        assert!(is_valid_https_origin("https://mirror.example.com"));
        assert!(is_valid_https_origin("https://mirror.example.com:8443/"));
        assert!(!is_valid_https_origin("http://mirror.example.com"));
        assert!(!is_valid_https_origin("https://user@mirror.example.com"));
        assert!(!is_valid_https_origin("https://mirror.example.com/path"));
        assert!(!is_valid_https_origin("https://mirror.example.com?x=1"));
        assert!(!is_valid_https_origin("https://mirror.example.com:99999"));
        assert!(!is_valid_https_origin("https://"));
    }
}
