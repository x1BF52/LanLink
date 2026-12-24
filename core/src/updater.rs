use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::{UpdateInfo, UpdateProgress};

const GITHUB_REPO: &str = "x1BF52/LanLink";
const GITHUB_API_LATEST: &str = "https://api.github.com/repos/x1BF52/LanLink/releases/latest";
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/x1BF52/LanLink/releases/download/";

/// Embedded Ed25519 public key used to cryptographically verify `LanLink.exe.sig`
/// regardless of which mirror or proxy delivered the binary.
pub const LANLINK_RELEASE_PUBLIC_KEY_B64: &str = "WqFhBkXfu11ct/wBtbbsUWn8yqPq74J2SrhkSvtOCuQ=";
const RELEASE_SIGN_DOMAIN: &[u8] = b"LanLink-Release-v1\n";
pub const RELAYS_SIGN_DOMAIN: &[u8] = b"LanLink-Relays-v1\n";

/// Verified public GitHub acceleration mirrors + direct GitHub for concurrent racing.
const DEFAULT_GH_DOWNLOAD_MIRRORS: &[(&str, &str)] = &[
    ("gh-proxy.org", "https://gh-proxy.org/"),
    ("hk.gh-proxy.com", "https://hk.gh-proxy.com/"),
    ("cdn.gh-proxy.org", "https://cdn.gh-proxy.org/"),
    ("edgeone.gh-proxy.com", "https://edgeone.gh-proxy.com/"),
    ("gh-proxy.com", "https://gh-proxy.com/"),
    ("GitHub 直连", ""),
];

const RACE_PROBE_BYTES: u64 = 64 * 1024;
const PARALLEL_WORKERS: usize = 4;
const MIN_PARALLEL_SIZE: u64 = 2 * 1024 * 1024;
const MAX_UPDATE_BYTES: u64 = 128 * 1024 * 1024;
const TARGET_CHUNK_SIZE: u64 = 3 * 1024 * 1024;
const SLOW_CIRCUIT_MIN_BPS: u64 = 45 * 1024;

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

fn is_disallowed_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o == [255, 255, 255, 255]
        || o[0] == 0
        // 100.64.0.0/10 (CGNAT / shared address space, commonly internal overlays)
        || (o[0] == 100 && (o[1] & 0xC0) == 0x40)
}

fn is_disallowed_ipv6(ip: std::net::Ipv6Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        || ip.is_multicast()
        || ip.to_ipv4().is_some_and(is_disallowed_ipv4)
}

fn is_safe_mirror_host(authority: &str) -> bool {
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(close) = bracketed.find(']') else {
            return false;
        };
        let rest = &bracketed[close + 1..];
        let port = if rest.is_empty() {
            None
        } else if let Some(p) = rest.strip_prefix(':') {
            Some(p)
        } else {
            return false;
        };
        (&bracketed[..close], port)
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };

    if let Some(p) = port {
        if p.is_empty()
            || !p.bytes().all(|b| b.is_ascii_digit())
            || !matches!(p.parse::<u16>(), Ok(1..=u16::MAX))
        {
            return false;
        }
    }

    if authority.starts_with('[') {
        return host
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| !is_disallowed_ipv6(ip));
    }
    if let Ok(v4) = host.parse::<std::net::Ipv4Addr>() {
        return !is_disallowed_ipv4(v4);
    }

    // Domain name: ASCII LDH labels only, no localhost/internal suffixes, and reject
    // numeric last labels that WHATWG URL parsers coerce into IPv4 (e.g. `127.1`, `2130706433`).
    let domain = host.strip_suffix('.').unwrap_or(host);
    if domain.is_empty() || domain.len() > 253 || !domain.is_ascii() {
        return false;
    }
    let lower = domain.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
    {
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

fn normalize_mirror_prefix(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.trim() != raw
        || !raw.starts_with("https://")
        || raw.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '@' | '?' | '#' | '\\' | '\u{2018}' | '\u{2019}')
        })
    {
        return None;
    }
    let rest = &raw["https://".len()..];
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if !is_safe_mirror_host(authority) {
        return None;
    }
    let path_part = &rest[authority_end..];
    if path_part.contains("..") {
        return None;
    }
    let normalized = if path_part.is_empty() {
        format!("https://{authority}/")
    } else if path_part.ends_with('/') {
        format!("https://{authority}{path_part}")
    } else {
        format!("https://{authority}{path_part}/")
    };
    Some(normalized)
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

/// Parse a specific asset's SHA-256 hex digest from a GNU `SHA256SUMS` manifest
/// (`"<64hex>  <filename>"` or `"<64hex> *<filename>"`).
pub fn parse_sha256sums_entry(manifest: &str, filename: &str) -> Option<String> {
    let want = filename.trim();
    if want.is_empty() {
        return None;
    }
    let mut matched: Option<String> = None;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash_raw = parts.next()?.trim();
        let file_raw = match parts.next() {
            Some(rest) => rest.trim(),
            None => continue,
        };
        if hash_raw.len() != 64 || !hash_raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let name = file_raw.strip_prefix('*').unwrap_or(file_raw);
        let name = name.strip_prefix("./").unwrap_or(name);
        if name == want {
            // Duplicate target entries are ambiguous (even if hashes agree) -> reject fail-closed.
            if matched.is_some() {
                return None;
            }
            matched = Some(hash_raw.to_ascii_lowercase());
        }
    }
    matched
}

/// Parse a signed release-tag header (`# lanlink-release-tag: v0.9.4`) from `SHA256SUMS`.
/// Exactly one well-formed header must exist; zero, duplicate, or malformed headers return `None`.
pub fn parse_sha256sums_release_tag(manifest: &str) -> Option<String> {
    let mut found: Option<String> = None;
    let mut count = 0usize;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("# lanlink-release-tag:") {
            count += 1;
            let tag = rest.trim();
            if !tag.is_empty()
                && !tag
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | '\''))
            {
                found = Some(tag.to_string());
            } else {
                return None;
            }
        }
    }
    if count == 1 {
        found
    } else {
        None
    }
}

/// Verify an Ed25519 signature over raw `SHA256SUMS` manifest bytes, optionally enforce that a
/// signed `# lanlink-release-tag:` header matches `expected_tag` (blocking cross-version replay),
/// and return the attested SHA-256 hex digest for `filename`.
pub fn verify_sha256sums_manifest_with_key_for_tag(
    manifest_bytes: &[u8],
    sig_text: &str,
    filename: &str,
    expected_tag: Option<&str>,
    pubkey_b64: &str,
) -> Result<String, String> {
    let manifest_sha = hex::encode(Sha256::digest(manifest_bytes));
    verify_release_signature_with_key(&manifest_sha, sig_text, pubkey_b64)?;
    let manifest_str =
        std::str::from_utf8(manifest_bytes).map_err(|_| "SHA256SUMS 文件编码无效".to_string())?;
    if let Some(want_tag) = expected_tag.map(str::trim).filter(|s| !s.is_empty()) {
        match parse_sha256sums_release_tag(manifest_str) {
            Some(signed_tag) if signed_tag == want_tag => {}
            Some(signed_tag) => {
                return Err(format!(
                    "SHA256SUMS 签名版本标签 ({signed_tag}) 与目标版本 ({want_tag}) 不一致（疑似跨版本回放）"
                ));
            }
            None => {
                return Err(format!(
                    "SHA256SUMS 清单缺少签名版本标签（预期 {want_tag}），已拒绝以防跨版本回放"
                ));
            }
        }
    }
    parse_sha256sums_entry(manifest_str, filename)
        .ok_or_else(|| format!("SHA256SUMS 清单中未找到 {filename} 的校验条目"))
}

pub fn verify_sha256sums_manifest_with_key(
    manifest_bytes: &[u8],
    sig_text: &str,
    filename: &str,
    pubkey_b64: &str,
) -> Result<String, String> {
    verify_sha256sums_manifest_with_key_for_tag(manifest_bytes, sig_text, filename, None, pubkey_b64)
}

pub fn verify_sha256sums_manifest_for_tag(
    manifest_bytes: &[u8],
    sig_text: &str,
    filename: &str,
    expected_tag: Option<&str>,
) -> Result<String, String> {
    verify_sha256sums_manifest_with_key_for_tag(
        manifest_bytes,
        sig_text,
        filename,
        expected_tag,
        LANLINK_RELEASE_PUBLIC_KEY_B64,
    )
}

pub fn verify_sha256sums_manifest(
    manifest_bytes: &[u8],
    sig_text: &str,
    filename: &str,
) -> Result<String, String> {
    verify_sha256sums_manifest_for_tag(manifest_bytes, sig_text, filename, None)
}

/// Parse a `v1:<base64_64bytes>` Ed25519 signature text into raw 64-byte signature.
pub fn parse_release_signature(raw: &str) -> Option<Signature> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return None;
    }
    let b64 = trimmed.strip_prefix("v1:").unwrap_or(trimmed).trim();
    let bytes = B64.decode(b64).ok()?;
    let arr: [u8; 64] = bytes.try_into().ok()?;
    Some(Signature::from_bytes(&arr))
}

/// Verify a domain-separated Ed25519 signature over `domain || sha256_hex_lowercase`.
pub fn verify_domain_signature_with_key(
    domain: &[u8],
    sha256_hex: &str,
    sig_text: &str,
    pubkey_b64: &str,
) -> Result<(), String> {
    let pub_bytes = B64
        .decode(pubkey_b64.trim())
        .map_err(|e| format!("内置公钥解码失败: {e}"))?;
    let pub_arr: [u8; 32] = pub_bytes
        .try_into()
        .map_err(|_| "内置公钥长度错误".to_string())?;
    let verifying =
        VerifyingKey::from_bytes(&pub_arr).map_err(|e| format!("内置公钥无效: {e}"))?;
    let sig = parse_release_signature(sig_text).ok_or_else(|| "签名文件格式无效".to_string())?;
    let normalized_hex = sha256_hex.trim().to_ascii_lowercase();
    let mut payload = Vec::with_capacity(domain.len() + normalized_hex.len());
    payload.extend_from_slice(domain);
    payload.extend_from_slice(normalized_hex.as_bytes());
    verifying
        .verify(&payload, &sig)
        .map_err(|_| "Ed25519 官方数字签名校验不通过（文件可能已被篡改）".to_string())
}

/// Verify an Ed25519 release signature against the embedded `LANLINK_RELEASE_PUBLIC_KEY_B64`
/// (or a custom key in tests) over `b"LanLink-Release-v1\n" || sha256_hex_lowercase`.
pub fn verify_release_signature_with_key(
    sha256_hex: &str,
    sig_text: &str,
    pubkey_b64: &str,
) -> Result<(), String> {
    verify_domain_signature_with_key(RELEASE_SIGN_DOMAIN, sha256_hex, sig_text, pubkey_b64)
}

pub fn verify_release_signature(sha256_hex: &str, sig_text: &str) -> Result<(), String> {
    verify_release_signature_with_key(sha256_hex, sig_text, LANLINK_RELEASE_PUBLIC_KEY_B64)
}

/// Verify an Ed25519 signature for official `relays.json` over `b"LanLink-Relays-v1\n" || sha256_hex_lowercase`.
pub fn verify_relays_signature_with_key(
    relays_bytes: &[u8],
    sig_text: &str,
    pubkey_b64: &str,
) -> Result<(), String> {
    let sha_hex = hex::encode(Sha256::digest(relays_bytes));
    verify_domain_signature_with_key(RELAYS_SIGN_DOMAIN, &sha_hex, sig_text, pubkey_b64)
}

