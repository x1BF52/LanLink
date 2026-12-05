use std::time::Duration;

use chrono::Utc;

use crate::config::{
    default_verified_public_relays, normalize_easytier_uri, DYNAMIC_PUBLIC_NODE_ENDPOINT,
};
use crate::models::{RelayNode, RelayNodeInput};
use crate::network::ping_relay_uri;

use super::AppState;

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

    /// Sync community public nodes (or a custom feed URL configured in Settings).
    /// Supports both plain-text line-by-line EasyTier URIs and JSON arrays of URIs / `{name, uri}` objects.
    pub async fn sync_public_relays(&self) -> Result<Vec<RelayNode>, String> {
        let custom_feed = self
            .persisted
            .read()
            .await
            .settings
            .relay_feed_url
            .trim()
            .to_string();
        let feed_url = if custom_feed.is_empty() {
            DYNAMIC_PUBLIC_NODE_ENDPOINT.to_string()
        } else {
            custom_feed.clone()
        };
        let is_custom_feed = !custom_feed.is_empty();
        if is_custom_feed
            && !custom_feed.starts_with("https://")
            && !custom_feed.starts_with("http://")
        {
            return Err("自定义节点订阅源必须以 https:// 或 http:// 开头".into());
        }

        let fetched_nodes: Vec<(Option<String>, String)> = tokio::task::spawn_blocking(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(6))
                .build();
            let ua = format!("LanLink/{}", env!("CARGO_PKG_VERSION"));
            let Ok(resp) = agent.get(&feed_url).set("User-Agent", &ua).call() else {
                return Vec::new();
            };
            let Ok(text) = resp.into_string() else {
                return Vec::new();
            };
            parse_relay_feed_body(&text)
        })
        .await
        .unwrap_or_default();

        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            if is_custom_feed && !fetched_nodes.is_empty() {
                let now = Utc::now();
                for (idx, (name_opt, uri)) in fetched_nodes.iter().enumerate() {
                    let mut h = <sha2::Sha256 as sha2::Digest>::new();
                    sha2::Digest::update(&mut h, uri.as_bytes());
                    let digest = sha2::Digest::finalize(h);
                    let feed_id = format!(
                        "feed-{:02x}{:02x}{:02x}{:02x}",
                        digest[0], digest[1], digest[2], digest[3]
                    );
                    let name = name_opt
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| format!("订阅节点 #{}", idx + 1));
                    if let Some(existing) = cfg.relays.iter_mut().find(|r| r.uri == *uri) {
                        existing.name = name;
                    } else {
                        cfg.relays.push(RelayNode {
                            id: feed_id,
                            name,
                            uri: uri.clone(),
                            notes: format!("来自节点订阅源 ({custom_feed})"),
                            is_public: true,
                            is_builtin: false,
                            enabled: true,
                            last_rtt_ms: None,
                            reachable: None,
                            created_at: now,
                        });
                    }
                }
            } else {
                let dynamic_uri = fetched_nodes.first().map(|(_, u)| u.clone());
                for mut builtin in default_verified_public_relays() {
                    if builtin.id == "pub-zkitefly" {
                        if let Some(ref fresh) = dynamic_uri {
                            builtin.uri = fresh.clone();
                        }
                    }
                    if let Some(existing) = cfg.relays.iter_mut().find(|r| r.id == builtin.id) {
                        existing.uri = builtin.uri;
                        existing.is_public = true;
                        existing.is_builtin = true;
                    } else {
                        cfg.relays.push(builtin);
                    }
                }
            }
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;

        self.append_log(
            "ok",
            "relays",
            if is_custom_feed && !fetched_nodes.is_empty() {
                format!(
                    "已从自定义订阅源同步 {} 个节点并开始测速",
                    fetched_nodes.len()
                )
            } else if let Some((_, uri)) = fetched_nodes.first() {
                format!("已同步社区动态节点 ({uri}) 并测速")
            } else {
                "已同步内置社区公共节点并测速".to_string()
            },
        )
        .await;

        Ok(self.ping_all_relays().await)
    }
}

/// Parse newline-separated EasyTier URIs or JSON list (`["tcp://..."]` or `[{"name":..., "uri":...}]`).
fn parse_relay_feed_body(body: &str) -> Vec<(Option<String>, String)> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') {
        if let Ok(serde_json::Value::Array(arr)) =
            serde_json::from_str::<serde_json::Value>(trimmed)
        {
            let mut out = Vec::new();
            for item in arr {
                if let Some(s) = item.as_str() {
                    if let Ok(u) = normalize_easytier_uri(s) {
                        out.push((None, u));
                    }
                } else if let Some(obj) = item.as_object() {
                    if let Some(uri_raw) = obj.get("uri").and_then(|v| v.as_str()) {
                        if let Ok(u) = normalize_easytier_uri(uri_raw) {
                            let name = obj
                                .get("name")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());
                            out.push((name, u));
                        }
                    }
                }
            }
            return out;
        }
    }

    trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| normalize_easytier_uri(l).ok().map(|u| (None, u)))
        .collect()
}
