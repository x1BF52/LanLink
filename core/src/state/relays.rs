use std::collections::HashMap;
use std::time::Duration;

use chrono::Utc;

use crate::config::{
    default_verified_public_relays, normalize_easytier_uri, GITHUB_PUBLIC_RELAYS_URLS,
};
use crate::models::{RelayNode, RelayNodeInput};
use crate::network::ping_relay_uri;

use super::AppState;

struct ParsedFeedNode {
    name: Option<String>,
    uri: String,
    notes: Option<String>,
}

impl AppState {
    pub async fn add_relay(&self, input: RelayNodeInput) -> Result<RelayNode, String> {
        if input.uri.len() > 200
            || crate::models::has_forbidden_control_or_format_chars(&input.uri)
        {
            return Err("节点地址过长（最多 200 字节）或包含非法字符".into());
        }
        let normalized_uri = normalize_easytier_uri(&input.uri).map_err(|e| e.to_string())?;
        if normalized_uri.len() > 200 {
            return Err("规范化后的节点地址超过 200 字节上限".into());
        }
        let name = if input.name.trim().is_empty() {
            normalized_uri.clone()
        } else {
            input.name.trim().to_string()
        };
        if name.chars().count() > 64
            || crate::models::has_forbidden_control_or_format_chars(&name)
        {
            return Err("节点名称最多 64 个字符且不能包含控制或隐藏格式字符".into());
        }
        let notes = input.notes.trim().to_string();
        if notes.chars().count() > 200
            || crate::models::has_forbidden_control_or_format_chars(&notes)
        {
            return Err("节点备注最多 200 个字符且不能包含控制或隐藏格式字符".into());
        }
        let node = RelayNode {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            uri: normalized_uri,
            notes,
            is_public: false,
            is_builtin: false,
            enabled: true,
            last_rtt_ms: None,
            reachable: None,
            created_at: Utc::now(),
        };
        self.mutate_persisted(|cfg| {
            if cfg
                .relays
                .iter()
                .any(|r| r.uri.eq_ignore_ascii_case(&node.uri))
            {
                return Err("该节点地址已存在，请勿重复添加".to_string());
            }
            let custom_count = cfg
                .relays
                .iter()
                .filter(|r| !r.is_public && !r.is_builtin)
                .count();
            if custom_count >= 64 {
                return Err("自定义中继节点数量已达上限（最多 64 个）".into());
            }
            cfg.relays.push(node.clone());
            Ok(())
        })
        .await?;
        self.mark_config_dirty_if_connected("已新增中继节点").await;
        self.append_log(
            "ok",
            "relays",
            format!("已添加节点: {} ({})", node.name, node.uri),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(node)
    }

    pub async fn update_relay(
        &self,
        id: &str,
        input: RelayNodeInput,
    ) -> Result<RelayNode, String> {
        if input.uri.len() > 200
            || crate::models::has_forbidden_control_or_format_chars(&input.uri)
        {
            return Err("节点地址过长（最多 200 字节）或包含非法字符".into());
        }
        let normalized_uri = normalize_easytier_uri(&input.uri).map_err(|e| e.to_string())?;
        if normalized_uri.len() > 200 {
            return Err("规范化后的节点地址超过 200 字节上限".into());
        }
        let name = if input.name.trim().is_empty() {
            normalized_uri.clone()
        } else {
            input.name.trim().to_string()
        };
        if name.chars().count() > 64
            || crate::models::has_forbidden_control_or_format_chars(&name)
        {
            return Err("节点名称最多 64 个字符且不能包含控制或隐藏格式字符".into());
        }
        let notes = input.notes.trim().to_string();
        if notes.chars().count() > 200
            || crate::models::has_forbidden_control_or_format_chars(&notes)
        {
            return Err("节点备注最多 200 个字符且不能包含控制或隐藏格式字符".into());
        }
        let (updated, uri_changed) = self
            .mutate_persisted(|cfg| {
                let pos = cfg
                    .relays
                    .iter()
                    .position(|r| r.id == id)
                    .ok_or_else(|| "未找到对应的节点".to_string())?;
                if cfg.relays[pos].is_builtin || cfg.relays[pos].is_public {
                    return Err("社区公共节点不支持编辑，可新增自定义节点".into());
                }
                if cfg
                    .relays
                    .iter()
                    .any(|r| r.id != id && r.uri.eq_ignore_ascii_case(&normalized_uri))
                {
                    return Err("该节点地址已存在，不能与其他节点重复".to_string());
                }
                // Updating replaces an existing custom node in place (never adds one), so only
                // refuse when legacy state already exceeds the 64 custom relay cap.
                let custom_count = cfg
                    .relays
                    .iter()
                    .filter(|r| !r.is_public && !r.is_builtin)
                    .count();
                if custom_count > 64 {
                    return Err("自定义中继节点数量已达上限（最多 64 个）".into());
                }
                let node = &mut cfg.relays[pos];
                let uri_changed = node.uri != normalized_uri;
                node.name = name;
                node.uri = normalized_uri;
                node.notes = notes;
                if uri_changed {
                    node.last_rtt_ms = None;
                    node.reachable = None;
                }
                Ok((node.clone(), uri_changed))
            })
            .await?;
        if uri_changed {
            self.mark_config_dirty_if_connected("自定义节点地址已更新")
                .await;
        }
        self.append_log(
            "ok",
            "relays",
            format!("已更新节点: {} ({})", updated.name, updated.uri),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(updated)
    }

    pub async fn remove_relay(&self, id: &str) -> Result<(), String> {
        let was_enabled = self
            .mutate_persisted(|cfg| {
                let Some(pos) = cfg.relays.iter().position(|r| r.id == id) else {
                    return Err("未找到对应的节点".into());
                };
                if cfg.relays[pos].is_builtin {
                    return Err("内置公共节点不支持删除，请改为取消勾选禁用".into());
                }
                let was_enabled = cfg.relays[pos].enabled;
                cfg.relays.remove(pos);
                Ok(was_enabled)
            })
            .await?;
        if was_enabled {
            self.mark_config_dirty_if_connected("中继节点已移除").await;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn toggle_relay_enabled(&self, id: &str, enabled: bool) -> Result<RelayNode, String> {
        let updated = self
            .mutate_persisted(|cfg| {
                let node = cfg
                    .relays
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or_else(|| "未找到对应的节点".to_string())?;
                node.enabled = enabled;
                Ok(node.clone())
            })
            .await?;
        self.mark_config_dirty_if_connected("中继节点勾选已变更")
            .await;
        self.broadcast_snapshot().await;
        Ok(updated)
    }

    pub async fn ping_relay(&self, id: &str) -> Result<RelayNode, String> {
        let uri = {
            let cfg = self.persisted.read().await;
            cfg.relays
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.uri.clone())
                .ok_or_else(|| "未找到对应的节点".to_string())?
        };
        let (reachable, rtt_ms) = ping_relay_uri(&uri).await;
        let updated = match self
            .mutate_persisted(|cfg| {
                let node = cfg
                    .relays
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or_else(|| "未找到对应的节点".to_string())?;
                // Guard against concurrent update_relay changing the URI while ping was in-flight.
                if node.uri == uri {
                    node.reachable = Some(reachable);
                    node.last_rtt_ms = rtt_ms;
                }
                Ok(node.clone())
            })
            .await
        {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!("failed to persist relay ping result: {e}");
                let cfg = self.persisted.read().await;
                cfg.relays
                    .iter()
                    .find(|r| r.id == id)
                    .cloned()
                    .ok_or_else(|| "未找到对应的节点".to_string())?
            }
        };
        self.broadcast_snapshot().await;
        Ok(updated)
    }

    pub async fn ping_all_relays(&self) -> Vec<RelayNode> {
        let _sync_guard = self.relay_sync_lock.lock().await;
        self.ping_all_relays_locked().await
    }

    async fn ping_all_relays_locked(&self) -> Vec<RelayNode> {
        let targets: Vec<(String, String)> = {
            let cfg = self.persisted.read().await;
            cfg.relays
                .iter()
                .map(|r| (r.id.clone(), r.uri.clone()))
                .collect()
        };

        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
        let mut handles = Vec::with_capacity(targets.len());
        for (id, uri) in targets {
            let sem_ref = sem.clone();
            handles.push(tokio::spawn(async move {
                let _permit = sem_ref.acquire_owned().await;
                let (reachable, rtt) = ping_relay_uri(&uri).await;
                (id, uri, reachable, rtt)
            }));
        }

        let mut results = Vec::new();
        for h in handles {
            if let Ok(res) = h.await {
                results.push(res);
            }
        }

        let updated_list = match self
            .mutate_persisted(|cfg| {
                for (id, captured_uri, reachable, rtt) in results {
                    if let Some(node) = cfg
                        .relays
                        .iter_mut()
                        .find(|r| r.id == id && r.uri == captured_uri)
                    {
                        node.reachable = Some(reachable);
                        node.last_rtt_ms = rtt;
                    }
                }
                Ok(cfg.relays.clone())
            })
            .await
        {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!("failed to persist ping_all_relays results: {e}");
                self.persisted.read().await.relays.clone()
            }
        };

        self.append_log("info", "relays", "已完成所有节点的连通性与延迟测速")
            .await;
        self.broadcast_snapshot().await;
        updated_list
    }

    /// Sync community public nodes from GitHub `x1BF52/LanLink/main/relays.json` (via parallel
    /// domestic mirrors + direct GitHub fallback) or from a custom feed URL configured in Settings.
    /// Supports plain-text line-by-line EasyTier URIs and JSON arrays of strings or `{name, uri, notes}` objects.
    pub async fn sync_public_relays(&self) -> Result<Vec<RelayNode>, String> {
        let Ok(_sync_guard) = self.relay_sync_lock.try_lock() else {
            return Ok(self.persisted.read().await.relays.clone());
        };
        let custom_feed = self
            .persisted
            .read()
            .await
            .settings
            .relay_feed_url
            .trim()
            .to_string();
        let is_custom_feed = !custom_feed.is_empty();
        if is_custom_feed && !is_safe_feed_url(&custom_feed) {
            return Err("自定义节点订阅源必须为公网 https:// 地址（禁止指向本机或内网 IP）".into());
        }

        let urls: Vec<String> = if is_custom_feed {
            vec![custom_feed.clone()]
        } else {
            GITHUB_PUBLIC_RELAYS_URLS
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        };

        let (fetched_nodes, source_label, sig_rejections) =
            fetch_relay_feed_racing(urls, is_custom_feed, !is_custom_feed).await;

        let enabled_public_changed = self.mutate_persisted(|cfg| {
            let before_enabled: std::collections::BTreeSet<String> = cfg
                .relays
                .iter()
                .filter(|r| r.is_public && r.enabled)
                .map(|r| r.uri.to_ascii_lowercase())
                .collect();
            if !fetched_nodes.is_empty() {
                let now = Utc::now();
                // Preserve user's enabled toggle & last RTT for matching URIs across syncs.
                let prev_by_uri: HashMap<String, (bool, Option<f64>, Option<bool>)> = cfg
                    .relays
                    .iter()
                    .filter(|r| r.is_public)
                    .map(|r| (r.uri.clone(), (r.enabled, r.last_rtt_ms, r.reachable)))
                    .collect();

                // Keep all user-added custom nodes untouched; rebuild public list cleanly from feed
                // so removed/retired public nodes disappear automatically.
                let custom_nodes: Vec<RelayNode> = cfg
                    .relays
                    .iter()
                    .filter(|r| !r.is_public)
                    .cloned()
                    .collect();

                let mut synced_public: Vec<RelayNode> = Vec::with_capacity(fetched_nodes.len());
                let mut seen_uris: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for (idx, item) in fetched_nodes.iter().enumerate() {
                    if !seen_uris.insert(item.uri.clone()) {
                        continue;
                    }
                    let mut h = <sha2::Sha256 as sha2::Digest>::new();
                    sha2::Digest::update(&mut h, item.uri.as_bytes());
                    let digest = sha2::Digest::finalize(h);
                    let feed_id = format!(
                        "pub-{:02x}{:02x}{:02x}{:02x}",
                        digest[0], digest[1], digest[2], digest[3]
                    );
                    let name = item
                        .name
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| format!("社区节点 #{}", idx + 1));
                    let notes = item
                        .notes
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| {
                            if is_custom_feed {
                                format!("来自节点订阅源 ({custom_feed})")
                            } else {
                                "来自 GitHub 社区节点列表 (relays.json)".to_string()
                            }
                        });
                    let (enabled, last_rtt_ms, reachable) = prev_by_uri
                        .get(&item.uri)
                        .copied()
                        .unwrap_or((true, None, None));

                    synced_public.push(RelayNode {
                        id: feed_id,
                        name,
                        uri: item.uri.clone(),
                        notes,
                        is_public: true,
                        is_builtin: !is_custom_feed,
                        enabled,
                        last_rtt_ms,
                        reachable,
                        created_at: now,
                    });
                }

                cfg.relays = synced_public;
                cfg.relays.extend(custom_nodes);
            } else if !cfg.relays.iter().any(|r| r.is_public) {
                for builtin in default_verified_public_relays() {
                    cfg.relays.push(builtin);
                }
            }
            let after_enabled: std::collections::BTreeSet<String> = cfg
                .relays
                .iter()
                .filter(|r| r.is_public && r.enabled)
                .map(|r| r.uri.to_ascii_lowercase())
                .collect();
            Ok(before_enabled != after_enabled)
        })
        .await?;