pub fn verify_relays_signature(relays_bytes: &[u8], sig_text: &str) -> Result<(), String> {
    verify_relays_signature_with_key(relays_bytes, sig_text, LANLINK_RELEASE_PUBLIC_KEY_B64)
}

fn is_pinned_release_url(url: &str) -> bool {
    url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
        && !url.contains("..")
        && !url.contains(['%', '?', '#', '\\'])
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Strictly require a release URL to live under the exact `/releases/download/{tag}/`
/// path of the currently announced release tag (blocks cross-tag downgrade links).
fn is_pinned_release_url_for_tag(url: &str, tag: &str) -> bool {
    if tag.is_empty()
        || tag.contains('/')
        || tag.contains("..")
        || tag.contains(['%', '?', '#', '\\'])
        || tag.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let prefix = format!("{ALLOWED_DOWNLOAD_PREFIX}{tag}/");
    is_pinned_release_url(url) && url.starts_with(&prefix) && url.len() > prefix.len()
}

fn validate_update_release_urls(
    download_url: &str,
    sig_url: Option<&str>,
    sha256_url: Option<&str>,
    latest_version: &str,
) -> Result<String, String> {
    let dl = download_url.trim();
    let tag = dl
        .strip_prefix(ALLOWED_DOWNLOAD_PREFIX)
        .and_then(|rest| rest.split_once('/'))
        .map(|(tag, _)| tag)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| {
            "更新下载地址未通过安全校验（仅允许官方 GitHub Release 路径）".to_string()
        })?;
    if !is_pinned_release_url_for_tag(dl, tag) {
        return Err("更新下载地址未通过安全校验（仅允许官方 GitHub Release 路径）".into());
    }
    let url_version = tag.trim_start_matches(['v', 'V']);
    let announced_version = latest_version.trim().trim_start_matches(['v', 'V']);
    if !announced_version.is_empty() && url_version != announced_version {
        return Err("更新下载地址与目标版本不一致，已拒绝跨版本降级链接".into());
    }
    if let Some(sig) = sig_url.map(str::trim).filter(|s| !s.is_empty()) {
        if !is_pinned_release_url_for_tag(sig, tag) {
            return Err("更新签名地址与下载地址不属于同一 Release 版本路径，已拒绝".into());
        }
    }
    if let Some(sha_u) = sha256_url.map(str::trim).filter(|s| !s.is_empty()) {
        if !is_pinned_release_url_for_tag(sha_u, tag) {
            return Err("校验和地址与下载地址不属于同一 Release 版本路径，已拒绝".into());
        }
    }
    Ok(tag.to_string())
}

fn parse_content_range_bounds(header: &str) -> Option<(u64, u64, u64)> {
    // e.g. "bytes 0-262143/29850123"
    let trimmed = header.trim();
    let (unit, rest) = trimmed.split_once(char::is_whitespace)?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range_part, total_part) = rest.trim().split_once('/')?;
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    let end = end_s.trim().parse::<u64>().ok()?;
    let total = total_part.trim().parse::<u64>().ok()?;
    if start > end || end >= total {
        return None;
    }
    Some((start, end, total))
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, _, total) = parse_content_range_bounds(header)?;
    (1024 * 1024..=MAX_UPDATE_BYTES)
        .contains(&total)
        .then_some(total)
}

/// Remove stale `.part`, `.chunk.*`, old `apply-update*.ps1`, and outdated `LanLink-v*.exe` files
/// from `<data_dir>/updates/` so repeated updates never accumulate hundreds of megabytes.
pub fn cleanup_old_updates(data_dir: &Path, keep_file_names: &[&str]) {
    let updates_dir = data_dir.join("updates");
    let Ok(entries) = fs::read_dir(&updates_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if keep_file_names.iter().any(|k| k.eq_ignore_ascii_case(name)) {
            continue;
        }
        let age_secs = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|m| now.duration_since(m).ok())
            .map(|d| d.as_secs())
            .unwrap_or(u64::MAX);

        let lower = name.to_ascii_lowercase();
        let is_stale_temp =
            (lower.ends_with(".part") || lower.contains(".chunk.") || lower.ends_with(".ps1"))
                && age_secs >= 120;
        let is_old_installer =
            lower.starts_with("lanlink-v") && lower.ends_with(".exe") && age_secs >= 60;
        if is_stale_temp || is_old_installer {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Query latest LanLink GitHub Release:
/// prefers official GitHub API first (short 3.5s timeout), automatically falling back
/// to verified China mirrors when direct GitHub access is blocked or slow.
pub async fn check_for_update(custom_mirror: Option<String>) -> Result<UpdateInfo, String> {
    tokio::task::spawn_blocking(move || check_for_update_blocking(custom_mirror.as_deref()))
        .await
        .map_err(|e| format!("检查更新任务异常: {e}"))?
}

fn build_update_info_from_release(
    rel: GhReleaseApi,
    label: String,
    current: &str,
) -> Option<UpdateInfo> {
    let tag = rel.tag_name.trim().to_string();
    if tag.is_empty()
        || !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    let latest = tag.trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(current, &latest);

    let target_asset = if cfg!(target_os = "android") {
        "LanLink-android-arm64.apk"
    } else if cfg!(target_os = "linux") {
        if cfg!(target_arch = "aarch64") {
            "LanLink-cli-linux-arm64.tar.gz"
        } else {
            "LanLink-linux-x64.tar.gz"
        }
    } else {
        "LanLink.exe"
    };
    let canonical_asset_url =
        format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{target_asset}");
    let exe_asset = rel
        .assets
        .iter()
        .find(|a| a.name == target_asset);
    let download_url = exe_asset
        .map(|a| a.browser_download_url.clone())
        .filter(|u| is_pinned_release_url_for_tag(u, &tag))
        .unwrap_or(canonical_asset_url);

    // Only trust API-inline digest when it came directly from official GitHub API!
    // Never allow a third-party mirror's JSON response to self-attest a SHA-256 hash.
    let sha256 = if label == "GitHub 官方" {
        exe_asset
            .and_then(|a| a.digest.as_deref())
            .and_then(parse_sha256_hex)
    } else {
        None
    };
    let legacy_sha_name = format!("{target_asset}.sha256");
    let sha256_url = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS"))
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(&legacy_sha_name))
        })
        .map(|a| a.browser_download_url.clone())
        .filter(|u| is_pinned_release_url_for_tag(u, &tag))
        .or_else(|| {
            Some(format!(
                "https://github.com/{GITHUB_REPO}/releases/download/{tag}/SHA256SUMS"
            ))
        });
    let sig_url = if cfg!(any(target_os = "android", target_os = "linux")) {
        None
    } else {
        rel.assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.sig"))
            .map(|a| a.browser_download_url.clone())
            .filter(|u| is_pinned_release_url_for_tag(u, &tag))
            .or_else(|| {
                Some(format!(
                    "https://github.com/{GITHUB_REPO}/releases/download/{tag}/SHA256SUMS.sig"
                ))
            })
    };

    let release_url = rel
        .html_url
        .filter(|s| s.starts_with(&format!("https://github.com/{GITHUB_REPO}/")))
        .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"));

    Some(UpdateInfo {
        current_version: current.to_string(),
        latest_version: latest,
        has_update,
        release_notes: rel.body.trim().chars().take(1500).collect(),
        download_url,
        release_url,
        asset_name: target_asset.to_string(),
        sha256,
        sha256_url,
        sig_url,
        published_at: rel.published_at,
        checked_via: label,
    })
}

fn check_for_update_blocking(custom_mirror: Option<&str>) -> Result<UpdateInfo, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let ua = format!("LanLink/{current}");

    let mut endpoints: Vec<(String, String, bool)> = Vec::new();
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        endpoints.push((
            "自定义镜像".to_string(),
            format!("{prefix}{GITHUB_API_LATEST}"),
            false,
        ));
    }
    endpoints.push(("GitHub 官方".to_string(), GITHUB_API_LATEST.to_string(), true));
    for &(label, prefix) in DEFAULT_GH_DOWNLOAD_MIRRORS {
        if !prefix.is_empty() {
            endpoints.push((
                label.to_string(),
                format!("{prefix}{GITHUB_API_LATEST}"),
                false,
            ));
        }
    }

    let total = endpoints.len();
    let (tx, rx) = std::sync::mpsc::channel::<(bool, Result<UpdateInfo, String>)>();
    for (label, url, is_official) in endpoints {
        let ua_i = ua.clone();
        let cur_i = current.clone();
        let tx_i = tx.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .redirects(0)
                .timeout_connect(Duration::from_millis(3000))
                .timeout(Duration::from_secs(5))
                .build();
            let res = (|| -> Result<UpdateInfo, String> {
                let resp = agent
                    .get(&url)
                    .set("User-Agent", &ua_i)
                    .set("Accept", "application/json")
                    .call()
                    .map_err(|e| format!("{label}: {e}"))?;
                if resp.status() != 200 {
                    return Err(format!("{label}: HTTP 状态码异常 ({})", resp.status()));
                }
                let bytes = read_bounded_response_bytes(resp, 512 * 1024)
                    .ok_or_else(|| format!("{label}: 读取响应失败"))?;
                let rel = serde_json::from_slice::<GhReleaseApi>(&bytes)
                    .map_err(|_| format!("{label}: 响应非有效 Release JSON"))?;
                build_update_info_from_release(rel, label.clone(), &cur_i)
                    .ok_or_else(|| format!("{label}: Release 标签格式无效"))
            })();
            let _ = tx_i.send((is_official, res));
        });
    }
    drop(tx);

    // Concurrently race official GitHub API + domestic mirrors:
    // return immediately on official response; if mirrors respond first, keep the HIGHEST
    // valid semver within a 350ms grace window so a stale cached mirror cannot mask a newer release.
    let race_start = Instant::now();
    let max_budget = Duration::from_secs(6);
    let mut best_mirror_ok: Option<(Instant, UpdateInfo)> = None;
    let mut last_err = String::from("所有更新源均连接超时");
    let mut received = 0usize;

    while received < total {
        let hard_rem = max_budget.saturating_sub(race_start.elapsed());
        if hard_rem.is_zero() {
            break;
        }
        let wait = if let Some((won_at, _)) = &best_mirror_ok {
            let grace = Duration::from_millis(350).saturating_sub(won_at.elapsed());
            if grace.is_zero() {
                break;
            }
            hard_rem.min(grace)
        } else {
            hard_rem
        };
        match rx.recv_timeout(wait) {
            Ok((is_official, Ok(info))) => {
                received += 1;
                if is_official {
                    return Ok(info);
                }
                match &mut best_mirror_ok {
                    None => {
                        best_mirror_ok = Some((Instant::now(), info));
                    }
                    Some((_, best)) => {
                        if is_newer_version(&best.latest_version, &info.latest_version) {
                            *best = info;
                        }
                    }
                }
            }
            Ok((_, Err(e))) => {
                received += 1;
                last_err = e;
            }
            Err(_) => break,
        }
    }

    if let Some((_, info)) = best_mirror_ok {
        return Ok(info);
    }
    Err(format!("检查更新失败（{last_err}）"))
}

