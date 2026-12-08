use std::collections::HashSet;

use chrono::Utc;

use crate::config::{encode_invite, generate_random_room_credentials, normalize_easytier_uri};
use crate::easytier::HOST_DEFAULT_VIP;
use crate::models::{
    GenerateInviteRequest, GenerateInviteResponse, InvitePayload, NetworkMode, RelayNode,
    RoomProfile, RoomProfileInput, RoomRole, SessionStatus, StoredRoomProfile,
};
use crate::network::{detect_occupied_ipv4_networks, suggest_room_host_vip};

use super::AppState;

impl AppState {
    pub async fn create_random_room(
        &self,
        label: Option<String>,
        mode: Option<NetworkMode>,
    ) -> Result<RoomProfile, String> {
        let (room_name, room_secret) = generate_random_room_credentials();
        let preferred_mode = mode.unwrap_or(NetworkMode::Tun);
        let label = label
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("联机房 · {}", &room_name[4..]));
        let occupied = detect_occupied_ipv4_networks();
        let suggested_vip = suggest_room_host_vip(&room_name, &occupied);
        self.upsert_room(
            None,
            RoomProfileInput {
                label,
                role: RoomRole::Host,
                mode: preferred_mode,
                room_name,
                room_secret,
                peer_uris: Vec::new(),
                use_public_relays: true,
                civ6_addon: false,
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                game_presets: Vec::new(),
                host_virtual_ip: Some(suggested_vip),
            },
        )
        .await
    }

    pub async fn upsert_room(
        &self,
        existing_id: Option<String>,
        input: RoomProfileInput,
    ) -> Result<RoomProfile, String> {
        let room_name = input.room_name.trim().to_string();
        let room_secret = input.room_secret.trim().to_string();
        if room_name.is_empty() || room_name.chars().count() > 64 {
            return Err("房间名称不能为空且最多 64 个字符".into());
        }
        if room_secret.is_empty() || room_secret.chars().count() > 128 {
            return Err("房间密码不能为空且最多 128 个字符".into());
        }
        if crate::models::has_forbidden_control_or_format_chars(&room_name)
            || crate::models::has_forbidden_control_or_format_chars(&room_secret)
        {
            return Err("房间名称或密码不能包含控制字符、换行符或隐藏格式字符".into());
        }
        let label = if input.label.trim().is_empty() {
            room_name.clone()
        } else {
            input.label.trim().to_string()
        };
        if label.chars().count() > 64
            || crate::models::has_forbidden_control_or_format_chars(&label)
        {
            return Err("房间显示名称最多 64 个字符且不能包含控制或隐藏格式字符".into());
        }

        let mut normalized_peers = Vec::new();
        for raw in &input.peer_uris {
            if normalized_peers.len() >= 16 {
                break;
            }
            if !raw.trim().is_empty() {
                normalized_peers.push(normalize_easytier_uri(raw).map_err(|e| e.to_string())?);
            }
        }

        let is_editing = existing_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());

        let host_virtual_ip = input
            .host_virtual_ip
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
            .map(|ip| ip.to_string())
            .or_else(|| {
                if !is_editing && input.role == RoomRole::Host {
                    let occupied = detect_occupied_ipv4_networks();
                    Some(suggest_room_host_vip(&room_name, &occupied))
                } else {
                    None
                }
            });

        let encrypted_secret = self
            .store
            .encrypt_secret(&room_secret)
            .map_err(|e| e.to_string())?;
        let now = Utc::now();
        let id = existing_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        let mut clean_presets = Vec::new();
        for pid in &input.game_presets {
            let trimmed = pid.trim();
            if !trimmed.is_empty() && !clean_presets.iter().any(|x| x == trimmed) {
                clean_presets.push(trimmed.to_string());
            }
        }
        let clean_broadcast_ports =
            crate::config::sanitize_broadcast_ports(&input.broadcast_ports, self.listen_port);

        let stored = StoredRoomProfile {
            id: id.clone(),
            label: label.clone(),
            role: input.role,
            mode: input.mode,
            room_name: room_name.clone(),
            encrypted_secret,
            peer_uris: normalized_peers.clone(),
            use_public_relays: input.use_public_relays,
            civ6_addon: input.civ6_addon,
            broadcast_relay: input.broadcast_relay,
            broadcast_ports: clean_broadcast_ports.clone(),
            game_presets: clean_presets.clone(),
            host_virtual_ip: host_virtual_ip.clone(),
            updated_at: now,
        };

        let all_presets = self.all_game_presets();
        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            if let Some(slot) = cfg.rooms.iter_mut().find(|r| r.id == id) {
                *slot = stored;
                // Only update active_room_id if none is currently selected (never hijack on background edit)
                if cfg.active_room_id.is_none() {
                    cfg.active_room_id = Some(id.clone());
                }
            } else if is_editing {
                return Err("未找到要编辑的房间配置".into());
            } else {
                cfg.rooms.push(stored);
                cfg.active_room_id = Some(id.clone());
            }
            super::sync_preset_port_forwards_for_room(
                &mut cfg.port_forwards,
                Some(id.as_str()),
                &clean_presets,
                &all_presets,
            );
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.broadcast_snapshot().await;

        Ok(RoomProfile {
            id,
            label,
            role: input.role,
            mode: input.mode,
            room_name,
            room_secret,
            peer_uris: normalized_peers,
            use_public_relays: input.use_public_relays,
            civ6_addon: input.civ6_addon,
            broadcast_relay: input.broadcast_relay,
            broadcast_ports: clean_broadcast_ports,
            game_presets: clean_presets,
            host_virtual_ip,
            updated_at: now,
        })
    }

    pub async fn select_room(&self, id: &str) -> Result<(), String> {
        let all_presets = self.all_game_presets();
        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            let Some(room) = cfg.rooms.iter().find(|r| r.id == id).cloned() else {
                return Err("未找到对应的房间配置".into());
            };
            cfg.active_room_id = Some(id.to_string());

            // Ensure this room's preset-managed rules exist under its own `room_id`
            // without touching any other room's rules.
            super::sync_preset_port_forwards_for_room(
                &mut cfg.port_forwards,
                Some(id),
                &room.game_presets,
                &all_presets,
            );
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn delete_room(&self, id: &str) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        let target_room_name = {
            let cfg = self.persisted.read().await;
            cfg.rooms
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.room_name.clone())
        };
        if let Some(ref rname) = target_room_name {
            let slots = self.sessions.read().await.clone();
            for slot in slots {
                let s = slot.info.read().await;
                let matches_room = slot.room_id.as_deref() == Some(id)
                    || (slot.room_id.is_none() && &s.room_name == rname);
                if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting)
                    && matches_room
                {
                    return Err("该房间正在联机中，请先断开联机后再删除".into());
                }
            }
        }

        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            cfg.rooms.retain(|r| r.id != id);
            cfg.port_forwards
                .retain(|r| r.room_id.as_deref() != Some(id));
            if cfg.active_room_id.as_deref() == Some(id) {
                cfg.active_room_id = cfg.rooms.first().map(|r| r.id.clone());
            }
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.broadcast_snapshot().await;
        Ok(())
    }

    /// Generate a shareable `lanlink://v1/...` invite link.
    /// Packs mode (TUN/No-TUN), active game presets, per-room broadcast relay state, optional Civ6 state,
    /// and the fastest/currently connected relay nodes so friends align in one click.
    pub async fn generate_invite(
        &self,
        req: GenerateInviteRequest,
    ) -> Result<GenerateInviteResponse, String> {
        let focused_slot = self.focused_slot().await;
        let session = if let Some(ref slot) = focused_slot {
            slot.info.read().await.clone()
        } else {
            crate::models::ActiveSessionInfo::default()
        };
        let is_ephemeral = focused_slot.as_ref().is_some_and(|s| s.is_ephemeral);
        let all_presets = self.all_game_presets();

        let use_live_session = req.room_id.is_none()
            && focused_slot.is_some()
            && !session.room_name.is_empty()
            && (session.status == SessionStatus::Connected
                || (is_ephemeral && session.status == SessionStatus::Starting));

        if req.room_id.is_none() && is_ephemeral && !use_live_session {
            return Err("当前临时房间尚未连接成功，请待连接就绪后再生成邀请链接".into());
        }

        let (
            room_name,
            room_secret,
            mode,
            host_vip,
            peer_uris,
            civ6_suggested,
            broadcast_suggested,
            broadcast_ports,
            room_presets,
        ) = if use_live_session {
            let slot = focused_slot.as_ref().unwrap();
            let secret = slot.room_secret.read().await.clone();
            let is_civ6_owner =
                self.civ6_owner_session_id.read().await.as_deref() == Some(slot.session_id.as_str());
            let civ6_for_slot = is_civ6_owner && self.civ6.lock().await.is_enabled();
            let bports_for_slot = slot.last_req.read().await.broadcast_ports.clone();
            // Strictly scope invite presets to THIS room / ephemeral session.
            let presets_for_slot = if let Some(ref rid) = slot.room_id {
                let cfg = self.persisted.read().await;
                let mut ids: HashSet<String> = cfg
                    .port_forwards
                    .iter()
                    .filter(|r| r.enabled && r.room_id.as_deref() == Some(rid.as_str()))
                    .filter_map(|r| r.preset_id.clone())
                    .collect();
                if let Some(stored) = cfg.rooms.iter().find(|r| &r.id == rid) {
                    for pid in &stored.game_presets {
                        ids.insert(pid.clone());
                    }
                }
                all_presets
                    .iter()
                    .filter(|p| !p.requires_special_adapter && ids.contains(&p.id))
                    .map(|p| p.id.clone())
                    .collect::<Vec<_>>()
            } else {
                let mut ids: HashSet<String> = slot
                    .ephemeral_port_forwards
                    .read()
                    .await
                    .iter()
                    .filter(|r| r.enabled)
                    .filter_map(|r| r.preset_id.clone())
                    .collect();
                for pid in &slot.last_req.read().await.game_presets {
                    ids.insert(pid.clone());
                }
                all_presets
                    .iter()
                    .filter(|p| !p.requires_special_adapter && ids.contains(&p.id))
                    .map(|p| p.id.clone())
                    .collect::<Vec<_>>()
            };
            let live_bports = if session.broadcast_relay && session.mode == NetworkMode::Tun {
                let bound = self
                    .broadcast_relay
                    .lock()
                    .await
                    .as_ref()
                    .map(|r| r.bound_ports.clone())
                    .unwrap_or_default();
                if !bound.is_empty() {
                    bound
                } else {
                    bports_for_slot
                }
            } else {
                Vec::new()
            };
            (
                session.room_name,
                secret,
                session.mode,
                session.host_virtual_ip,
                session.peer_uris,
                civ6_for_slot,
                session.broadcast_relay && session.mode == NetworkMode::Tun,
                live_bports,
                presets_for_slot,
            )
        } else {
            let cfg = self.persisted.read().await;
            let explicit_id = req.room_id.as_deref().filter(|s| !s.trim().is_empty());
            let stored = if let Some(id) = explicit_id {
                cfg.rooms.iter().find(|r| r.id == id)
            } else if !session.room_name.is_empty() {
                cfg.rooms
                    .iter()
                    .find(|r| r.room_name == session.room_name)
                    .or_else(|| {
                        cfg.active_room_id
                            .as_deref()
                            .and_then(|id| cfg.rooms.iter().find(|r| r.id == id))
                    })
            } else {
                cfg.active_room_id
                    .as_deref()
                    .and_then(|id| cfg.rooms.iter().find(|r| r.id == id))
            }
            .ok_or_else(|| "未找到当前房间配置，请先创建或选择一个房间".to_string())?;
            let matching_slot_host_vip = {
                let slots = self.sessions.read().await.clone();
                let mut matched = None;
                for slot in slots {
                    if slot.room_id.as_deref() == Some(stored.id.as_str()) {
                        let s = slot.info.read().await;
                        if !s.host_virtual_ip.is_empty() {
                            matched = Some(s.host_virtual_ip.clone());
                            break;
                        }
                    }
                }
                matched
            };
            let active_host_vip = matching_slot_host_vip
                .or_else(|| {
                    if explicit_id.is_none()
                        && session.room_name == stored.room_name
                        && !session.host_virtual_ip.is_empty()
                    {
                        Some(session.host_virtual_ip.clone())
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| {
                    stored
                        .host_virtual_ip
                        .clone()
                        .unwrap_or_else(|| HOST_DEFAULT_VIP.to_string())
                });
            let sec = self.store.decrypt_secret(&stored.encrypted_secret).ok();
            let mut uris = stored.peer_uris.clone();

            for r in cfg.relays.iter().filter(|r| !r.is_public && r.enabled) {
                if !uris.contains(&r.uri) {
                    uris.push(r.uri.clone());
                }
            }
            if stored.use_public_relays {
                let mut pubs: Vec<&RelayNode> = cfg
                    .relays
                    .iter()
                    .filter(|r| r.is_public && r.enabled && r.reachable != Some(false))
                    .collect();
                pubs.sort_by(|a, b| {
                    a.last_rtt_ms
                        .unwrap_or(500.0)
                        .partial_cmp(&b.last_rtt_ms.unwrap_or(500.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                for r in pubs.into_iter().take(3) {
                    if !uris.contains(&r.uri) {
                        uris.push(r.uri.clone());
                    }
                }
            }
            let mut preset_ids: HashSet<String> = cfg
                .port_forwards
                .iter()
                .filter(|r| r.enabled && r.room_id.as_deref() == Some(stored.id.as_str()))
                .filter_map(|r| r.preset_id.clone())
                .collect();
            for pid in &stored.game_presets {
                preset_ids.insert(pid.clone());
            }
            let presets = all_presets
                .iter()
                .filter(|p| !p.requires_special_adapter && preset_ids.contains(&p.id))
                .map(|p| p.id.clone())
                .collect::<Vec<_>>();
            (
                stored.room_name.clone(),
                sec,
                stored.mode,
                active_host_vip,
                uris,
                stored.civ6_addon,
                stored.broadcast_relay && stored.mode == NetworkMode::Tun,
                if stored.broadcast_relay && stored.mode == NetworkMode::Tun {
                    stored.broadcast_ports.clone()
                } else {
                    Vec::new()
                },
                presets,
            )
        };

        let payload = InvitePayload {
            version: 1,
            room_name,
            room_secret: if req.include_secret {
                room_secret
            } else {
                None
            },
            peer_uris: if req.include_relays {
                peer_uris
            } else {
                Vec::new()
            },
            recommended_mode: mode,
            host_virtual_ip: host_vip,
            game_presets: room_presets,
            broadcast_relay: broadcast_suggested,
            broadcast_ports,
            civ6_addon_suggested: civ6_suggested,
        };
        let invite_code = encode_invite(&payload).map_err(|e| e.to_string())?;
        Ok(GenerateInviteResponse {
            invite_code,
            payload,
        })
    }
}