        if enabled_public_changed {
            self.mark_config_dirty_if_connected("公共中继节点已更新").await;
        }

        self.append_log(
            if fetched_nodes.is_empty() {
                "warn"
            } else {
                "ok"
            },
            "relays",
            if !fetched_nodes.is_empty() {
                if is_custom_feed {
                    format!(
                        "已从自定义订阅源同步 {} 个节点并开始测速",
                        fetched_nodes.len()
                    )
                } else {
                    format!(
                        "已从 GitHub relays.json 同步 {} 个社区节点（源: {}）并开始测速",
                        fetched_nodes.len(),
                        source_label
                    )
                }
            } else if sig_rejections > 0 {
                "在线拉取社区节点失败或官方签名校验未通过，已保留本地缓存节点并测速".to_string()
            } else {
                "在线拉取社区节点超时，已保留本地缓存节点并测速".to_string()
            },
        )
        .await;

        Ok(self.ping_all_relays_locked().await)
    }
}

fn is_public_feed_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            !v4.is_loopback()
                && !v4.is_private()
                && !v4.is_link_local()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !v4.is_broadcast()
                && !(v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
                && !crate::network::is_proxy_fake_ipv4(v4)
        }
        std::net::IpAddr::V6(v6) => crate::network::is_public_global_ipv6(v6),
    }
}