#[derive(Debug, Clone)]
enum VerifiedReleaseTrust {
    /// Unified `SHA256SUMS` + `SHA256SUMS.sig` verified with embedded Ed25519 public key and bound to release tag.
    SignedManifest { expected_sha256: String },
}

fn read_bounded_response_bytes(resp: ureq::Response, max_bytes: u64) -> Option<Vec<u8>> {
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

fn build_mirror_prefixes(custom_mirror: Option<&str>) -> Vec<String> {
    let mut prefixes: Vec<String> = Vec::new();
    prefixes.push(String::new());
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        prefixes.push(prefix);
    }
    for &(_, prefix) in DEFAULT_GH_DOWNLOAD_MIRRORS {
        if !prefix.is_empty() {
            prefixes.push(prefix.to_string());
        }
    }
    prefixes
}

#[derive(Debug, Clone)]
enum ReleaseTrustFetch {
    Verified(VerifiedReleaseTrust),
    VerificationFailed(String),
    Unavailable,
}

/// Concurrently race all mirrors (plus direct GitHub) to fetch and cryptographically verify
/// `SHA256SUMS` + `SHA256SUMS.sig` (tag-bound) against the hardcoded Ed25519 public key.
/// Returns immediately on the first verified response (~0.8s) instead of blocking serially
/// on direct GitHub or dead mirrors.
fn fetch_release_trust(
    sig_url: &str,
    expected_tag: &str,
    asset_name: &str,
    custom_mirror: Option<&str>,
    ua: &str,
) -> ReleaseTrustFetch {
    if !is_pinned_release_url_for_tag(sig_url, expected_tag) {
        return ReleaseTrustFetch::VerificationFailed(
            "签名地址未通过目标版本路径校验".to_string(),
        );
    }
    let Some(manifest_canonical) = sig_url.strip_suffix(".sig") else {
        return ReleaseTrustFetch::VerificationFailed("签名地址格式无效".to_string());
    };
    if !manifest_canonical.ends_with("/SHA256SUMS") {
        return ReleaseTrustFetch::VerificationFailed(
            "仅接受统一签名清单 SHA256SUMS.sig".to_string(),
        );
    }
    let prefixes = build_mirror_prefixes(custom_mirror);
    let total = prefixes.len();
    let (tx, rx) = std::sync::mpsc::channel::<ReleaseTrustFetch>();

    for prefix in prefixes {
        let manifest_url = format!("{prefix}{manifest_canonical}");
        let sig_fetch_url = format!("{prefix}{sig_url}");
        let tag_owned = expected_tag.to_string();
        let asset_owned = asset_name.to_string();
        let ua_owned = ua.to_string();
        let tx_i = tx.clone();

        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .redirects(5)
                .timeout_connect(Duration::from_millis(2500))
                .timeout(Duration::from_millis(4500))
                .build();
            let outcome = (|| -> ReleaseTrustFetch {
                let Ok(m_resp) = agent.get(&manifest_url).set("User-Agent", &ua_owned).call()
                else {
                    return ReleaseTrustFetch::Unavailable;
                };
                if m_resp.status() != 200 {
                    return ReleaseTrustFetch::Unavailable;
                }
                let Some(manifest_bytes) = read_bounded_response_bytes(m_resp, 256 * 1024) else {
                    return ReleaseTrustFetch::Unavailable;
                };
                let Ok(s_resp) = agent.get(&sig_fetch_url).set("User-Agent", &ua_owned).call()
                else {
                    return ReleaseTrustFetch::Unavailable;
                };
                if s_resp.status() != 200 {
                    return ReleaseTrustFetch::Unavailable;
                }
                let Some(sig_bytes) = read_bounded_response_bytes(s_resp, 4 * 1024) else {
                    return ReleaseTrustFetch::Unavailable;
                };
                let Ok(sig_text) = String::from_utf8(sig_bytes) else {
                    return ReleaseTrustFetch::Unavailable;
                };
                match verify_sha256sums_manifest_for_tag(
                    &manifest_bytes,
                    &sig_text,
                    &asset_owned,
                    Some(&tag_owned),
                ) {
                    Ok(expected_sha256) => {
                        ReleaseTrustFetch::Verified(VerifiedReleaseTrust::SignedManifest {
                            expected_sha256,
                        })
                    }
                    Err(e) => ReleaseTrustFetch::VerificationFailed(e),
                }
            })();
            let _ = tx_i.send(outcome);
        });
    }
    drop(tx);

    let race_start = Instant::now();
    let max_budget = Duration::from_millis(6500);
    let mut last_verify_err: Option<String> = None;
    let mut received = 0usize;

    while received < total {
        let rem = max_budget.saturating_sub(race_start.elapsed());
        if rem.is_zero() {
            break;
        }
        match rx.recv_timeout(rem) {
            Ok(ReleaseTrustFetch::Verified(trust)) => {
                return ReleaseTrustFetch::Verified(trust);
            }
            Ok(ReleaseTrustFetch::VerificationFailed(e)) => {
                received += 1;
                last_verify_err = Some(e);
            }
            Ok(ReleaseTrustFetch::Unavailable) => {
                received += 1;
            }
            Err(_) => break,
        }
    }

    match last_verify_err {
        Some(e) => ReleaseTrustFetch::VerificationFailed(e),
        None => ReleaseTrustFetch::Unavailable,
    }
}

#[derive(Debug, Clone)]
struct MirrorCandidate {
    label: String,
    url: String,
    is_official_direct: bool,
    probe_bps: u64,
    supports_range: bool,
    total_bytes: Option<u64>,
}

