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
        if input.uri.len() > 256
            || crate::models::has_forbidden_control_or_format_chars(&input.uri)
        {
            return Err("节点地址过长或包含非法字符".into());
        }
        let normalized_uri = normalize_easytier_uri(&input.uri).map_err(|e| e.to_string())?;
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
        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            cfg.relays.push(node.clone());
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.append_log(
            "ok",
            "relays",
            format!("已添加节点: {} ({})", node.name, node.uri),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(node)
    }

    pub async fn remove_relay(&self, id: &str) -> Result<(), String> {
        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            let before = cfg.relays.len();
            cfg.relays.retain(|r| r.id != id);
            if cfg.relays.len() == before {
                return Err("未找到对应的节点".into());
            }
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn toggle_relay_enabled(&self, id: &str, enabled: bool) -> Result<RelayNode, String> {
        let (updated, cfg_clone) = {
            let mut cfg = self.persisted.write().await;
            let node = cfg
                .relays
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or_else(|| "未找到对应的节点".to_string())?;
            node.enabled = enabled;
            (node.clone(), cfg.clone())
        };
        self.save_config_snapshot(cfg_clone).await?;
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
        let (updated, cfg_clone) = {
            let mut cfg = self.persisted.write().await;
            let node = cfg
                .relays
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or_else(|| "未找到对应的节点".to_string())?;
            node.reachable = Some(reachable);
            node.last_rtt_ms = rtt_ms;
            (node.clone(), cfg.clone())
        };
        if let Err(e) = self.save_config_snapshot(cfg_clone).await {
            tracing::warn!("failed to persist relay ping result: {e}");
        }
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
                (id, reachable, rtt)
            }));
        }

        let mut results = Vec::new();
        for h in handles {
            if let Ok(res) = h.await {
                results.push(res);
            }
        }

        let (updated_list, cfg_clone) = {
            let mut cfg = self.persisted.write().await;
            for (id, reachable, rtt) in results {
                if let Some(node) = cfg.relays.iter_mut().find(|r| r.id == id) {
                    node.reachable = Some(reachable);
                    node.last_rtt_ms = rtt;
                }
            }
            (cfg.relays.clone(), cfg.clone())
        };
        if let Err(e) = self.save_config_snapshot(cfg_clone).await {
            tracing::warn!("failed to persist ping_all_relays results: {e}");
        }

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
        if is_custom_feed && !custom_feed.starts_with("https://") {
            return Err("自定义节点订阅源必须以 https:// 开头".into());
        }

        let urls: Vec<String> = if is_custom_feed {
            vec![custom_feed.clone()]
        } else {
            GITHUB_PUBLIC_RELAYS_URLS
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        };

        let (fetched_nodes, source_label) = fetch_relay_feed_racing(urls).await;

        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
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
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;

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
            } else {
                "在线拉取社区节点超时，已保留本地缓存节点并测速".to_string()
            },
        )
        .await;

        Ok(self.ping_all_relays_locked().await)
    }
}

/// Race candidate feed URLs in parallel and return the first valid non-empty parsed relay list.
async fn fetch_relay_feed_racing(urls: Vec<String>) -> (Vec<ParsedFeedNode>, String) {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(Vec<ParsedFeedNode>, String)>(urls.len().max(1));
    let mut handles = Vec::with_capacity(urls.len());
    for url in urls {
        let tx = tx.clone();
        handles.push(tokio::task::spawn_blocking(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(6))
                .build();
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
            let mut body = String::new();
            use std::io::Read;
            let _ = resp.into_reader().take(256 * 1024).read_to_string(&mut body);
            let nodes = parse_relay_feed_body(&body);
            if !nodes.is_empty() {
                let host = url
                    .split("://")
                    .nth(1)
                    .and_then(|s| s.split('/').next())
                    .unwrap_or("github")
                    .to_string();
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
    winner.unwrap_or_else(|| (Vec::new(), String::new()))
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