/// Validate that a user-configured relay feed URL is a public HTTPS URL (blocks SSRF to
/// localhost, loopback, link-local cloud metadata, and private RFC1918 addresses).
pub(crate) fn is_safe_feed_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() > 512
        || crate::models::has_forbidden_control_or_format_chars(trimmed)
        || !trimmed.starts_with("https://")
    {
        return false;
    }
    let after = &trimmed["https://".len()..];
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host_raw = if let Some(rest) = authority.strip_prefix('[') {
        let Some((h, _)) = rest.split_once(']') else {
            return false;
        };
        h
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let host = host_raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return is_public_feed_ip(ip);
    }
    true
}

/// Connect-time DNS SSRF resolver for user-configured custom feed URLs: resolves once inside
/// `ureq` itself and rejects any loopback, RFC1918 private, or link-local address (eliminating
/// DNS rebinding TOCTOU between a pre-flight check and the actual TCP connect), while permitting
/// router Fake-IP `198.18.0.0/15` so legitimate public feeds work behind transparent proxies.
struct SafeCustomFeedResolver;

impl ureq::Resolver for SafeCustomFeedResolver {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        use std::net::ToSocketAddrs;
        let addrs: Vec<std::net::SocketAddr> = netloc.to_socket_addrs()?.collect();
        if addrs.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "custom relay feed DNS returned no addresses",
            ));
        }
        for sa in &addrs {
            match sa.ip() {
                std::net::IpAddr::V4(v4) if crate::network::is_proxy_fake_ipv4(v4) => continue,
                other => {
                    if !is_public_feed_ip(other) {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "custom relay feed resolved to a non-public address",
                        ));
                    }
                }
            }
        }
        Ok(addrs)
    }
}