/// Concurrently probe all candidate mirrors with a 256 KB Range request to measure real throughput
/// and Range support on the user's current ISP/proxy setup (~1.5-3.5s wall-clock).
fn race_download_mirrors(
    download_url: &str,
    custom_mirror: Option<&str>,
    ua: &str,
) -> Vec<MirrorCandidate> {
    let mut raw_candidates: Vec<(String, String, bool)> = Vec::new();
    if let Some(prefix) = custom_mirror.and_then(normalize_mirror_prefix) {
        raw_candidates.push((
            "自定义镜像".to_string(),
            format!("{prefix}{download_url}"),
            false,
        ));
    }
    for &(label, prefix) in DEFAULT_GH_DOWNLOAD_MIRRORS {
        raw_candidates.push((
            label.to_string(),
            format!("{prefix}{download_url}"),
            prefix.is_empty(),
        ));
    }

    let (tx, rx) = std::sync::mpsc::channel::<(usize, MirrorCandidate)>();
    let total_candidates = raw_candidates.len();
    let fallback_list: Vec<MirrorCandidate> = raw_candidates
        .iter()
        .map(|(label, url, is_official_direct)| MirrorCandidate {
            label: label.clone(),
            url: url.clone(),
            is_official_direct: *is_official_direct,
            probe_bps: 0,
            supports_range: false,
            total_bytes: None,
        })
        .collect();

    for (idx, (label, url, is_official_direct)) in raw_candidates.into_iter().enumerate() {
        let ua_owned = ua.to_string();
        let tx_i = tx.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .redirects(5)
                .timeout_connect(Duration::from_millis(1800))
                .timeout_read(Duration::from_millis(2000))
                .build();
            let start = Instant::now();
            let resp = match agent
                .get(&url)
                .set("User-Agent", &ua_owned)
                .set("Range", &format!("bytes=0-{}", RACE_PROBE_BYTES - 1))
                .call()
            {
                Ok(r) => r,
                Err(_) => {
                    let _ = tx_i.send((
                        idx,
                        MirrorCandidate {
                            label,
                            url,
                            is_official_direct,
                            probe_bps: 0,
                            supports_range: false,
                            total_bytes: None,
                        },
                    ));
                    return;
                }
            };
            let status = resp.status();
            if status != 200 && status != 206 {
                let _ = tx_i.send((
                    idx,
                    MirrorCandidate {
                        label,
                        url,
                        is_official_direct,
                        probe_bps: 0,
                        supports_range: false,
                        total_bytes: None,
                    },
                ));
                return;
            }
            let content_range = resp.header("Content-Range").map(str::to_string);
            let content_len = resp
                .header("Content-Length")
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|&n| (1024 * 1024..=MAX_UPDATE_BYTES).contains(&n));
            if status == 206 {
                let range_ok = content_range
                    .as_deref()
                    .and_then(parse_content_range_bounds)
                    .is_some_and(|(s, e, total)| {
                        s == 0
                            && e >= RACE_PROBE_BYTES - 1
                            && (1024 * 1024..=MAX_UPDATE_BYTES).contains(&total)
                    });
                if !range_ok {
                    let _ = tx_i.send((
                        idx,
                        MirrorCandidate {
                            label,
                            url,
                            is_official_direct,
                            probe_bps: 0,
                            supports_range: false,
                            total_bytes: None,
                        },
                    ));
                    return;
                }
            }
            let total_bytes = content_range
                .as_deref()
                .and_then(parse_content_range_total)
                .or(if status == 200 { content_len } else { None });
            let supports_range = status == 206 && total_bytes.is_some();

            let mut reader = resp.into_reader();
            let mut header = [0u8; 2];
            if reader.read_exact(&mut header).is_err() || &header != b"MZ" {
                let _ = tx_i.send((
                    idx,
                    MirrorCandidate {
                        label,
                        url,
                        is_official_direct,
                        probe_bps: 0,
                        supports_range: false,
                        total_bytes: None,
                    },
                ));
                return;
            }
            let mut total_read: u64 = 2;
            let mut buf = [0u8; 32 * 1024];
            while total_read < RACE_PROBE_BYTES && start.elapsed() < Duration::from_millis(2200) {
                let want = ((RACE_PROBE_BYTES - total_read) as usize).min(buf.len());
                match reader.read(&mut buf[..want]) {
                    Ok(0) => break,
                    Ok(n) => total_read += n as u64,
                    Err(_) => break,
                }
            }
            let elapsed_secs = start.elapsed().as_secs_f64().max(0.02);
            let probe_bps = if total_read >= 16 * 1024 {
                (total_read as f64 / elapsed_secs) as u64
            } else {
                0
            };
            let _ = tx_i.send((
                idx,
                MirrorCandidate {
                    label,
                    url,
                    is_official_direct,
                    probe_bps,
                    supports_range,
                    total_bytes,
                },
            ));
        });
    }
    drop(tx);

    // Early-cutoff collector: start downloading as soon as 2 live Range mirrors respond
    // (or 300ms after the first live Range mirror arrives, capped at 2.0s max) instead of
    // blocking 7+ seconds on a single dead/blocked mirror like direct GitHub.
    let race_start = Instant::now();
    let max_budget = Duration::from_millis(2000);
    let mut results: Vec<Option<MirrorCandidate>> = vec![None; total_candidates];
    let mut received = 0usize;
    let mut live_range_count = 0usize;
    let mut first_live_at: Option<Instant> = None;

    while received < total_candidates {
        let hard_rem = max_budget.saturating_sub(race_start.elapsed());
        if hard_rem.is_zero() {
            break;
        }
        let wait = if let Some(t_first) = first_live_at {
            let grace = Duration::from_millis(300).saturating_sub(t_first.elapsed());
            if grace.is_zero() {
                break;
            }
            hard_rem.min(grace)
        } else {
            hard_rem
        };
        match rx.recv_timeout(wait) {
            Ok((idx, cand)) => {
                received += 1;
                if cand.supports_range && cand.probe_bps > 0 {
                    live_range_count += 1;
                    first_live_at.get_or_insert_with(Instant::now);
                }
                results[idx] = Some(cand);
                if live_range_count >= 2 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let mut ranked: Vec<MirrorCandidate> = results
        .into_iter()
        .zip(fallback_list)
        .map(|(probed, fb)| probed.unwrap_or(fb))
        .collect();
    // Sort fastest verified mirrors first; unprobed mirrors stay at the end as fallback
    ranked.sort_by_key(|m| std::cmp::Reverse(m.probe_bps));
    ranked
}

type ProgressEmitter<'a> = &'a (dyn Fn(u64, Option<u64>, &str, &str, Option<u64>) + Send + Sync);

#[derive(Debug, Clone)]
struct ChunkJob {
    index: usize,
    start: u64,
    end: u64,
    mirror_attempt: usize,
}

/// Smoothed download throughput estimator that avoids fake 10+ MB/s spikes caused by
/// initial OS/proxy TCP receive-buffer bursts across parallel workers.
struct DownloadSpeedMeter {
    started_at: Instant,
    first_byte_at: Option<Instant>,
    window: VecDeque<(Instant, u64)>,
    smoothed_bps: Option<f64>,
}

impl DownloadSpeedMeter {
    fn new(now: Instant) -> Self {
        let mut window = VecDeque::with_capacity(32);
        window.push_back((now, 0));
        Self {
            started_at: now,
            first_byte_at: None,
            window,
            smoothed_bps: None,
        }
    }

    fn sample(&mut self, now: Instant, bytes: u64) -> Option<u64> {
        if bytes == 0 {
            return None;
        }
        let first_at = *self.first_byte_at.get_or_insert(now);
        self.window.push_back((now, bytes));
        while self.window.len() > 2
            && now.duration_since(self.window[0].0) > Duration::from_secs(3)
        {
            self.window.pop_front();
        }
        let since_first = now.duration_since(first_at).as_secs_f64();
        if since_first < 0.55 {
            return None;
        }
        let (t0, b0) = self.window[0];
        let win_dt = now.duration_since(t0).as_secs_f64().max(0.55);
        let win_bps = bytes.saturating_sub(b0) as f64 / win_dt;
        let total_dt = now.duration_since(self.started_at).as_secs_f64().max(0.55);
        let overall_bps = bytes as f64 / total_dt;

        // During the initial 2.5s warmup, clamp transient buffer-drain bursts to at most 1.35x
        // overall average throughput so proxy/CDN prefetch buffers cannot fabricate 10+ MB/s spikes.
        let raw_bps = if since_first < 2.5 {
            win_bps.min(overall_bps * 1.35)
        } else {
            win_bps
        };

        let smoothed = match self.smoothed_bps {
            None => raw_bps,
            Some(prev) => prev * 0.72 + raw_bps * 0.28,
        };
        self.smoothed_bps = Some(smoothed);
        Some(smoothed.round().max(0.0) as u64)
    }
}

/// Download file in parallel using 4 workers over Range-capable mirrors with per-chunk slow-speed
/// circuit breaker and automatic mirror failover.
fn download_parallel_range(
    updates_dir: &Path,
    part_path: &Path,
    total_bytes: u64,
    range_mirrors: &[MirrorCandidate],
    ua: &str,
    emit: ProgressEmitter<'_>,
) -> Result<(u64, String, String, bool), String> {
    let run_id = uuid::Uuid::new_v4().simple().to_string();
    let num_chunks = total_bytes.div_ceil(TARGET_CHUNK_SIZE).clamp(4, 12) as usize;
    let chunk_size = total_bytes.div_ceil(num_chunks as u64);

    let mut initial_jobs = VecDeque::with_capacity(num_chunks);
    let mut chunk_paths = Vec::with_capacity(num_chunks);
    for i in 0..num_chunks {
        let start = i as u64 * chunk_size;
        if start >= total_bytes {
            break;
        }
        let end = ((i as u64 + 1) * chunk_size).min(total_bytes) - 1;
        chunk_paths.push(updates_dir.join(format!(".chunk-{run_id}-{i}.part")));
        initial_jobs.push_back(ChunkJob {
            index: i,
            start,
            end,
            mirror_attempt: 0,
        });
    }

    let primary_label = range_mirrors[0].label.clone();
    let queue = Arc::new(Mutex::new(initial_jobs));
    let downloaded_global = Arc::new(AtomicU64::new(0));
    let abort_flag = Arc::new(AtomicBool::new(false));
    let all_official = Arc::new(AtomicBool::new(true));
    let last_err = Arc::new(Mutex::new(String::new()));
    let active_label = Arc::new(Mutex::new(primary_label.clone()));

    let worker_count = PARALLEL_WORKERS.min(chunk_paths.len());
    let ua_arc = Arc::new(ua.to_string());
    let mirrors_arc = Arc::new(range_mirrors.to_vec());
    let chunk_paths_arc = Arc::new(chunk_paths.clone());

    let speed_done = Arc::new(AtomicBool::new(false));

    let dl_result: Result<(), String> = std::thread::scope(|s| {
        // Periodic progress + real-time sliding-window speed emitter
        let dl_for_emit = Arc::clone(&downloaded_global);
        let done_for_emit = Arc::clone(&speed_done);
        let label_for_emit = Arc::clone(&active_label);
        let emitter = s.spawn(move || {
            let mut meter = DownloadSpeedMeter::new(Instant::now());
            let mut max_emitted: u64 = 0;
            while !done_for_emit.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(120));
                if done_for_emit.load(Ordering::Relaxed) {
                    break;
                }
                let now = Instant::now();
                let raw_cur = dl_for_emit.load(Ordering::Relaxed).min(total_bytes);
                let speed = meter.sample(now, raw_cur);
                // Keep UI progress bar monotonic even if a single chunk rolls back on mirror retry
                max_emitted = max_emitted.max(raw_cur);
                let lbl = label_for_emit
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| primary_label.clone());
                emit(max_emitted, Some(total_bytes), &lbl, "downloading", speed);
            }
        });

        let mut workers = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let q = Arc::clone(&queue);
            let dl_counter = Arc::clone(&downloaded_global);
            let abort = Arc::clone(&abort_flag);
            let err_slot = Arc::clone(&last_err);
            let mirrors = Arc::clone(&mirrors_arc);
            let paths = Arc::clone(&chunk_paths_arc);
            let ua_s = Arc::clone(&ua_arc);
            let off_flag = Arc::clone(&all_official);
            let lbl_slot = Arc::clone(&active_label);

            workers.push(s.spawn(move || {
                let agent = ureq::AgentBuilder::new()
                    .redirects(5)
                    .timeout_connect(Duration::from_secs(6))
                    .timeout_read(Duration::from_secs(12))
                    .build();

                loop {
                    if abort.load(Ordering::Relaxed) {
                        return;
                    }
                    let job = {
                        let Ok(mut guard) = q.lock() else {
                            return;
                        };
                        guard.pop_front()
                    };
                    let Some(job) = job else {
                        return;
                    };

                    let expected_chunk_len = job.end - job.start + 1;
                    let mirror_idx = job.mirror_attempt % mirrors.len();
                    let mirror = &mirrors[mirror_idx];
                    if !mirror.is_official_direct {
                        off_flag.store(false, Ordering::Relaxed);
                    }
                    if let Ok(mut g) = lbl_slot.lock() {
                        *g = mirror.label.clone();
                    }

                    let chunk_path = &paths[job.index];
                    let _ = fs::remove_file(chunk_path);
                    let mut chunk_written: u64 = 0;

                    let attempt_res: Result<(), String> = (|| {
                        let resp = agent
                            .get(&mirror.url)
                            .set("User-Agent", &ua_s)
                            .set("Range", &format!("bytes={}-{}", job.start, job.end))
                            .call()
                            .map_err(|e| format!("{}: {e}", mirror.label))?;
                        if resp.status() != 206 {
                            return Err(format!("{}: 未返回 206 分片响应", mirror.label));
                        }
                        let content_range = resp.header("Content-Range").ok_or_else(|| {
                            format!("{}: 206 响应缺少 Content-Range", mirror.label)
                        })?;
                        let bounds = parse_content_range_bounds(content_range).ok_or_else(|| {
                            format!("{}: Content-Range 格式无效 ({content_range})", mirror.label)
                        })?;
                        if bounds.0 != job.start || bounds.1 != job.end || bounds.2 != total_bytes {
                            return Err(format!(
                                "{}: Content-Range 与请求不匹配 ({}-{} != {}-{})",
                                mirror.label, bounds.0, bounds.1, job.start, job.end
                            ));
                        }
                        let mut reader = resp.into_reader();
                        reject_part_file_path(chunk_path)?;
                        let mut file = OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(chunk_path)
                            .map_err(|e| format!("创建分片文件失败: {e}"))?;
                        let mut buf = [0u8; 64 * 1024];
                        let chunk_started = Instant::now();
                        let mut win_start = Instant::now();
                        let mut win_bytes: u64 = 0;

                        while chunk_written < expected_chunk_len {
                            if abort.load(Ordering::Relaxed) {
                                return Err("已中止".to_string());
                            }
                            let remain = (expected_chunk_len - chunk_written) as usize;
                            let want = remain.min(buf.len());
                            let n = reader
                                .read(&mut buf[..want])
                                .map_err(|e| format!("{}: 读取分片超时/中断 ({e})", mirror.label))?;
                            if n == 0 {
                                break;
                            }
                            file.write_all(&buf[..n])
                                .map_err(|e| format!("写入分片失败: {e}"))?;
                            let n64 = n as u64;
                            chunk_written += n64;
                            win_bytes += n64;
                            dl_counter.fetch_add(n64, Ordering::Relaxed);

                            // Slow-speed circuit breaker: if sustained < 45 KB/s for 6s, switch mirror
                            if chunk_started.elapsed() >= Duration::from_secs(2)
                                && win_start.elapsed() >= Duration::from_secs(6)
                            {
                                let bps =
                                    (win_bytes as f64 / win_start.elapsed().as_secs_f64()) as u64;
                                if bps < SLOW_CIRCUIT_MIN_BPS && mirrors.len() > 1 {
                                    return Err(format!(
                                        "{}: 分片速度过慢 ({} KB/s)，熔断切换镜像",
                                        mirror.label,
                                        bps / 1024
                                    ));
                                }
                                win_start = Instant::now();
                                win_bytes = 0;
                            }
                        }

                        if chunk_written != expected_chunk_len {
                            return Err(format!(
                                "{}: 分片不完整 ({chunk_written}/{expected_chunk_len})",
                                mirror.label
                            ));
                        }
                        Ok(())
                    })();

                    if let Err(e) = attempt_res {
                        // Roll back bytes from failed chunk attempt so progress stays accurate
                        let mut cur = dl_counter.load(Ordering::Relaxed);
                        while let Err(next) = dl_counter.compare_exchange_weak(
                            cur,
                            cur.saturating_sub(chunk_written),
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        ) {
                            cur = next;
                        }
                        let _ = fs::remove_file(chunk_path);
                        let max_retries = (mirrors.len() * 2).max(3);
                        if job.mirror_attempt + 1 < max_retries && !abort.load(Ordering::Relaxed) {
                            if let Ok(mut guard) = q.lock() {
                                guard.push_back(ChunkJob {
                                    mirror_attempt: job.mirror_attempt + 1,
                                    ..job
                                });
                            }
                        } else {
                            if let Ok(mut g) = err_slot.lock() {
                                if g.is_empty() {
                                    *g = e;
                                }
                            }
                            abort.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                }
            }));
        }

        for w in workers {
            let _ = w.join();
        }
        speed_done.store(true, Ordering::Relaxed);
        let _ = emitter.join();

        if abort_flag.load(Ordering::Relaxed) {
            let msg = last_err
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| "分片并发下载失败".to_string());
            Err(msg)
        } else {
            Ok(())
        }
    });

    if let Err(e) = dl_result {
        for p in &chunk_paths {
            let _ = fs::remove_file(p);
        }
        return Err(e);
    }

    // Assemble chunks sequentially into `part_path` while hashing SHA-256
    let final_label = active_label
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| range_mirrors[0].label.clone());
    emit(total_bytes, Some(total_bytes), &final_label, "verifying", None);

    let assemble_res: Result<(u64, String), String> = (|| {
        let mut out = File::create(part_path).map_err(|e| format!("创建组装文件失败: {e}"))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut assembled: u64 = 0;
        let mut checked_mz = false;
        let mut mz_prefix = [0u8; 2];
        let mut mz_prefix_len = 0usize;

        for p in &chunk_paths {
            let mut cf = File::open(p).map_err(|e| format!("读取分片失败: {e}"))?;
            loop {
                let n = cf.read(&mut buf).map_err(|e| format!("读取分片错误: {e}"))?;
                if n == 0 {
                    break;
                }
                if !checked_mz && mz_prefix_len < 2 {
                    let take = (2 - mz_prefix_len).min(n);
                    mz_prefix[mz_prefix_len..mz_prefix_len + take]
                        .copy_from_slice(&buf[..take]);
                    mz_prefix_len += take;
                    if mz_prefix_len == 2 {
                        if &mz_prefix != b"MZ" {
                            return Err(
                                "组装文件头校验失败（非有效 Windows 可执行文件）".to_string()
                            );
                        }
                        checked_mz = true;
                    }
                }
                out.write_all(&buf[..n])
                    .map_err(|e| format!("写入组装文件失败: {e}"))?;
                hasher.update(&buf[..n]);
                assembled = assembled.saturating_add(n as u64);
            }
        }
        out.sync_all().map_err(|e| format!("同步落盘失败: {e}"))?;
        if assembled != total_bytes {
            return Err(format!("文件总大小不匹配 ({assembled}/{total_bytes})"));
        }
        Ok((assembled, hex::encode(hasher.finalize())))
    })();

    for p in &chunk_paths {
        let _ = fs::remove_file(p);
    }

    let (bytes, sha_hex) = assemble_res?;
    Ok((
        bytes,
        sha_hex,
        format!("{final_label} ({worker_count}线程)"),
        all_official.load(Ordering::Relaxed),
    ))
}

pub type UpdateProgressCallback = Arc<dyn Fn(UpdateProgress) + Send + Sync>;

fn reject_part_file_path(path: &Path) -> Result<(), String> {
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
                    "拒绝写入符号链接或重解析点临时文件: {}",
                    path.display()
                ))
            } else {
                Ok(())
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("检查临时文件属性失败 ({}): {e}", path.display())),
    }
}

#[cfg(not(target_os = "android"))]
static UPDATE_DOWNLOAD_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

#[cfg(not(target_os = "android"))]
struct UpdateInFlightGuard;

#[cfg(not(target_os = "android"))]
impl Drop for UpdateInFlightGuard {
    fn drop(&mut self) {
        UPDATE_DOWNLOAD_IN_FLIGHT.store(false, Ordering::Release);
    }
}

#[cfg(not(target_os = "android"))]
fn acquire_update_in_flight() -> Result<UpdateInFlightGuard, String> {
    UPDATE_DOWNLOAD_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map(|_| UpdateInFlightGuard)
        .map_err(|_| "已有更新下载/安装任务正在执行，请等待其完成后再试".to_string())
}

/// Download the latest single-file `LanLink.exe` via concurrent mirror racing + 4-thread Range
/// chunking, verify Windows PE header, file size, and embedded-key Ed25519 signature, and
/// (on Windows portable SFX launches) schedule automatic replacement + relaunch cleanly.
#[allow(clippy::too_many_arguments)]
pub async fn download_and_apply_update(
    data_dir: PathBuf,
    info: UpdateInfo,
    custom_mirror: Option<String>,
    launcher_exe_override: Option<PathBuf>,
    parent_gui_pid: Option<u32>,
    relaunch_headless: bool,
    relaunch_port: Option<u16>,
    relaunch_easytier_dir: Option<PathBuf>,
    on_progress: Option<UpdateProgressCallback>,
) -> Result<ApplyUpdateResponse, String> {
    tokio::task::spawn_blocking(move || {
        download_and_apply_blocking(
            &data_dir,
            &info,
            custom_mirror.as_deref(),
            launcher_exe_override.as_deref(),
            parent_gui_pid,
            relaunch_headless,
            relaunch_port,
            relaunch_easytier_dir.as_deref(),
            on_progress.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("下载更新任务异常: {e}"))?
}

#[cfg(target_os = "android")]
#[allow(clippy::too_many_arguments)]
fn download_and_apply_blocking(
    _data_dir: &Path,
    _info: &UpdateInfo,
    _custom_mirror: Option<&str>,
    _launcher_exe_override: Option<&Path>,
    _parent_gui_pid: Option<u32>,
    _relaunch_headless: bool,
    _relaunch_port: Option<u16>,
    _relaunch_easytier_dir: Option<&Path>,
    _on_progress: Option<&(dyn Fn(UpdateProgress) + Send + Sync)>,
) -> Result<ApplyUpdateResponse, String> {
    Ok(ApplyUpdateResponse {
        ok: true,
        will_restart: false,
        downloaded_path: String::new(),
        mirror_used: String::new(),
        message: "Android 版请在浏览器中下载新版 APK 安装".to_string(),
    })
}

#[cfg(not(target_os = "android"))]
#[allow(clippy::too_many_arguments)]
fn download_and_apply_blocking(
    data_dir: &Path,
    info: &UpdateInfo,
    custom_mirror: Option<&str>,
    launcher_exe_override: Option<&Path>,
    parent_gui_pid: Option<u32>,
    relaunch_headless: bool,
    relaunch_port: Option<u16>,
    relaunch_easytier_dir: Option<&Path>,
    on_progress: Option<&(dyn Fn(UpdateProgress) + Send + Sync)>,
) -> Result<ApplyUpdateResponse, String> {
    if cfg!(target_os = "linux") {
        return Err(
            "Linux 桌面版请通过浏览器下载最新 .deb / .tar.gz 安装包升级；Linux CLI 请运行 `lanlink upgrade`"
                .to_string(),
        );
    }
    let _in_flight_guard = acquire_update_in_flight()?;
    #[cfg(not(windows))]
    let _ = (relaunch_headless, relaunch_port, relaunch_easytier_dir);
    let emit = |downloaded_bytes: u64,
                total_bytes: Option<u64>,
                mirror: &str,
                stage: &str,
                speed_bps: Option<u64>| {
        if let Some(cb) = on_progress {
            cb(UpdateProgress {
                downloaded_bytes,
                total_bytes,
                mirror: mirror.to_string(),
                stage: stage.to_string(),
                speed_bps,
            });
        }
    };
    #[cfg(windows)]
    if info.asset_name != "LanLink.exe" {
        return Err(format!(
            "更新资产名称非法（预期 LanLink.exe，实际 {}）",
            info.asset_name
        ));
    }
    #[cfg(not(windows))]
    if info.asset_name.is_empty()
        || info.asset_name.contains(['/', '\\', '%', '?', '#'])
        || info.asset_name.contains("..")
        || info
            .asset_name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("更新资产名称包含非法字符".to_string());
    }
    let expected_tag = validate_update_release_urls(
        &info.download_url,
        info.sig_url.as_deref(),
        info.sha256_url.as_deref(),
        &info.latest_version,
    )?;
    let expected_download_suffix = format!("/{expected_tag}/{}", info.asset_name);
    let expected_relative = format!("{expected_tag}/{}", info.asset_name);
    if info.download_url != info.download_url.trim()
        || !info.download_url.ends_with(&expected_download_suffix)
        || info.download_url.strip_prefix(ALLOWED_DOWNLOAD_PREFIX)
            != Some(expected_relative.as_str())
    {
        return Err(format!(
            "更新下载地址末尾与版本标签/资产名不匹配（预期后缀 {expected_download_suffix}），已拒绝"
        ));
    }
    if !is_newer_version(env!("CARGO_PKG_VERSION"), &info.latest_version) {
        return Err(format!(
            "目标版本 v{} 不高于当前版本 v{}，已拒绝降级安装",
            info.latest_version,
            env!("CARGO_PKG_VERSION")
        ));
    }

    let updates_dir = data_dir.join("updates");
    fs::create_dir_all(&updates_dir).map_err(|e| format!("创建更新目录失败: {e}"))?;

    let safe_ver: String = info
        .latest_version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let final_name = format!("LanLink-v{safe_ver}.exe");
    let current_name = format!("LanLink-v{}.exe", env!("CARGO_PKG_VERSION"));
    cleanup_old_updates(data_dir, &[final_name.as_str(), current_name.as_str()]);

    let final_path = updates_dir.join(&final_name);
    let part_path = updates_dir.join(format!(
        "LanLink-v{safe_ver}.{}.part",
        uuid::Uuid::new_v4().simple()
    ));

    let ua = format!("LanLink/{}", env!("CARGO_PKG_VERSION"));

    // 1. Run Ed25519 signature fetch and mirror racing IN PARALLEL so startup latency is < 1s.
    emit(0, None, "正在优选最快镜像...", "racing", None);
    let dl_url_trimmed = info.download_url.trim().to_string();
    let sig_url_opt = info.sig_url.clone();
    let asset_name_for_verify = info.asset_name.clone();
    let custom_mirror_owned = custom_mirror.map(str::to_string);
    let (release_trust_res, ranked) = std::thread::scope(|s| {
        let ua_ref = &ua;
        let cm_ref = custom_mirror_owned.as_deref();
        let asset_ref = asset_name_for_verify.as_str();
        let tag_ref = expected_tag.as_str();
        let sig_handle = s.spawn(move || match sig_url_opt.as_deref() {
            Some(u) => fetch_release_trust(u, tag_ref, asset_ref, cm_ref, ua_ref),
            None => ReleaseTrustFetch::Unavailable,
        });
        let race_handle = s.spawn(move || race_download_mirrors(&dl_url_trimmed, cm_ref, ua_ref));
        let trust = sig_handle.join().unwrap_or(ReleaseTrustFetch::Unavailable);
        let mirrors = race_handle.join().unwrap_or_default();
        (trust, mirrors)
    });

    // Hard fail-closed policy: require a valid Ed25519-signed, tag-bound SHA256SUMS manifest
    // on ALL channels (including direct GitHub) — never downgrade to an unsigned SHA-256 fallback.
    let release_trust = match release_trust_res {
        ReleaseTrustFetch::Verified(trust) => trust,
        ReleaseTrustFetch::VerificationFailed(e) => {
            return Err(format!(
                "官方 Ed25519 签名清单校验失败，已拒绝自动安装（{e}）"
            ));
        }
        ReleaseTrustFetch::Unavailable => {
            return Err(
                "未能获取官方 Ed25519 签名清单 SHA256SUMS.sig，已拒绝自动安装以防篡改（可稍后重试或前往 GitHub Release 手动下载）"
                    .to_string(),
            );
        }
    };

    // Secondary cross-check when GitHub API already provided a release asset digest.
    let official_sha256: Option<String> = if info.checked_via == "GitHub 官方" {
        info.sha256.as_deref().and_then(parse_sha256_hex)
    } else {
        None
    };

    let verify_and_commit = |actual_sha: &str,
                             _is_official_direct: bool,
                             label: &str|
     -> Result<&'static str, String> {
        match &release_trust {
            VerifiedReleaseTrust::SignedManifest { expected_sha256 } => {
                if actual_sha != expected_sha256 {
                    return Err(format!(
                        "{label}: 安装包 SHA-256 与官方 Ed25519 签名清单不一致，已拒绝"
                    ));
                }
            }
        }
        if let Some(ref exp_sha) = official_sha256 {
            if actual_sha != *exp_sha {
                return Err(format!("{label}: 官方 SHA-256 与签名摘要不一致，已拒绝"));
            }
        }
        Ok("（Ed25519 官方数字签名校验通过）")
    };

    let commit_part_to_final =
        |part: &Path, dst: &Path, expected_sha: &str, label: &str| -> Result<(), String> {
            if fs::rename(part, dst).is_err() {
                // Copy fallback stages to a sibling temp file, re-hashes it, and atomically replaces
                // `dst` so a failed copy or hash mismatch NEVER clobbers an existing valid installer.
                let staged = dst.with_extension(format!(
                    "commit.{}.tmp",
                    uuid::Uuid::new_v4().simple()
                ));
                if let Err(e) = fs::copy(part, &staged) {
                    let _ = fs::remove_file(&staged);
                    let _ = fs::remove_file(part);
                    return Err(format!("{label}: 落盘失败 ({e})"));
                }
                let _ = fs::remove_file(part);
                let mut f = fs::File::open(&staged).map_err(|e| {
                    let _ = fs::remove_file(&staged);
                    format!("{label}: 落盘后复核打开失败 ({e})")
                })?;
                let mut hasher = Sha256::new();
                let mut buf = [0u8; 64 * 1024];
                loop {
                    let n = f.read(&mut buf).map_err(|e| {
                        let _ = fs::remove_file(&staged);
                        format!("{label}: 落盘后复核读取失败 ({e})")
                    })?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                }
                drop(f);
                let copied_sha = hex::encode(hasher.finalize());
                if copied_sha != expected_sha {
                    let _ = fs::remove_file(&staged);
                    return Err(format!(
                        "{label}: 落盘后 SHA-256 复核不一致（预期 {}，实际 {}），已拒绝",
                        &expected_sha[..12.min(expected_sha.len())],
                        &copied_sha[..12.min(copied_sha.len())]
                    ));
                }
                if let Err(e) = fs::rename(&staged, dst) {
                    let _ = fs::remove_file(&staged);
                    return Err(format!("{label}: 替换最终安装包失败 ({e})"));
                }
            }
            Ok(())
        };

    let mut used_mirror = String::new();
    let mut verify_tag = "";
    let mut verified_sha256 = String::new();
    let mut last_err = String::from("所有下载镜像均失败");

    // 3. Prefer 4-thread Range chunked download when verified Range mirrors responded
    //    (and either Ed25519 signature is available OR only GitHub direct is used).
    let range_mirrors: Vec<MirrorCandidate> = ranked
        .iter()
        .filter(|m| {
            m.supports_range
                && m.probe_bps > 0
                && m.total_bytes.is_some_and(|n| n >= MIN_PARALLEL_SIZE)
        })
        .cloned()
        .collect();

    if !range_mirrors.is_empty() {
        if let Some(total_bytes) = range_mirrors[0].total_bytes {
            match download_parallel_range(
                &updates_dir,
                &part_path,
                total_bytes,
                &range_mirrors,
                &ua,
                &emit,
            ) {
                Ok((_, actual_sha, label, all_official)) => {
                    match verify_and_commit(&actual_sha, all_official, &label) {
                        Ok(tag) => match commit_part_to_final(
                            &part_path,
                            &final_path,
                            &actual_sha,
                            &label,
                        ) {
                            Ok(()) => {
                                used_mirror = label;
                                verify_tag = tag;
                                verified_sha256 = actual_sha.clone();
                            }
                            Err(e) => last_err = e,
                        },
                        Err(e) => {
                            let _ = fs::remove_file(&part_path);
                            last_err = e;
                        }
                    }
                }
                Err(e) => {
                    let _ = fs::remove_file(&part_path);
                    last_err = e;
                }
            }
        }
    }

    // 4. Fallback: single-stream sequential download across ranked mirrors with slow-speed circuit breaker
    if used_mirror.is_empty() {
        let agent = ureq::AgentBuilder::new()
            .redirects(5)
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(20))
            .build();

        let candidate_count = ranked.len();
        for (idx, cand) in ranked.into_iter().enumerate() {
            let _ = fs::remove_file(&part_path);
            emit(0, cand.total_bytes, &cand.label, "connecting", None);
            let resp = match agent.get(&cand.url).set("User-Agent", &ua).call() {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("{}: {e}", cand.label);
                    continue;
                }
            };
            if resp.status() != 200 {
                last_err = format!("{}: 下载响应状态码非 200 ({})", cand.label, resp.status());
                continue;
            }

            let expected_len = resp
                .header("Content-Length")
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|&n| (1024 * 1024..=MAX_UPDATE_BYTES).contains(&n))
                .or(cand.total_bytes);
            emit(0, expected_len, &cand.label, "downloading", None);

            let mut reader = resp.into_reader();
            let mut header = [0u8; 2];
            if reader.read_exact(&mut header).is_err() || &header != b"MZ" {
                last_err = format!(
                    "{}: 返回内容不是有效的 Windows 可执行文件（可能镜像限流）",
                    cand.label
                );
                continue;
            }

            let has_more_mirrors = idx + 1 < candidate_count;
            let write_res = (|| -> Result<(u64, String), String> {
                reject_part_file_path(&part_path)?;
                let mut f = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&part_path)
                    .map_err(|e| format!("创建临时文件失败: {e}"))?;
                let mut hasher = Sha256::new();
                f.write_all(&header)
                    .map_err(|e| format!("写入失败: {e}"))?;
                hasher.update(header);
                let mut total: u64 = 2;
                let started = Instant::now();
                let mut meter = DownloadSpeedMeter::new(started);
                let mut last_emit = Instant::now();
                let mut slow_win_t = Instant::now();
                let mut slow_win_b: u64 = 0;
                let mut buf = [0u8; 64 * 1024];
                loop {
                    let n = reader
                        .read(&mut buf)
                        .map_err(|e| format!("读取中断: {e}"))?;
                    if n == 0 {
                        break;
                    }
                    f.write_all(&buf[..n])
                        .map_err(|e| format!("写入失败: {e}"))?;
                    hasher.update(&buf[..n]);
                    let n64 = n as u64;
                    total = total.saturating_add(n64);
                    if total > MAX_UPDATE_BYTES {
                        return Err(format!(
                            "安装包体积超过安全上限 ({} MB)，已中止下载",
                            MAX_UPDATE_BYTES / (1024 * 1024)
                        ));
                    }
                    slow_win_b = slow_win_b.saturating_add(n64);

                    if last_emit.elapsed() >= Duration::from_millis(120) {
                        let cur_speed = meter.sample(Instant::now(), total);
                        emit(total, expected_len, &cand.label, "downloading", cur_speed);
                        last_emit = Instant::now();
                    }
                    if has_more_mirrors
                        && started.elapsed() >= Duration::from_secs(3)
                        && slow_win_t.elapsed() >= Duration::from_secs(6)
                    {
                        let bps =
                            (slow_win_b as f64 / slow_win_t.elapsed().as_secs_f64()) as u64;
                        if bps < SLOW_CIRCUIT_MIN_BPS {
                            return Err(format!(
                                "下载速度过慢 ({} KB/s)，已熔断切换下一个镜像",
                                bps / 1024
                            ));
                        }
                        slow_win_t = Instant::now();
                        slow_win_b = 0;
                    }
                }
                emit(total, expected_len.or(Some(total)), &cand.label, "verifying", None);
                f.sync_all().map_err(|e| format!("同步落盘失败: {e}"))?;
                Ok((total, hex::encode(hasher.finalize())))
            })();

            match write_res {
                Ok((total_bytes, _)) if expected_len.is_some_and(|exp| total_bytes != exp) => {
                    let _ = fs::remove_file(&part_path);
                    last_err = format!(
                        "{}: 下载不完整 ({total_bytes} / {} 字节)，已切换下一镜像",
                        cand.label,
                        expected_len.unwrap_or(0)
                    );
                }
                Ok((total_bytes, _)) if total_bytes < 1024 * 1024 => {
                    let _ = fs::remove_file(&part_path);
                    last_err = format!("{}: 下载文件过小 ({total_bytes} 字节)，已跳过", cand.label);
                }
                Ok((_, actual_sha)) => {
                    match verify_and_commit(&actual_sha, cand.is_official_direct, &cand.label) {
                        Ok(tag) => match commit_part_to_final(
                            &part_path,
                            &final_path,
                            &actual_sha,
                            &cand.label,
                        ) {
                            Ok(()) => {
                                used_mirror = cand.label;
                                verify_tag = tag;
                                verified_sha256 = actual_sha.clone();
                                break;
                            }
                            Err(e) => last_err = e,
                        },
                        Err(e) => {
                            let _ = fs::remove_file(&part_path);
                            last_err = e;
                        }
                    }
                }
                Err(e) => {
                    let _ = fs::remove_file(&part_path);
                    last_err = format!("{}: {e}", cand.label);
                }
            }
        }
    }

    if used_mirror.is_empty() || !final_path.is_file() {
        return Err(format!(
            "自动下载新版失败（{last_err}），可改用浏览器打开 Release 页面下载"
        ));
    }

    // Final cleanup pass so only the new version remains in updates/
    cleanup_old_updates(data_dir, &[final_name.as_str()]);

    #[cfg(windows)]
    {
        use std::fs::OpenOptions;
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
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
            match build_apply_update_powershell_script(
                &verified_sha256,
                &final_path,
                &target_exe,
                parent_gui_pid.unwrap_or(0),
                relaunch_headless,
                relaunch_port,
                Some(data_dir),
                relaunch_easytier_dir,
            ) {
                Ok(script) => {
                    let script_path = updates_dir.join(format!(
                        "apply-update-{}.ps1",
                        uuid::Uuid::new_v4().simple()
                    ));
                    // Write with UTF-8 BOM so Windows PowerShell 5.1 decodes Chinese paths reliably!
                    let wrote_script = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&script_path)
                        .and_then(|mut f| {
                            f.write_all(script.as_bytes())?;
                            f.sync_all()
                        })
                        .is_ok();
                    let ps_exe = {
                        use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
                        let mut buf = [0u16; 512];
                        let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), 512) } as usize;
                        let sys_root = if len > 0 && len < buf.len() {
                            String::from_utf16_lossy(&buf[..len])
                        } else {
                            r"C:\Windows".to_string()
                        };
                        PathBuf::from(sys_root)
                            .join("System32")
                            .join("WindowsPowerShell")
                            .join("v1.0")
                            .join("powershell.exe")
                    };
                    if wrote_script
                        && Command::new(&ps_exe)
                            .args([
                                "-NoProfile",
                                "-NonInteractive",
                                "-WindowStyle",
                                "Hidden",
                                "-ExecutionPolicy",
                                "Bypass",
                                "-File",
                            ])
                            .arg(&script_path)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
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
                    let _ = fs::remove_file(&script_path);
                }
                Err(e) => {
                    tracing::warn!("跳过 PowerShell 自更新脚本（路径未通过安全校验）: {e}");
                }
            }
        }

        // Portable ZIP launch or read-only folder: launch downloaded single-file EXE directly
        let mut relaunch_cmd = Command::new(&final_path);
        relaunch_cmd.arg("--after-update");
        if relaunch_headless {
            relaunch_cmd.arg("--headless").arg("--autostart");
            if let Some(p) = relaunch_port.filter(|&p| p != 0 && p != 17890) {
                relaunch_cmd.arg("--port").arg(p.to_string());
            }
            relaunch_cmd.arg("--data-dir").arg(data_dir);
            if let Some(et_dir) = relaunch_easytier_dir {
                relaunch_cmd.arg("--easytier-dir").arg(et_dir);
            }
        }
        match relaunch_cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(_) => {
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
            Err(e) => {
                let message = format!(
                    "已通过 {used_mirror} 下载新版{verify_tag}至 {}，但自动启动失败 ({e})，请手动双击运行新版。",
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
    }

    #[cfg(not(windows))]
    {
        let _ = (launcher_exe_override, parent_gui_pid, &verified_sha256);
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

#[cfg(any(windows, test))]
fn is_power_shell_delim_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}'
        )
}