/// Race candidate feed URLs in parallel and return the first valid non-empty parsed relay list.
/// When `require_official_sig` is true (official GitHub `relays.json`), each mirror must also serve
/// a valid Ed25519 signature at `{url}.sig` signed under `LanLink-Relays-v1\n` before its payload is accepted.
async fn fetch_relay_feed_racing(
    urls: Vec<String>,
    strict_custom_ssrf: bool,
    require_official_sig: bool,
) -> (Vec<ParsedFeedNode>, String, usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const MAX_FEED_BYTES: usize = 256 * 1024;
    const MAX_SIG_BYTES: usize = 512;

    let (tx, mut rx) = tokio::sync::mpsc::channel::<(Vec<ParsedFeedNode>, String)>(urls.len().max(1));
    let sig_rejections = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::with_capacity(urls.len());
    for url in urls {
        let tx = tx.clone();
        let sig_rejections = Arc::clone(&sig_rejections);
        handles.push(tokio::task::spawn_blocking(move || {
            let mut builder = ureq::AgentBuilder::new().timeout(Duration::from_secs(6));
            if strict_custom_ssrf {
                // Prevent open-redirect SSRF pivots and DNS-rebinding TOCTOU by validating the
                // resolved SocketAddrs directly inside ureq's connect resolver.
                builder = builder.redirects(0).resolver(SafeCustomFeedResolver);
            } else {
                builder = builder.redirects(3);
            }
            let agent = builder.build();
            let ua = format!("LanLink/{}", env!("CARGO_PKG_VERSION"));
            let Ok(resp) = agent
                .get(&url)
                .set("User-Agent", &ua)
                .set("Cache-Control", "no-cache")
                .call()
            else {
                return;
            };
            // Cap response size to 256 KB so a hostile/broken mirror can never exhaust memory
            let mut raw_bytes = Vec::new();
            use std::io::Read;
            if resp
                .into_reader()
                .take((MAX_FEED_BYTES + 1) as u64)
                .read_to_end(&mut raw_bytes)
                .is_err()
                || raw_bytes.len() > MAX_FEED_BYTES
            {
                return;
            }
            let host = url
                .split("://")
                .nth(1)
                .and_then(|s| s.split('/').next())
                .unwrap_or("github")
                .to_string();

            if require_official_sig {
                let sig_url = format!("{url}.sig");
                let Ok(sig_resp) = agent
                    .get(&sig_url)
                    .set("User-Agent", &ua)
                    .set("Cache-Control", "no-cache")
                    .call()
                else {
                    sig_rejections.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!("Rejected official relay feed from {host}: failed to fetch {sig_url}");
                    return;
                };
                let mut sig_text = String::new();
                if sig_resp
                    .into_reader()
                    .take(MAX_SIG_BYTES as u64)
                    .read_to_string(&mut sig_text)
                    .is_err()
                {
                    sig_rejections.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                if let Err(err) = crate::updater::verify_relays_signature(&raw_bytes, &sig_text) {
                    sig_rejections.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!("Rejected official relay feed from {host}: {err}");
                    return;
                }
            }

            let Ok(body) = String::from_utf8(raw_bytes) else {
                return;
            };
            let nodes = parse_relay_feed_body(&body);
            if !nodes.is_empty() {
                let _ = tx.blocking_send((nodes, host));
            }
        }));
    }
    drop(tx);

    let winner = tokio::time::timeout(Duration::from_secs(7), rx.recv())
        .await
        .ok()
        .flatten();
    for h in handles {
        h.abort();
    }
    let rejections = sig_rejections.load(Ordering::Relaxed);
    match winner {
        Some((nodes, host)) => (nodes, host, rejections),
        None => (Vec::new(), String::new(), rejections),
    }
}

/// Parse newline-separated EasyTier URIs or JSON list (`["tcp://..."]`, `[{"name":..., "uri":..., "notes":...}]`,
/// or `{"nodes": [...]}`). Rejects control/format chars and caps at 64 entries.
fn parse_relay_feed_body(body: &str) -> Vec<ParsedFeedNode> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(root) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let arr_opt = match &root {
                serde_json::Value::Array(arr) => Some(arr.as_slice()),
                serde_json::Value::Object(map) => map
                    .get("nodes")
                    .or_else(|| map.get("relays"))
                    .and_then(|v| v.as_array())
                    .map(|v| v.as_slice()),
                _ => None,
            };
            if let Some(arr) = arr_opt {
                let mut out = Vec::new();
                for item in arr {
                    if out.len() >= 64 {
                        break;
                    }
                    if let Some(s) = item.as_str() {
                        if let Ok(u) = normalize_easytier_uri(s) {
                            if crate::config::is_safe_invite_relay_uri(&u) {
                                out.push(ParsedFeedNode {
                                    name: None,
                                    uri: u,
                                    notes: None,
                                });
                            }
                        }
                    } else if let Some(obj) = item.as_object() {
                        if obj.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
                            continue;
                        }
                        if let Some(uri_raw) = obj.get("uri").and_then(|v| v.as_str()) {
                            if let Ok(u) = normalize_easytier_uri(uri_raw) {
                                if !crate::config::is_safe_invite_relay_uri(&u) {
                                    continue;
                                }
                                let name = obj
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| {
                                        !s.is_empty()
                                            && s.chars().count() <= 64
                                            && !crate::models::has_forbidden_control_or_format_chars(s)
                                    });
                                let notes = obj
                                    .get("notes")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| {
                                        !s.is_empty()
                                            && s.chars().count() <= 200
                                            && !crate::models::has_forbidden_control_or_format_chars(s)
                                    });
                                out.push(ParsedFeedNode {
                                    name,
                                    uri: u,
                                    notes,
                                });
                            }
                        }
                    }
                }
                return out;
            }
        }
    }

    trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .take(64)
        .filter_map(|l| {
            normalize_easytier_uri(l)
                .ok()
                .filter(|u| crate::config::is_safe_invite_relay_uri(u))
                .map(|u| ParsedFeedNode {
                    name: None,
                    uri: u,
                    notes: None,
                })
        })
        .collect()
}