#[cfg(any(windows, test))]
fn validated_ps_string(raw: &str, label: &str) -> Result<String, String> {
    if raw.is_empty() || raw.chars().any(is_power_shell_delim_char) {
        return Err(format!("{label} 为空或包含换行/控制字符/PowerShell 弯单引号"));
    }
    // Escape ASCII single quotes by doubling inside a PowerShell single-quoted literal.
    Ok(format!("'{}'", raw.replace('\'', "''")))
}

#[cfg(any(windows, test))]
fn validated_ps_path(path: &Path, label: &str) -> Result<String, String> {
    let raw = path
        .to_str()
        .ok_or_else(|| format!("{label} 不是有效 UTF-8 路径"))?;
    validated_ps_string(raw, label)
}

/// Quote a single Win32 command-line argument per `CommandLineToArgvW` rules so that
/// PowerShell `Start-Process -ArgumentList` (which space-joins array elements without
/// adding quotes) cannot split paths containing spaces into multiple arguments.
#[cfg(any(windows, test))]
fn win32_quote_arg(arg: &str) -> String {
    let needs_quotes =
        arg.is_empty() || arg.ends_with('\\') || arg.chars().any(|c| c.is_whitespace() || c == '"');
    if !needs_quotes {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
            continue;
        }
        if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                out.push('\\');
            }
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
        }
        backslashes = 0;
        out.push(ch);
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

#[cfg(any(windows, test))]
fn ps_argument_list_literal(arg: &str) -> Result<String, String> {
    let win32_arg = win32_quote_arg(arg);
    validated_ps_string(&win32_arg, "启动参数")
}

#[cfg(any(windows, test))]
#[allow(clippy::too_many_arguments)]
fn build_apply_update_powershell_script(
    verified_sha256: &str,
    src: &Path,
    target_exe: &Path,
    gui_pid: u32,
    relaunch_headless: bool,
    relaunch_port: Option<u16>,
    relaunch_data_dir: Option<&Path>,
    relaunch_easytier_dir: Option<&Path>,
) -> Result<String, String> {
    let hash_trim = verified_sha256.trim();
    if hash_trim.len() != 64 || !hash_trim.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("预期 SHA-256 格式无效".to_string());
    }
    let expected_hash_esc = validated_ps_string(&hash_trim.to_ascii_lowercase(), "预期 SHA-256")?;
    let src_esc = validated_ps_path(src, "src 路径")?;
    let dst_esc = validated_ps_path(target_exe, "dst 路径")?;

    let mut ps_args: Vec<String> = Vec::new();
    ps_args.push(ps_argument_list_literal("--after-update")?);
    if relaunch_headless {
        for flag in ["--headless", "--autostart"] {
            ps_args.push(ps_argument_list_literal(flag)?);
        }
        if let Some(p) = relaunch_port.filter(|&p| p != 0 && p != 17890) {
            ps_args.push(ps_argument_list_literal("--port")?);
            ps_args.push(ps_argument_list_literal(&p.to_string())?);
        }
        if let Some(dd) = relaunch_data_dir {
            let raw = dd
                .to_str()
                .ok_or_else(|| "data_dir 不是有效 UTF-8 路径".to_string())?;
            ps_args.push(ps_argument_list_literal("--data-dir")?);
            ps_args.push(ps_argument_list_literal(raw)?);
        }
        if let Some(ed) = relaunch_easytier_dir {
            let raw = ed
                .to_str()
                .ok_or_else(|| "easytier_dir 不是有效 UTF-8 路径".to_string())?;
            ps_args.push(ps_argument_list_literal("--easytier-dir")?);
            ps_args.push(ps_argument_list_literal(raw)?);
        }
    }
    let ps_arg_list = format!("@({})", ps_args.join(","));
    Ok(format!(
        "\u{FEFF}$src = {src_esc}\n\
         $dst = {dst_esc}\n\
         $bak = \"$dst.bak\"\n\
         $tmp = \"$dst.new\"\n\
         $guiPid = {gui_pid}\n\
         $argList = {ps_arg_list}\n\
         $srcHash = (Get-FileHash -LiteralPath $src -Algorithm SHA256 -ErrorAction SilentlyContinue).Hash\n\
         if (-not $srcHash -or ($srcHash.ToLower() -ne {expected_hash_esc})) {{\n\
             exit 1\n\
         }}\n\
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
                 if (Test-Path -LiteralPath $dst) {{\n\
                     Copy-Item -LiteralPath $dst -Destination $bak -Force -ErrorAction Stop\n\
                 }}\n\
                 Copy-Item -LiteralPath $src -Destination $tmp -Force -ErrorAction Stop\n\
                 $tmpHash = (Get-FileHash -LiteralPath $tmp -Algorithm SHA256 -ErrorAction Stop).Hash\n\
                 if ($tmpHash.ToLower() -ne {expected_hash_esc}) {{ throw 'hash mismatch' }}\n\
                 Move-Item -LiteralPath $tmp -Destination $dst -Force -ErrorAction Stop\n\
                 $replaced = $true\n\
                 break\n\
             }} catch {{\n\
                 Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue\n\
                 if ((-not (Test-Path -LiteralPath $dst)) -and (Test-Path -LiteralPath $bak)) {{\n\
                     Move-Item -LiteralPath $bak -Destination $dst -Force -ErrorAction SilentlyContinue\n\
                 }}\n\
                 Start-Sleep -Milliseconds 500\n\
             }}\n\
         }}\n\
         if ($replaced) {{\n\
             try {{\n\
                 $proc = Start-Process -FilePath $dst -ArgumentList $argList -PassThru -ErrorAction Stop\n\
                 Start-Sleep -Milliseconds 1200\n\
                 if ($proc.HasExited -and $proc.ExitCode -ne 0 -and (Test-Path -LiteralPath $bak)) {{\n\
                     Move-Item -LiteralPath $bak -Destination $dst -Force -ErrorAction SilentlyContinue\n\
                     Start-Process -FilePath $dst -ArgumentList $argList\n\
                 }} else {{\n\
                     Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue\n\
                 }}\n\
             }} catch {{\n\
                 if (Test-Path -LiteralPath $bak) {{\n\
                     Move-Item -LiteralPath $bak -Destination $dst -Force -ErrorAction SilentlyContinue\n\
                     Start-Process -FilePath $dst -ArgumentList $argList\n\
                 }}\n\
             }}\n\
         }} else {{\n\
             $srcRetryHash = (Get-FileHash -LiteralPath $src -Algorithm SHA256 -ErrorAction SilentlyContinue).Hash\n\
             if (-not $srcRetryHash -or ($srcRetryHash.ToLower() -ne {expected_hash_esc})) {{\n\
                 exit 2\n\
             }}\n\
             Start-Process -FilePath $src -ArgumentList $argList\n\
         }}\n",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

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
        assert_eq!(
            parse_sha256_hex(&format!("sha256:{hex64}")).as_deref(),
            Some(hex64)
        );
        assert_eq!(
            parse_sha256_hex(&format!("{}  LanLink.exe\n", hex64.to_uppercase())).as_deref(),
            Some(hex64)
        );
        assert!(parse_sha256_hex("not-a-hash").is_none());
        assert!(is_pinned_release_url(
            "https://github.com/x1BF52/LanLink/releases/download/v0.8.1/LanLink.exe"
        ));
        assert!(!is_pinned_release_url("https://evil.com/LanLink.exe"));
        assert_eq!(
            parse_content_range_total("bytes 0-262143/29850123"),
            Some(29850123)
        );
    }

    #[test]
    fn test_cross_tag_downgrade_url_rejected() {
        let good_dl =
            "https://github.com/x1BF52/LanLink/releases/download/v0.9.0/LanLink.exe";
        let good_sig =
            "https://github.com/x1BF52/LanLink/releases/download/v0.9.0/SHA256SUMS.sig";
        let good_sha =
            "https://github.com/x1BF52/LanLink/releases/download/v0.9.0/SHA256SUMS";
        assert!(validate_update_release_urls(good_dl, Some(good_sig), Some(good_sha), "0.9.0").is_ok());
        assert!(is_pinned_release_url_for_tag(good_dl, "v0.9.0"));
        assert!(!is_pinned_release_url_for_tag(good_dl, "v0.8.1"));
        assert!(!is_pinned_release_url(
            "https://github.com/x1BF52/LanLink/releases/download/v0.9.0/%2e%2e/v0.8.1/LanLink.exe"
        ));
        assert!(normalize_mirror_prefix("http://insecure.example.com").is_none());
        assert!(normalize_mirror_prefix("https://mirror.example.com").is_some());
        for bad in [
            "https://user:pw@mirror.example.com",
            "https://mirror.example.com/?x=1",
            "https://mirror.example.com/#frag",
            "https://mirror.example.com\\evil",
            "https://mirror.example.com/ path",
            "https://mirror.example.com/\n",
            " https://mirror.example.com",
            "https:///nohost",
            "https://localhost/mirror",
            "https://127.0.0.1/",
            "https://127.1/",
            "https://2130706433/",
            "https://10.0.0.8/",
            "https://172.16.1.1/",
            "https://192.168.1.2/",
            "https://169.254.1.1/",
            "https://[::1]/",
            "https://[::ffff:192.168.1.1]/",
            "https://mirror.example.com:99999/",
        ] {
            assert!(
                normalize_mirror_prefix(bad).is_none(),
                "mirror should be rejected: {bad:?}"
            );
        }
        assert_eq!(
            normalize_mirror_prefix("https://mirror.example.com:8443/gh").as_deref(),
            Some("https://mirror.example.com:8443/gh/")
        );

        assert!(parse_content_range_bounds("bytes 10-19/100").is_some());
        assert!(parse_content_range_bounds("bytes 10-20/20").is_none());
        assert!(parse_content_range_bounds("items 0-1/100").is_none());

        let h1 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let h2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        assert_eq!(
            parse_sha256sums_entry(&format!("{h1}  LanLink.exe\n{h2}  lanlink.exe\n"), "LanLink.exe")
                .as_deref(),
            Some(h1)
        );
        assert!(parse_sha256sums_entry(&format!("{h2}  lanlink.exe\n"), "LanLink.exe").is_none());
        assert!(parse_sha256sums_entry(
            &format!("{h1}  LanLink.exe\n{h2}  LanLink.exe\n"),
            "LanLink.exe"
        )
        .is_none());
        assert!(parse_sha256sums_entry(&format!("{h1} *./LanLink.exe\n"), "LanLink.exe").is_some());
        assert_eq!(
            parse_sha256sums_release_tag("# lanlink-release-tag: v1.2.3\n").as_deref(),
            Some("v1.2.3")
        );
        assert!(parse_sha256sums_release_tag(
            "# lanlink-release-tag: v1.2.3\n# lanlink-release-tag: v1.2.4\n"
        )
        .is_none());
        assert!(parse_sha256sums_release_tag(
            "# lanlink-release-tag: v1.2.3\n# lanlink-release-tag: v1.2.3\n"
        )
        .is_none());
        assert!(parse_sha256sums_release_tag("no header\n").is_none());
        assert!(parse_sha256sums_release_tag("# lanlink-release-tag: bad tag\n").is_none());

        let sha_hex = "a".repeat(64);
        let script = build_apply_update_powershell_script(
            &sha_hex,
            Path::new(r"C:\Updates\New LanLink's.exe"),
            Path::new(r"C:\Program Files\LanLink\LanLink.exe"),
            1234,
            true,
            Some(17990),
            Some(Path::new(r"D:\User Data\LanLink\")),
            Some(Path::new(r"D:\Easy Tier\")),
        )
        .expect("valid paths should build script");
        assert!(script.contains("$argList = @("));
        assert!(script.contains("\"D:\\User Data\\LanLink\\\\\""));
        assert!(script.contains("$srcRetryHash"));
        assert!(script.contains("Start-Process -FilePath $src -ArgumentList $argList"));
        assert_eq!(win32_quote_arg(r"C:\dir\sub\"), r#""C:\dir\sub\\""#);
        assert_eq!(win32_quote_arg("plain-flag"), "plain-flag");
        for bad_path in [
            "C:\\evil\npath.exe",
            "C:\\evil\rpath.exe",
            "C:\\evil\u{2019}path.exe",
            "C:\\evil\u{2018}path.exe",
            "C:\\evil\u{201a}path.exe",
            "C:\\evil\u{201b}path.exe",
        ] {
            assert!(build_apply_update_powershell_script(
                &sha_hex,
                Path::new(bad_path),
                Path::new(r"C:\LanLink.exe"),
                0,
                false,
                None,
                None,
                None,
            )
            .is_err());
        }
        assert!(build_apply_update_powershell_script(
            &sha_hex,
            Path::new(r"C:\ok.exe"),
            Path::new(r"C:\ok.exe"),
            0,
            true,
            None,
            Some(Path::new("C:\\data\u{201b}evil")),
            None,
        )
        .is_err());

        let cross_tag_sig =
            "https://github.com/x1BF52/LanLink/releases/download/v0.8.1/SHA256SUMS.sig";
        assert!(validate_update_release_urls(good_dl, Some(cross_tag_sig), Some(good_sha), "0.9.0").is_err());

        let cross_tag_sha =
            "https://github.com/x1BF52/LanLink/releases/download/v0.8.1/SHA256SUMS";
        assert!(validate_update_release_urls(good_dl, Some(good_sig), Some(cross_tag_sha), "0.9.0").is_err());

        let downgrade_dl =
            "https://github.com/x1BF52/LanLink/releases/download/v0.8.1/LanLink.exe";
        assert!(validate_update_release_urls(downgrade_dl, Some(good_sig), Some(good_sha), "0.9.0").is_err());
        assert!(validate_update_release_urls(downgrade_dl, None, None, "0.9.0").is_err());
    }

    #[test]
    fn test_ed25519_release_signature_verification() {
        // Ensure embedded public key decodes cleanly to a valid Ed25519 verifying key
        let pub_bytes = B64.decode(LANLINK_RELEASE_PUBLIC_KEY_B64).unwrap();
        let pub_arr: [u8; 32] = pub_bytes.try_into().unwrap();
        assert!(VerifyingKey::from_bytes(&pub_arr).is_ok());

        // Sign & verify roundtrip with ephemeral test key
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let pub_b64 = B64.encode(signing.verifying_key().to_bytes());
        let sha_hex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let mut msg = Vec::new();
        msg.extend_from_slice(RELEASE_SIGN_DOMAIN);
        msg.extend_from_slice(sha_hex.as_bytes());
        let sig_text = format!("v1:{}", B64.encode(signing.sign(&msg).to_bytes()));

        assert!(verify_release_signature_with_key(sha_hex, &sig_text, &pub_b64).is_ok());
        // Tampered hash MUST fail
        let bad_sha = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
        assert!(verify_release_signature_with_key(bad_sha, &sig_text, &pub_b64).is_err());
        // Wrong public key (real embedded key vs test key) MUST fail
        assert!(verify_release_signature(sha_hex, &sig_text).is_err());
        // Garbage signature MUST fail
        assert!(verify_release_signature_with_key(sha_hex, "v1:not-valid", &pub_b64).is_err());

        // Signed SHA256SUMS with `# lanlink-release-tag:` header enforces exact tag match
        let tagged_manifest = format!(
            "# lanlink-release-tag: v0.9.4\n{sha_hex}  LanLink.exe\n"
        );
        let tagged_sha = hex::encode(Sha256::digest(tagged_manifest.as_bytes()));
        let mut tagged_msg = Vec::new();
        tagged_msg.extend_from_slice(RELEASE_SIGN_DOMAIN);
        tagged_msg.extend_from_slice(tagged_sha.as_bytes());
        let tagged_sig = format!("v1:{}", B64.encode(signing.sign(&tagged_msg).to_bytes()));
        assert_eq!(
            verify_sha256sums_manifest_with_key_for_tag(
                tagged_manifest.as_bytes(),
                &tagged_sig,
                "LanLink.exe",
                Some("v0.9.4"),
                &pub_b64,
            )
            .unwrap(),
            sha_hex
        );
        assert!(verify_sha256sums_manifest_with_key_for_tag(
            tagged_manifest.as_bytes(),
            &tagged_sig,
            "LanLink.exe",
            Some("v0.9.5"),
            &pub_b64,
        )
        .is_err());

        // Unified SHA256SUMS manifest + Ed25519 signature verification
        let exe_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let sh_sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let manifest = format!("{exe_sha}  LanLink.exe\n{sh_sha} *install-linux.sh\n");
        let manifest_sha = hex::encode(Sha256::digest(manifest.as_bytes()));
        let mut manifest_msg = Vec::new();
        manifest_msg.extend_from_slice(RELEASE_SIGN_DOMAIN);
        manifest_msg.extend_from_slice(manifest_sha.as_bytes());
        let manifest_sig = format!("v1:{}", B64.encode(signing.sign(&manifest_msg).to_bytes()));

        assert_eq!(
            verify_sha256sums_manifest_with_key(
                manifest.as_bytes(),
                &manifest_sig,
                "LanLink.exe",
                &pub_b64
            )
            .unwrap(),
            exe_sha
        );
        // Tagless manifest MUST be rejected fail-closed when caller specifies an expected tag.
        assert!(verify_sha256sums_manifest_with_key_for_tag(
            manifest.as_bytes(),
            &manifest_sig,
            "LanLink.exe",
            Some("v0.9.4"),
            &pub_b64,
        )
        .is_err());
        assert_eq!(
            verify_sha256sums_manifest_with_key(
                manifest.as_bytes(),
                &manifest_sig,
                "install-linux.sh",
                &pub_b64
            )
            .unwrap(),
            sh_sha
        );
        assert!(verify_sha256sums_manifest_with_key(
            manifest.as_bytes(),
            &manifest_sig,
            "missing.bin",
            &pub_b64
        )
        .is_err());
        let tampered = format!("{exe_sha}  LanLink.exe\n{exe_sha} *install-linux.sh\n");
        assert!(verify_sha256sums_manifest_with_key(
            tampered.as_bytes(),
            &manifest_sig,
            "install-linux.sh",
            &pub_b64
        )
        .is_err());

        // Official relays.json domain-separated verification (LanLink-Relays-v1\n)
        let relays_payload = br#"[{"name":"Test","uri":"tcp://1.2.3.4:11010"}]"#;
        let relays_sha = hex::encode(Sha256::digest(relays_payload));
        let mut relays_msg = Vec::new();
        relays_msg.extend_from_slice(RELAYS_SIGN_DOMAIN);
        relays_msg.extend_from_slice(relays_sha.as_bytes());
        let relays_sig = format!("v1:{}", B64.encode(signing.sign(&relays_msg).to_bytes()));
        assert!(verify_relays_signature_with_key(relays_payload, &relays_sig, &pub_b64).is_ok());
        // Tampered relays.json MUST fail
        assert!(verify_relays_signature_with_key(
            br#"[{"name":"Evil","uri":"tcp://9.9.9.9:11010"}]"#,
            &relays_sig,
            &pub_b64
        )
        .is_err());
        // Cross-domain replay (Release signature replayed as Relays signature) MUST fail
        let mut release_domain_msg = Vec::new();
        release_domain_msg.extend_from_slice(RELEASE_SIGN_DOMAIN);
        release_domain_msg.extend_from_slice(relays_sha.as_bytes());
        let release_domain_sig = format!(
            "v1:{}",
            B64.encode(signing.sign(&release_domain_msg).to_bytes())
        );
        assert!(
            verify_relays_signature_with_key(relays_payload, &release_domain_sig, &pub_b64)
                .is_err()
        );
    }

    #[test]
    fn test_download_speed_meter_smooths_initial_burst() {
        let t0 = Instant::now();
        let mut meter = DownloadSpeedMeter::new(t0);
        assert_eq!(meter.sample(t0 + Duration::from_millis(200), 0), None);
        // Burst 2MB right after a 1.0s TLS/connect delay -> still warming up (<0.55s since first byte)
        assert_eq!(
            meter.sample(t0 + Duration::from_millis(1000), 2 * 1024 * 1024),
            None
        );
        // 0.6s later, another 600KB arrives -> total 2.6MB over 1.6s (~1.625 MB/s), must NOT report 10 MB/s!
        let s1 = meter
            .sample(
                t0 + Duration::from_millis(1600),
                (2.6 * 1024.0 * 1024.0) as u64,
            )
            .expect("speed should be ready after 0.6s");
        assert!(
            s1 < 3 * 1024 * 1024,
            "initial burst must be clamped near true average, got {s1} B/s"
        );
        assert!(s1 > 1024 * 1024, "speed should reflect real ~1.6 MB/s transfer");
    }
}
