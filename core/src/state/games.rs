use std::net::Ipv4Addr;
use std::sync::Arc;

use crate::easytier::{parse_subnet_prefix, HOST_DEFAULT_VIP};
use crate::lan_broadcast::{LanBroadcastRelay, DEFAULT_BROADCAST_PORTS};
use crate::models::{
    AddPortForwardRequest, NetworkMode, PortForwardRule, PortProtocol, RoomRole, SessionStatus,
};

use super::AppState;

impl AppState {
    /// Returns true if the focused active session (or selected room when idle) uses TUN mode.
    async fn is_effective_tun_mode(&self) -> bool {
        if let Some(slot) = self.focused_slot().await {
            let s = slot.info.read().await;
            if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting) {
                return s.mode == NetworkMode::Tun;
            }
        }
        let cfg = self.persisted.read().await;
        cfg.active_room_id
            .as_deref()
            .and_then(|id| cfg.rooms.iter().find(|r| r.id == id))
            .map(|r| r.mode == NetworkMode::Tun)
            .unwrap_or(cfg.settings.preferred_mode == NetworkMode::Tun)
    }

    /// Atomically enable or disable a built-in game preset for the focused room (or active room when idle):
    /// - Adds/removes all linked port forwards scoped strictly to that room
    /// - Optionally enables LAN broadcast relay when the game uses LAN discovery
    /// - Performs a single seamless hot-reload if that room is currently connected in No-TUN mode.
    pub async fn toggle_game_preset(
        self: &Arc<Self>,
        preset_id: &str,
        enable: bool,
    ) -> Result<bool, String> {
        self.toggle_game_preset_for_room(preset_id, enable, None)
            .await
    }

    pub async fn toggle_game_preset_for_room(
        self: &Arc<Self>,
        preset_id: &str,
        enable: bool,
        room_id_override: Option<&str>,
    ) -> Result<bool, String> {
        self.toggle_game_preset_for_target(preset_id, enable, room_id_override, None)
            .await
    }

    pub async fn toggle_game_preset_for_target(
        self: &Arc<Self>,
        preset_id: &str,
        enable: bool,
        room_id_override: Option<&str>,
        session_id_override: Option<&str>,
    ) -> Result<bool, String> {
        let presets = self.all_game_presets();
        let preset = presets
            .into_iter()
            .find(|p| p.id == preset_id)
            .ok_or_else(|| format!("未找到游戏预设: {preset_id}"))?;

        let explicit_room_id = room_id_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let explicit_session_id = session_id_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // Target explicit live session (if still alive) first, else explicit room, else focused live session, else active_room_id.
        let explicit_slot = if let Some(ref sid) = explicit_session_id {
            self.find_slot(Some(sid.as_str())).await
        } else {
            None
        };
        let focused_slot = if explicit_slot.is_some() {
            explicit_slot.clone()
        } else {
            self.focused_slot().await
        };
        let is_ephemeral_target = explicit_room_id.is_none()
            && focused_slot
                .as_ref()
                .is_some_and(|s| s.room_id.is_none());

        let (changed, target_reload_sid, target_slot_for_broadcast, target_room_id_for_broadcast) =
            if is_ephemeral_target {
            let slot = focused_slot.as_ref().unwrap();
            let mut changed = false;
            {
                let mut rules = slot.ephemeral_port_forwards.write().await;
                if enable {
                    for port in &preset.ports {
                        let exists = rules.iter().any(|r| {
                            r.preset_id.as_deref() == Some(preset_id)
                                && r.remote_port == port.port
                                && r.protocol == port.protocol
                        });
                        if !exists {
                            rules.push(PortForwardRule {
                                id: uuid::Uuid::new_v4().to_string(),
                                name: format!("{} ({})", preset.name_zh, port.label),
                                protocol: port.protocol,
                                local_port: port.port,
                                remote_port: port.port,
                                enabled: true,
                                preset_id: Some(preset.id.clone()),
                                room_id: None,
                                remote_ip: None,
                            });
                            changed = true;
                        }
                    }
                } else {
                    let before = rules.len();
                    // Only remove rules explicitly belonging to this preset (never delete manual
                    // user rules that happen to share a name prefix or port).
                    rules.retain(|r| r.preset_id.as_deref() != Some(preset_id));
                    if rules.len() != before {
                        changed = true;
                    }
                }
            }
            {
                let mut lr = slot.last_req.write().await;
                if enable {
                    if !lr.game_presets.iter().any(|p| p == preset_id)
                        && lr.game_presets.len() < super::MAX_GAME_PRESETS
                    {
                        lr.game_presets.push(preset_id.to_string());
                        changed = true;
                    }
                } else {
                    let before = lr.game_presets.len();
                    lr.game_presets.retain(|p| p != preset_id);
                    if lr.game_presets.len() != before {
                        changed = true;
                    }
                }
            }
            (
                changed,
                Some(slot.session_id.clone()),
                Some(Arc::clone(slot)),
                None,
            )
        } else {
            let target_room_id_opt = explicit_room_id
                .or_else(|| focused_slot.as_ref().and_then(|s| s.room_id.clone()));

            let (changed, effective_room_id) = self
                .mutate_persisted_opt(|cfg| {
                    let effective_room_id = target_room_id_opt
                        .clone()
                        .or_else(|| cfg.active_room_id.clone());
                    let rid_ref = effective_room_id.as_deref();
                    if enable {
                        let mut added = false;
                        for port in &preset.ports {
                            let exists = cfg.port_forwards.iter().any(|r| {
                                r.room_id.as_deref() == rid_ref
                                    && r.preset_id.as_deref() == Some(preset_id)
                                    && r.remote_port == port.port
                                    && r.protocol == port.protocol
                            });
                            if !exists {
                                cfg.port_forwards.push(PortForwardRule {
                                    id: uuid::Uuid::new_v4().to_string(),
                                    name: format!("{} ({})", preset.name_zh, port.label),
                                    protocol: port.protocol,
                                    local_port: port.port,
                                    remote_port: port.port,
                                    enabled: true,
                                    preset_id: Some(preset.id.clone()),
                                    room_id: effective_room_id.clone(),
                                    remote_ip: None,
                                });
                                added = true;
                            }
                        }
                        if let Some(ref active_id) = effective_room_id {
                            if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == active_id) {
                                if !room.game_presets.iter().any(|p| p == preset_id)
                                    && room.game_presets.len() < super::MAX_GAME_PRESETS
                                {
                                    room.game_presets.push(preset_id.to_string());
                                    added = true;
                                }
                            }
                        }
                        Ok(((added, effective_room_id), added))
                    } else {
                        let before = cfg.port_forwards.len();
                        cfg.port_forwards.retain(|r| {
                            if r.room_id.as_deref() != rid_ref {
                                return true;
                            }
                            r.preset_id.as_deref() != Some(preset_id)
                        });
                        let mut removed = cfg.port_forwards.len() != before;
                        if let Some(ref active_id) = effective_room_id {
                            if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == active_id) {
                                let room_before = room.game_presets.len();
                                room.game_presets.retain(|p| p != preset_id);
                                if room.game_presets.len() != room_before {
                                    removed = true;
                                }
                            }
                        }
                        Ok(((removed, effective_room_id), removed))
                    }
                })
                .await?;

            // Find live slots matching this saved room so `last_req.game_presets` & No-TUN reload stay
            // synced with the authoritative persisted room preset list.
            let matching_slots: Vec<_> = if let Some(ref rid) = effective_room_id {
                let slots = self.sessions.read().await;
                slots
                    .iter()
                    .filter(|s| s.room_id.as_deref() == Some(rid.as_str()))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            if !matching_slots.is_empty() {
                let latest_presets = if let Some(ref rid) = effective_room_id {
                    self.persisted
                        .read()
                        .await
                        .rooms
                        .iter()
                        .find(|r| &r.id == rid)
                        .map(|r| r.game_presets.clone())
                } else {
                    None
                };
                if let Some(presets) = latest_presets {
                    for slot in &matching_slots {
                        slot.last_req.write().await.game_presets = presets.clone();
                    }
                }
            }
            let matching_slot = explicit_session_id
                .as_deref()
                .and_then(|sid| matching_slots.iter().find(|s| s.session_id == sid).cloned())
                .or_else(|| matching_slots.first().cloned());
            let reload_sid = matching_slot.as_ref().map(|s| s.session_id.clone());
            (changed, reload_sid, matching_slot, effective_room_id)
        };

        if enable {
            if let Some(bport) = preset.broadcast_port {
                // Only auto-enable THIS preset's broadcast port on the target room (never inject unrelated 4445!).
                if let Some(ref slot) = target_slot_for_broadcast {
                    let (slot_status, slot_mode) = {
                        let s = slot.info.read().await;
                        (s.status, s.mode)
                    };
                    let is_target_tun = if matches!(
                        slot_status,
                        SessionStatus::Connected | SessionStatus::Starting
                    ) {
                        slot_mode == NetworkMode::Tun
                    } else {
                        self.is_effective_tun_mode().await
                    };
                    if is_target_tun {
                        let mut ports = {
                            let lr = slot.last_req.read().await;
                            if lr.broadcast_relay {
                                lr.broadcast_ports.clone()
                            } else {
                                Vec::new()
                            }
                        };
                        if !ports.contains(&bport) {
                            ports.push(bport);
                        }
                        if let Err(e) = self
                            .toggle_broadcast_relay(true, Some(ports), Some(slot.session_id.as_str()))
                            .await
                        {
                            self.append_log(
                                "warn",
                                "broadcast",
                                format!("联动开启广播转发跳过: {e}"),
                            )
                            .await;
                        }
                    }
                } else if let Some(ref rid) = target_room_id_for_broadcast {
                    // Target room is NOT currently live: mutate ONLY that saved room's broadcast config,
                    // never falling back to `toggle_broadcast_relay(..., None)` which would hijack another focused room!
                    let rid_owned = rid.clone();
                    let listen_port = self.listen_port;
                    let _ = self
                        .mutate_persisted_opt(|cfg| {
                            let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == rid_owned) else {
                                return Ok(((), false));
                            };
                            if room.mode != NetworkMode::Tun {
                                return Ok(((), false));
                            }
                            let mut ports = if room.broadcast_relay {
                                room.broadcast_ports.clone()
                            } else {
                                Vec::new()
                            };
                            if !ports.contains(&bport) {
                                ports.push(bport);
                            }
                            let clean = crate::config::sanitize_broadcast_ports(&ports, listen_port);
                            if clean.is_empty() {
                                return Ok(((), false));
                            }
                            room.broadcast_relay = true;
                            room.broadcast_ports = clean;
                            room.updated_at = chrono::Utc::now();
                            Ok(((), true))
                        })
                        .await;
                }
            }
            self.append_log(
                "ok",
                "games",
                format!("已启用游戏预设「{}」并联动端口转发", preset.name_zh),
            )
            .await;
        } else {
            if let Some(bport) = preset.broadcast_port {
                // Clean up the broadcast port auto-added by this preset if no other enabled preset
                // in the same room still requires it.
                let all_presets = self.all_game_presets();
                if let Some(ref slot) = target_slot_for_broadcast {
                    let (other_needs_port, current_enabled, current_ports) = {
                        let lr = slot.last_req.read().await;
                        let needed = lr.game_presets.iter().any(|pid| {
                            pid != preset_id
                                && all_presets
                                    .iter()
                                    .find(|p| p.id == *pid)
                                    .and_then(|p| p.broadcast_port)
                                    == Some(bport)
                        });
                        (needed, lr.broadcast_relay, lr.broadcast_ports.clone())
                    };
                    if !other_needs_port && current_enabled && current_ports.contains(&bport) {
                        let remaining: Vec<u16> = current_ports
                            .into_iter()
                            .filter(|&p| p != bport)
                            .collect();
                        if remaining.is_empty() {
                            let _ = self
                                .toggle_broadcast_relay(false, None, Some(slot.session_id.as_str()))
                                .await;
                        } else {
                            let _ = self
                                .toggle_broadcast_relay(
                                    true,
                                    Some(remaining),
                                    Some(slot.session_id.as_str()),
                                )
                                .await;
                        }
                    }
                } else if let Some(ref rid) = target_room_id_for_broadcast {
                    // Target room is disconnected: update ONLY that room's persisted broadcast config.
                    let rid_owned = rid.clone();
                    let preset_id_owned = preset_id.to_string();
                    let _ = self
                        .mutate_persisted_opt(|cfg| {
                            let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == rid_owned) else {
                                return Ok(((), false));
                            };
                            let needed = room.game_presets.iter().any(|pid| {
                                pid != &preset_id_owned
                                    && all_presets
                                        .iter()
                                        .find(|p| p.id == *pid)
                                        .and_then(|p| p.broadcast_port)
                                        == Some(bport)
                            });
                            if needed || !room.broadcast_relay || !room.broadcast_ports.contains(&bport)
                            {
                                return Ok(((), false));
                            }
                            room.broadcast_ports.retain(|&p| p != bport);
                            if room.broadcast_ports.is_empty() {
                                room.broadcast_relay = false;
                            }
                            room.updated_at = chrono::Utc::now();
                            Ok(((), true))
                        })
                        .await;
                }
            }
            self.append_log(
                "info",
                "games",
                format!("已关闭游戏预设「{}」并清理联动端口", preset.name_zh),
            )
            .await;
        }

        self.broadcast_snapshot().await;
        if changed {
            if let Some(ref sid) = target_reload_sid {
                self.hot_reload_session_slot(
                    sid,
                    &format!(
                        "{}游戏预设「{}」",
                        if enable { "开启" } else { "关闭" },
                        preset.name_zh
                    ),
                    true,
                )
                .await;
            }
        }
        Ok(changed)
    }

    pub async fn add_port_forward(
        self: &Arc<Self>,
        req: AddPortForwardRequest,
    ) -> Result<PortForwardRule, String> {
        if req.local_port == 0 || req.remote_port == 0 {
            return Err("端口号必须在 1~65535 之间".into());
        }
        if req.local_port == self.listen_port {
            return Err(format!(
                "本地端口 {} 为 LanLink 内核服务端口，不能用于游戏端口映射",
                self.listen_port
            ));
        }
        if crate::config::is_reserved_local_port(req.local_port, self.listen_port) {
            return Err(format!(
                "本地端口 {} 为系统/内部保留端口，请更换其他本地端口",
                req.local_port
            ));
        }
        let name = if req.name.trim().is_empty() {
            format!("Port {}", req.remote_port)
        } else {
            req.name.trim().to_string()
        };
        if name.chars().count() > 64
            || crate::models::has_forbidden_control_or_format_chars(&name)
        {
            return Err("映射名称最多 64 个字符且不能包含控制或隐藏格式字符".into());
        }

        let clean_remote_ip = match req
            .remote_ip
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            None => None,
            Some(raw_ip) => {
                let parsed: std::net::Ipv4Addr = raw_ip
                    .parse()
                    .map_err(|_| format!("目标设备 IP `{raw_ip}` 格式无效（请填写内网 IPv4，如 10.144.144.10）"))?;
                if !parsed.is_private() || crate::network::is_proxy_fake_ipv4(parsed) {
                    return Err(format!("目标设备 IP `{raw_ip}` 必须是私有内网 IPv4 地址"));
                }
                Some(parsed.to_string())
            }
        };

        let explicit_room_id = req
            .room_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let focused_slot = self.focused_slot().await;
        let is_ephemeral_target = explicit_room_id.is_none()
            && focused_slot
                .as_ref()
                .is_some_and(|s| s.room_id.is_none());

        if is_ephemeral_target {
            let slot = focused_slot.as_ref().unwrap();
            let rule = PortForwardRule {
                id: uuid::Uuid::new_v4().to_string(),
                name,
                protocol: req.protocol,
                local_port: req.local_port,
                remote_port: req.remote_port,
                enabled: true,
                preset_id: req.preset_id,
                room_id: None,
                remote_ip: clean_remote_ip.clone(),
            };
            {
                let mut rules = slot.ephemeral_port_forwards.write().await;
                if rules.len() >= 64 {
                    return Err("当前房间端口映射规则数量已达上限（最多 64 条）".into());
                }
                let conflicts = rules.iter().any(|existing| {
                    existing.enabled
                        && existing.local_port == rule.local_port
                        && (existing.protocol == PortProtocol::Both
                            || rule.protocol == PortProtocol::Both
                            || existing.protocol == rule.protocol)
                });
                if conflicts {
                    return Err(format!(
                        "本地端口 {} 在当前房间已被另一条规则占用，请先删除或更换本地端口",
                        rule.local_port
                    ));
                }
                let active_bound_conflict = slot
                    .bound_notun_ports
                    .read()
                    .await
                    .iter()
                    .any(|&(proto, p)| {
                        p == rule.local_port && super::protocols_overlap(proto, rule.protocol)
                    });
                if active_bound_conflict {
                    return Err(format!(
                        "本地端口 {} 已被当前房间的隧道端口占用，请更换其他本地端口",
                        rule.local_port
                    ));
                }
                rules.push(rule.clone());
            }
            self.broadcast_snapshot().await;
            self.hot_reload_session_slot(&slot.session_id, "新增端口映射规则", true)
                .await;
            return Ok(rule);
        }

        let target_room_id = explicit_room_id
            .or_else(|| focused_slot.as_ref().and_then(|s| s.room_id.clone()));

        // Reject saved-room forwards that collide with an already-bound No-TUN tunnel port
        // (including the Civ VI tunnel reservation) on any live slot of the target room.
        let effective_room_for_bounds = match &target_room_id {
            Some(rid) => Some(rid.clone()),
            None => self.persisted.read().await.active_room_id.clone(),
        };
        let active_bound_conflict = {
            let slots = self.sessions.read().await.clone();
            let mut conflict = false;
            for slot in slots {
                if slot.room_id != effective_room_for_bounds {
                    continue;
                }
                let bound = slot.bound_notun_ports.read().await;
                if bound.iter().any(|&(proto, p)| {
                    p == req.local_port && super::protocols_overlap(proto, req.protocol)
                }) {
                    conflict = true;
                    break;
                }
            }
            conflict
        };
        if active_bound_conflict {
            return Err(format!(
                "本地端口 {} 已被当前房间的隧道端口占用，请更换其他本地端口",
                req.local_port
            ));
        }

        let (rule, effective_room_id) = self
            .mutate_persisted(|cfg| {
                let effective_room_id = target_room_id.or_else(|| cfg.active_room_id.clone());
                let rid_ref = effective_room_id.as_deref();
                let room_rule_count = cfg
                    .port_forwards
                    .iter()
                    .filter(|r| r.room_id.as_deref() == rid_ref)
                    .count();
                if room_rule_count >= 64 {
                    return Err("当前房间端口映射规则数量已达上限（最多 64 条）".into());
                }
                let conflicts = cfg.port_forwards.iter().any(|existing| {
                    existing.room_id.as_deref() == rid_ref
                        && existing.enabled
                        && existing.local_port == req.local_port
                        && (existing.protocol == PortProtocol::Both
                            || req.protocol == PortProtocol::Both
                            || existing.protocol == req.protocol)
                });
                if conflicts {
                    return Err(format!(
                        "本地端口 {} 在当前房间已被另一条规则占用，请先删除或更换本地端口",
                        req.local_port
                    ));
                }
                let rule = PortForwardRule {
                    id: uuid::Uuid::new_v4().to_string(),
                    name,
                    protocol: req.protocol,
                    local_port: req.local_port,
                    remote_port: req.remote_port,
                    enabled: true,
                    preset_id: req.preset_id.clone(),
                    room_id: effective_room_id.clone(),
                    remote_ip: clean_remote_ip,
                };
                cfg.port_forwards.push(rule.clone());
                if let (Some(ref rid), Some(ref pid)) = (&effective_room_id, &req.preset_id) {
                    if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                        if !room.game_presets.iter().any(|p| p == pid)
                            && room.game_presets.len() < super::MAX_GAME_PRESETS
                        {
                            room.game_presets.push(pid.clone());
                        }
                    }
                }
                Ok((rule, effective_room_id))
            })
            .await?;
        self.broadcast_snapshot().await;

        let live_slot = if let Some(ref rid) = effective_room_id {
            self.sessions
                .read()
                .await
                .iter()
                .find(|s| s.room_id.as_deref() == Some(rid.as_str()))
                .cloned()
        } else {
            None
        };
        if let Some(ref slot) = live_slot {
            let latest_presets = if let Some(ref rid) = effective_room_id {
                self.persisted
                    .read()
                    .await
                    .rooms
                    .iter()
                    .find(|r| &r.id == rid)
                    .map(|r| r.game_presets.clone())
            } else {
                None
            };
            if let Some(presets) = latest_presets {
                slot.last_req.write().await.game_presets = presets;
            }
        }
        if let Some(slot) = live_slot {
            self.hot_reload_session_slot(&slot.session_id, "新增端口映射规则", true)
                .await;
        }
        Ok(rule)
    }

    pub async fn remove_port_forward(self: &Arc<Self>, id: &str) -> Result<(), String> {
        // First check active ephemeral session slots
        let slots = self.sessions.read().await.clone();
        for slot in slots {
            if slot.room_id.is_none() {
                let mut removed_preset: Option<String> = None;
                let removed = {
                    let mut rules = slot.ephemeral_port_forwards.write().await;
                    if let Some(pos) = rules.iter().position(|r| r.id == id) {
                        let r = rules.remove(pos);
                        if let Some(ref pid) = r.preset_id {
                            if !rules.iter().any(|x| x.preset_id.as_deref() == Some(pid.as_str())) {
                                removed_preset = Some(pid.clone());
                            }
                        }
                        true
                    } else {
                        false
                    }
                };
                if removed {
                    if let Some(pid) = removed_preset {
                        slot.last_req.write().await.game_presets.retain(|p| p != &pid);
                    }
                    self.broadcast_snapshot().await;
                    self.hot_reload_session_slot(&slot.session_id, "删除端口映射规则", true)
                        .await;
                    return Ok(());
                }
            }
        }

        let affected_room_id = self
            .mutate_persisted(|cfg| {
                let removed_rule = cfg
                    .port_forwards
                    .iter()
                    .position(|r| r.id == id)
                    .map(|pos| cfg.port_forwards.remove(pos));
                if removed_rule.is_none() {
                    return Err("未找到对应的端口映射规则".into());
                }
                let affected_room_id = removed_rule.as_ref().and_then(|r| r.room_id.clone());
                if let Some(ref rule) = removed_rule {
                    if let (Some(ref rid), Some(ref pid)) = (&rule.room_id, &rule.preset_id) {
                        let still_has_preset = cfg.port_forwards.iter().any(|x| {
                            x.room_id.as_deref() == Some(rid.as_str())
                                && x.preset_id.as_deref() == Some(pid.as_str())
                        });
                        if !still_has_preset {
                            if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                                room.game_presets.retain(|p| p != pid);
                            }
                        }
                    }
                }
                Ok(affected_room_id)
            })
            .await?;
        self.broadcast_snapshot().await;

        let reload_sid = if let Some(ref rid) = affected_room_id {
            let live_slot = self
                .sessions
                .read()
                .await
                .iter()
                .find(|s| s.room_id.as_deref() == Some(rid.as_str()))
                .cloned();
            if let Some(slot) = live_slot {
                // Keep `last_req.game_presets` aligned with persisted room presets so hot-reload
                // never regenerates the preset whose last forward rule was just removed.
                let latest_presets = self
                    .persisted
                    .read()
                    .await
                    .rooms
                    .iter()
                    .find(|r| r.id == *rid)
                    .map(|r| r.game_presets.clone());
                if let Some(presets) = latest_presets {
                    slot.last_req.write().await.game_presets = presets;
                }
                Some(slot.session_id.clone())
            } else {
                None
            }
        } else {
            None
        };
        if let Some(sid) = reload_sid {
            self.hot_reload_session_slot(&sid, "删除端口映射规则", true)
                .await;
        }
        Ok(())
    }

    pub async fn toggle_broadcast_relay(
        &self,
        enable: bool,
        custom_ports: Option<Vec<u16>>,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        let target_slot = self.find_slot(session_id).await;
        if session_id.is_some() && target_slot.is_none() {
            return Err("目标会话已结束，请刷新后重试".into());
        }
        let is_target_tun = if let Some(ref slot) = target_slot {
            slot.info.read().await.mode == NetworkMode::Tun
        } else {
            self.is_effective_tun_mode().await
        };
        if enable && !is_target_tun {
            return Err(
                "局域网广播转发仅在虚拟局域网 (TUN) 模式下生效，请先切换为 TUN 模式".into(),
            );
        }

        let sanitized_custom = custom_ports
            .as_ref()
            .map(|cp| crate::config::sanitize_broadcast_ports(cp, self.listen_port));
        if custom_ports.is_some()
            && sanitized_custom
                .as_ref()
                .is_some_and(|clean| clean.is_empty())
        {
            return Err(
                "请提供有效的非保留 UDP 广播端口（1024~65535，排除 1900/5353/17892）".into(),
            );
        }

        let connected_tun_slot = match target_slot {
            Some(ref slot) => {
                let s = slot.info.read().await;
                (s.status == SessionStatus::Connected && s.mode == NetworkMode::Tun)
                    .then(|| Arc::clone(slot))
            }
            None => None,
        };

        // Pre-validate effective broadcast ports BEFORE mutating `persisted` or `slot.last_req`
        // so returning `Err` when all requested ports overlap Civ VI service ports leaves zero side effects!
        let prevalidated_live_ports = if enable {
            if let Some(ref slot) = connected_tun_slot {
                let room_saved_ports = slot.last_req.read().await.broadcast_ports.clone();
                let source_ports = sanitized_custom
                    .clone()
                    .filter(|p| !p.is_empty())
                    .or_else(|| (!room_saved_ports.is_empty()).then_some(room_saved_ports))
                    .unwrap_or_else(|| DEFAULT_BROADCAST_PORTS.to_vec());
                let slot_civ6_addon = slot.info.read().await.civ6_addon;
                let civ6_running_on_host =
                    slot_civ6_addon || self.civ6.lock().await.is_enabled();
                let ports = super::effective_broadcast_ports_for_room(
                    &source_ports,
                    self.listen_port,
                    civ6_running_on_host,
                );
                if ports.is_empty() {
                    return Err(
                        "请至少提供一个有效的非保留 UDP 广播端口（1024~65535；启用文明 6 插件时将自动避让 62900-62903/62056）".into(),
                    );
                }
                Some(ports)
            } else {
                None
            }
        } else {
            None
        };

        // Persist per-room broadcast relay flag on the target room profile (never as a global switch!)
        let target_room_id = if let Some(ref slot) = target_slot {
            slot.room_id.clone()
        } else {
            self.persisted.read().await.active_room_id.clone()
        };
        // Backup original persisted/live broadcast ports BEFORE overwriting so a failed first
        // enable (or cross-room switch) can roll them back instead of saving unstarted ports.
        let prev_persisted_broadcast_ports: Option<Vec<u16>> = if let Some(ref rid) = target_room_id {
            self.persisted
                .read()
                .await
                .rooms
                .iter()
                .find(|r| &r.id == rid)
                .map(|r| r.broadcast_ports.clone())
        } else {
            None
        };
        let prev_slot_broadcast_ports: Option<Vec<u16>> = if let Some(ref slot) = target_slot {
            Some(slot.last_req.read().await.broadcast_ports.clone())
        } else {
            None
        };
        if let Some(ref rid) = target_room_id {
            self.mutate_persisted(|cfg| {
                if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                    room.broadcast_relay = enable;
                    if let Some(ref clean) = sanitized_custom {
                        room.broadcast_ports = clean.clone();
                    }
                }
                Ok(())
            })
            .await?;
        }
        if let Some(ref slot) = target_slot {
            let mut lr = slot.last_req.write().await;
            lr.broadcast_relay = enable;
            if let Some(ref clean) = sanitized_custom {
                lr.broadcast_ports = clean.clone();
            }
        }

        if enable {
            let Some(slot) = connected_tun_slot else {
                // Only stop a live relay if THIS target slot owns it (or no sessions exist at all).
                // Never kill another connected room's live broadcast relay!
                let active_count = self.sessions.read().await.len();
                let current_owner = self.broadcast_owner_session_id.read().await.clone();
                let should_stop = active_count == 0
                    || target_slot
                        .as_ref()
                        .is_some_and(|s| current_owner.as_deref() == Some(s.session_id.as_str()));
                if should_stop {
                    let mut guard = self.broadcast_relay.lock().await;
                    if let Some(mut existing) = guard.take() {
                        existing.stop();
                    }
                    drop(guard);
                    *self.broadcast_owner_session_id.write().await = None;
                }
                self.append_log(
                    "info",
                    "broadcast",
                    "已为当前房间开启局域网广播转发（TUN 联机启动后自动生效）",
                )
                .await;
                self.broadcast_snapshot().await;
                return Ok(());
            };
            let ports = prevalidated_live_ports.unwrap_or_else(|| DEFAULT_BROADCAST_PORTS.to_vec());
            let (local_vip, subnet_prefix) = {
                let s = slot.info.read().await;
                let prefix = parse_subnet_prefix(if s.host_virtual_ip.is_empty() {
                    HOST_DEFAULT_VIP
                } else {
                    &s.host_virtual_ip
                });
                let vip = s
                    .virtual_ip
                    .parse::<Ipv4Addr>()
                    .unwrap_or(Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 1));
                (vip, prefix)
            };
            // Capture previous owner context before stopping so failure restores the REAL previous owner!
            let prev_owner_id = self.broadcast_owner_session_id.read().await.clone();
            let prev_owner_restore = if let Some(ref oid) = prev_owner_id {
                if let Some(prev_slot) = self.find_slot(Some(oid)).await {
                    let s = prev_slot.info.read().await;
                    let prefix = parse_subnet_prefix(if s.host_virtual_ip.is_empty() {
                        HOST_DEFAULT_VIP
                    } else {
                        &s.host_virtual_ip
                    });
                    let vip = s
                        .virtual_ip
                        .parse::<Ipv4Addr>()
                        .unwrap_or(Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 1));
                    Some((prev_slot.peer_vips_shared.clone(), vip, prefix))
                } else {
                    None
                }
            } else {
                None
            };

            let mut guard = self.broadcast_relay.lock().await;
            let prev_ports = guard.as_ref().map(|r| r.ports.clone());
            if let Some(mut existing) = guard.take() {
                existing.stop();
            }
            let relay = match LanBroadcastRelay::start(
                ports.clone(),
                slot.peer_vips_shared.clone(),
                local_vip,
                subnet_prefix,
                self.listen_port,
            ) {
                Ok(r) => r,
                Err(e) => {
                    let mut restored_same_slot = false;
                    let mut restored_ports_vec: Option<Vec<u16>> = None;
                    if let (Some(old_ports), Some((old_peers, old_vip, old_prefix))) = (
                        prev_ports.filter(|p| !p.is_empty()),
                        prev_owner_restore,
                    ) {
                        if let Ok(restored) = LanBroadcastRelay::start(
                            old_ports.clone(),
                            old_peers,
                            old_vip,
                            old_prefix,
                            self.listen_port,
                        ) {
                            *guard = Some(restored);
                            restored_same_slot =
                                prev_owner_id.as_deref() == Some(slot.session_id.as_str());
                            restored_ports_vec = Some(old_ports);
                        }
                    }
                    drop(guard);
                    if restored_same_slot {
                        // Restore previous running broadcast state & ports on this same slot.
                        if let Some(ref old_p) = restored_ports_vec {
                            slot.last_req.write().await.broadcast_ports = old_p.clone();
                        }
                        slot.last_req.write().await.broadcast_relay = true;
                        slot.info.write().await.broadcast_relay = true;
                        if let Some(ref rid) = target_room_id {
                            let _ = self
                                .mutate_persisted(|cfg| {
                                    if let Some(room) =
                                        cfg.rooms.iter_mut().find(|r| &r.id == rid)
                                    {
                                        room.broadcast_relay = true;
                                        if let Some(ref old_p) = restored_ports_vec {
                                            room.broadcast_ports = old_p.clone();
                                        }
                                    }
                                    Ok(())
                                })
                                .await;
                        }
                    } else {
                        // Clear stale owner if restoration failed completely
                        if restored_ports_vec.is_none() {
                            *self.broadcast_owner_session_id.write().await = None;
                            if let Some(prev_oid) = prev_owner_id.as_deref() {
                                if prev_oid != slot.session_id {
                                    if let Some(prev_slot) = self.find_slot(Some(prev_oid)).await {
                                        prev_slot.info.write().await.broadcast_relay = false;
                                    }
                                    *self.suspended_broadcast_owner_session_id.write().await =
                                        Some(prev_oid.to_string());
                                }
                            }
                        }
                        {
                            let mut lr = slot.last_req.write().await;
                            lr.broadcast_relay = false;
                            if let Some(ref old_ports) = prev_slot_broadcast_ports {
                                lr.broadcast_ports = old_ports.clone();
                            }
                        }
                        slot.info.write().await.broadcast_relay = false;
                        if let Some(ref rid) = target_room_id {
                            let _ = self
                                .mutate_persisted(|cfg| {
                                    if let Some(room) =
                                        cfg.rooms.iter_mut().find(|r| &r.id == rid)
                                    {
                                        room.broadcast_relay = false;
                                        if let Some(ref old_ports) = prev_persisted_broadcast_ports
                                        {
                                            room.broadcast_ports = old_ports.clone();
                                        }
                                    }
                                    Ok(())
                                })
                                .await;
                        }
                    }
                    self.broadcast_snapshot().await;
                    return Err(e);
                }
            };
            let bound = relay.bound_ports.clone();
            let failed = relay.failed_ports.clone();
            *guard = Some(relay);
            drop(guard);

            // Clear live ownership flag on any previous owner slot (preserve its `last_req` preference for handoff!)
            if let Some(prev_owner) = prev_owner_id {
                if prev_owner != slot.session_id {
                    if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                        prev_slot.info.write().await.broadcast_relay = false;
                    }
                }
            }
            *self.broadcast_owner_session_id.write().await = Some(slot.session_id.clone());
            *self.suspended_broadcast_owner_session_id.write().await = None;
            slot.info.write().await.broadcast_relay = true;

            if failed.is_empty() {
                let bound_str = bound
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join("、");
                self.append_log(
                    "ok",
                    "broadcast",
                    format!("已为房间「{}」开启局域网广播转发（端口：{bound_str}）", slot.label),
                )
                .await;
            } else {
                let bound_str = bound
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join("、");
                let failed_str = failed
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join("、");
                self.append_log(
                    "warn",
                    "broadcast",
                    format!(
                        "已为房间「{}」开启局域网广播转发（正常：{bound_str}，占用跳过：{failed_str}）",
                        slot.label
                    ),
                )
                .await;
            }
        } else {
            let should_stop_live = match (
                &target_slot,
                self.broadcast_owner_session_id.read().await.as_deref(),
            ) {
                (Some(slot), Some(owner)) => owner == slot.session_id,
                (None, None) => true,
                _ => false,
            };
            if should_stop_live {
                let mut guard = self.broadcast_relay.lock().await;
                if let Some(mut existing) = guard.take() {
                    existing.stop();
                }
                drop(guard);
                *self.broadcast_owner_session_id.write().await = None;
            }
            if let Some(ref slot) = target_slot {
                slot.info.write().await.broadcast_relay = false;
            }
            self.append_log("info", "broadcast", "已关闭当前房间的局域网广播转发")
                .await;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    /// Reconcile the live generic LAN broadcast relay whenever Civ VI add-on is enabled on
    /// this host (even if a DIFFERENT concurrent room currently owns the broadcast relay),
    /// because local wildcard UDP sockets share the host's `62900..=62903`/`62056` port space.
    pub(crate) async fn reconcile_broadcast_relay_for_civ6(&self) {
        let Some(owner_sid) = self.broadcast_owner_session_id.read().await.clone() else {
            return;
        };
        let Some(owner_slot) = self.find_slot(Some(owner_sid.as_str())).await else {
            return;
        };
        let (local_vip, subnet_prefix) = {
            let s = owner_slot.info.read().await;
            let prefix = parse_subnet_prefix(if s.host_virtual_ip.is_empty() {
                HOST_DEFAULT_VIP
            } else {
                &s.host_virtual_ip
            });
            let vip = s
                .virtual_ip
                .parse::<Ipv4Addr>()
                .unwrap_or(Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 1));
            (vip, prefix)
        };
        let mut guard = self.broadcast_relay.lock().await;
        let has_conflict = guard.as_ref().is_some_and(|r| {
            r.ports
                .iter()
                .chain(r.bound_ports.iter())
                .any(|&p| crate::adapters::civ6::detector::is_civ6_service_port(p))
        });
        if !has_conflict {
            return;
        }
        let prev_ports = guard
            .as_ref()
            .map(|r| r.ports.clone())
            .unwrap_or_default();
        if let Some(mut existing) = guard.take() {
            existing.stop();
        }
        let filtered =
            super::effective_broadcast_ports_for_room(&prev_ports, self.listen_port, true);
        if filtered.is_empty() {
            drop(guard);
            *self.broadcast_owner_session_id.write().await = None;
            *self.suspended_broadcast_owner_session_id.write().await = Some(owner_sid);
            owner_slot.info.write().await.broadcast_relay = false;
            self.append_log(
                "info",
                "broadcast",
                "已为文明 6 专属插件自动暂停占用 62900-62903/62056 的通用广播转发",
            )
            .await;
            return;
        }
        match LanBroadcastRelay::start(
            filtered.clone(),
            owner_slot.peer_vips_shared.clone(),
            local_vip,
            subnet_prefix,
            self.listen_port,
        ) {
            Ok(relay) => {
                *guard = Some(relay);
                drop(guard);
                self.append_log(
                    "info",
                    "broadcast",
                    format!(
                        "通用广播转发已自动避让文明 6 端口，继续监听端口: {:?}",
                        filtered
                    ),
                )
                .await;
            }
            Err(e) => {
                drop(guard);
                *self.broadcast_owner_session_id.write().await = None;
                *self.suspended_broadcast_owner_session_id.write().await = Some(owner_sid);
                owner_slot.info.write().await.broadcast_relay = false;
                self.append_log(
                    "warn",
                    "broadcast",
                    format!("避让文明 6 端口后重启通用广播失败: {e}"),
                )
                .await;
            }
        }
    }

    /// Restore any generic LAN broadcast relay ports that were filtered or paused while
    /// Civ VI add-on was active on this host.
    pub(crate) async fn restore_broadcast_relay_after_civ6(&self) {
        if self.civ6.lock().await.is_enabled() {
            return;
        }
        let current_owner_sid = self.broadcast_owner_session_id.read().await.clone();
        if let Some(owner_sid) = current_owner_sid {
            // Active broadcast owner exists; discard any stale suspended-owner hint.
            *self.suspended_broadcast_owner_session_id.write().await = None;
            let Some(owner_slot) = self.find_slot(Some(owner_sid.as_str())).await else {
                return;
            };
            let (wants, raw_ports) = {
                let lr = owner_slot.last_req.read().await;
                (lr.broadcast_relay, lr.broadcast_ports.clone())
            };
            if !wants {
                return;
            }
            let desired_ports = {
                let mut p = super::effective_broadcast_ports_for_room(
                    &raw_ports,
                    self.listen_port,
                    false,
                );
                if p.is_empty() {
                    p = crate::lan_broadcast::DEFAULT_BROADCAST_PORTS.to_vec();
                }
                p
            };
            let (is_conn_tun, local_vip, subnet_prefix) = {
                let s = owner_slot.info.read().await;
                let prefix = parse_subnet_prefix(if s.host_virtual_ip.is_empty() {
                    HOST_DEFAULT_VIP
                } else {
                    &s.host_virtual_ip
                });
                let vip = s
                    .virtual_ip
                    .parse::<Ipv4Addr>()
                    .unwrap_or(Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 1));
                (
                    s.status == SessionStatus::Connected && s.mode == NetworkMode::Tun,
                    vip,
                    prefix,
                )
            };
            if !is_conn_tun {
                return;
            }
            let mut guard = self.broadcast_relay.lock().await;
            let already_same = guard.as_ref().is_some_and(|r| {
                r.ports == desired_ports
                    && r.bound_ports == desired_ports
                    && r.failed_ports.is_empty()
            });
            if already_same {
                return;
            }
            let prev_ports = guard.as_ref().map(|r| r.ports.clone());
            if let Some(mut existing) = guard.take() {
                existing.stop();
            }
            match LanBroadcastRelay::start(
                desired_ports.clone(),
                owner_slot.peer_vips_shared.clone(),
                local_vip,
                subnet_prefix,
                self.listen_port,
            ) {
                Ok(relay) => {
                    *guard = Some(relay);
                    drop(guard);
                    self.append_log(
                        "info",
                        "broadcast",
                        format!("文明 6 插件已关闭，已恢复通用广播端口监听: {:?}", desired_ports),
                    )
                    .await;
                }
                Err(e) => {
                    let mut restored_old = false;
                    if let Some(old_ports) = prev_ports.filter(|p| !p.is_empty()) {
                        if let Ok(restored) = LanBroadcastRelay::start(
                            old_ports,
                            owner_slot.peer_vips_shared.clone(),
                            local_vip,
                            subnet_prefix,
                            self.listen_port,
                        ) {
                            *guard = Some(restored);
                            restored_old = true;
                        }
                    }
                    drop(guard);
                    if !restored_old {
                        *self.broadcast_owner_session_id.write().await = None;
                        *self.suspended_broadcast_owner_session_id.write().await =
                            Some(owner_sid.clone());
                        owner_slot.info.write().await.broadcast_relay = false;
                    }
                    tracing::warn!("关闭文明 6 后恢复通用广播端口失败: {e}");
                }
            }
            return;
        }

        // No current broadcast owner: prefer the EXACT room whose broadcast relay was suspended
        // by Civ VI port overlap before falling back to any other eligible connected TUN room.
        let preferred_sid = self.suspended_broadcast_owner_session_id.write().await.take();
        let mut slots = self.sessions.read().await.clone();
        if let Some(ref pref) = preferred_sid {
            if let Some(pos) = slots.iter().position(|s| &s.session_id == pref) {
                let first = slots.remove(pos);
                slots.insert(0, first);
            }
        }
        for cand in slots {
            let (wants, raw_ports) = {
                let lr = cand.last_req.read().await;
                (lr.broadcast_relay, lr.broadcast_ports.clone())
            };
            if !wants {
                continue;
            }
            let (is_conn_tun, local_vip, subnet_prefix) = {
                let s = cand.info.read().await;
                let prefix = parse_subnet_prefix(if s.host_virtual_ip.is_empty() {
                    HOST_DEFAULT_VIP
                } else {
                    &s.host_virtual_ip
                });
                let vip = s
                    .virtual_ip
                    .parse::<Ipv4Addr>()
                    .unwrap_or(Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 1));
                (
                    s.status == SessionStatus::Connected && s.mode == NetworkMode::Tun,
                    vip,
                    prefix,
                )
            };
            if !is_conn_tun {
                continue;
            }
            let mut desired_ports = super::effective_broadcast_ports_for_room(
                &raw_ports,
                self.listen_port,
                false,
            );
            if desired_ports.is_empty() {
                desired_ports = crate::lan_broadcast::DEFAULT_BROADCAST_PORTS.to_vec();
            }
            let mut guard = self.broadcast_relay.lock().await;
            if let Ok(relay) = LanBroadcastRelay::start(
                desired_ports.clone(),
                cand.peer_vips_shared.clone(),
                local_vip,
                subnet_prefix,
                self.listen_port,
            ) {
                let bound = relay.bound_ports.clone();
                let failed = relay.failed_ports.clone();
                *guard = Some(relay);
                drop(guard);
                *self.broadcast_owner_session_id.write().await = Some(cand.session_id.clone());
                cand.info.write().await.broadcast_relay = true;
                let msg = if failed.is_empty() {
                    format!("文明 6 插件已关闭，已自动恢复通用广播转发: {:?}", bound)
                } else {
                    format!(
                        "文明 6 插件已关闭，已恢复通用广播转发: {:?}（部分端口被占用未绑定: {:?}）",
                        bound, failed
                    )
                };
                self.append_log("info", "broadcast", msg).await;
                break;
            }
        }
    }

    pub async fn toggle_civ6_addon(
        self: &Arc<Self>,
        enable: bool,
        target_host_ip: Option<String>,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        // Validate explicit target_host_ip BEFORE mutating any persisted or runtime state!
        let validated_explicit_target = match target_host_ip
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let parsed = raw.parse::<Ipv4Addr>().map_err(|_| {
                    format!("目标文明 6 房主 IP 格式无效: {raw}（需为内网 IPv4，例如 10.144.144.1）")
                })?;
                if !parsed.is_private()
                    || parsed.is_loopback()
                    || parsed.is_multicast()
                    || parsed.is_unspecified()
                    || parsed.is_broadcast()
                    || parsed.is_link_local()
                    || crate::network::is_proxy_fake_ipv4(parsed)
                {
                    return Err(format!(
                        "目标文明 6 房主 IP 必须为 RFC1918 内网单播地址（如 10.144.144.1），不支持: {raw}"
                    ));
                }
                Some(parsed.to_string())
            }
            None => None,
        };

        let _op_guard = self.session_op_lock.lock().await;
        let target_slot = self.find_slot(session_id).await;
        if session_id.is_some() && target_slot.is_none() {
            return Err("目标会话已结束，请刷新后重试".into());
        }

        // Persist per-room Civ6 flag on the target room profile (never as a global app switch!)
        let target_room_id = if let Some(ref slot) = target_slot {
            slot.room_id.clone()
        } else {
            self.persisted.read().await.active_room_id.clone()
        };
        let prev_room_civ6 = if let Some(ref rid) = target_room_id {
            self.mutate_persisted(|cfg| {
                let prev = cfg
                    .rooms
                    .iter()
                    .find(|r| &r.id == rid)
                    .map(|r| r.civ6_addon)
                    .unwrap_or(false);
                if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                    room.civ6_addon = enable;
                }
                Ok(prev)
            })
            .await?
        } else {
            false
        };
        let prev_slot_civ6 = if let Some(ref slot) = target_slot {
            slot.last_req.read().await.civ6_addon
        } else {
            false
        };

        if !enable {
            // Only disable the live host-wide Civ6 bridge if THIS target slot owns it (or no sessions exist).
            // Never kill another concurrent room's live Civ6 bridge!
            let active_count = self.sessions.read().await.len();
            let current_owner = self.civ6_owner_session_id.read().await.clone();
            let should_stop = active_count == 0
                || target_slot
                    .as_ref()
                    .is_some_and(|s| current_owner.as_deref() == Some(s.session_id.as_str()));

            if let Some(ref slot) = target_slot {
                // Separate lock scopes: never hold one lock while awaiting another!
                let (is_connected, mode, role) = {
                    let s = slot.info.read().await;
                    (s.status == SessionStatus::Connected, s.mode, s.role)
                };
                let has_notun_tunnel = slot.civ6_notun_tunnel_port.read().await.is_some();
                if is_connected
                    && mode == NetworkMode::NoTun
                    && role == RoomRole::Client
                    && has_notun_tunnel
                {
                    let mut next_req = slot.last_req.read().await.clone();
                    next_req.civ6_addon = false;
                    next_req.civ6_host_ip_override = None;
                    let reload_sid = slot.session_id.clone();
                    let expected_gen = slot.gen;
                    if let Err(e) = self
                        .hot_reload_session_slot_with_req_locked(
                            &reload_sid,
                            expected_gen,
                            next_req,
                            false,
                            "关闭文明 6 插件并回收免权限隧道映射",
                            true,
                        )
                        .await
                    {
                        // Reconcile persisted `room.civ6_addon` with the REAL surviving live state
                        // after rollback so UI, persisted config, EasyTier tunnel, and bridge never diverge!
                        let live_slot = self.find_slot(Some(&reload_sid)).await;
                        let ctx = self.civ6.lock().await.probe_context();
                        let still_active_here = live_slot.as_ref().is_some_and(|s| {
                            ctx.enabled
                                && ctx.owner_session_id.as_deref() == Some(reload_sid.as_str())
                                && ctx.owner_session_gen == Some(s.gen)
                        });
                        if !still_active_here {
                            if ctx.owner_session_id.as_deref() == Some(reload_sid.as_str()) {
                                self.civ6.lock().await.disable_async().await;
                            }
                            if self.civ6_owner_session_id.read().await.as_deref()
                                == Some(reload_sid.as_str())
                            {
                                *self.civ6_owner_session_id.write().await = None;
                            }
                            if let Some(ref s) = live_slot {
                                s.info.write().await.civ6_addon = false;
                            }
                        }
                        if let Some(ref rid) = target_room_id {
                            let desired_persisted = if still_active_here {
                                prev_room_civ6
                            } else {
                                false
                            };
                            let _ = self
                                .mutate_persisted(|cfg| {
                                    if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                                        room.civ6_addon = desired_persisted;
                                    }
                                    Ok(())
                                })
                                .await;
                        }
                        self.broadcast_snapshot().await;
                        return Err(format!(
                            "关闭文明 6 插件并回收免权限隧道映射失败: {e}（已保持当前实际状态，请稍后重试或重新连接房间）"
                        ));
                    }
                    // Reload succeeded without Civ6 tunnel; ensure manager is disabled if still held by this slot.
                    if self.civ6_owner_session_id.read().await.as_deref()
                        == Some(reload_sid.as_str())
                    {
                        self.civ6.lock().await.disable_async().await;
                        *self.civ6_owner_session_id.write().await = None;
                    }
                    if should_stop {
                        self.restore_broadcast_relay_after_civ6().await;
                    }
                    self.append_log("info", "civ6", "已关闭当前房间的文明 6 可选适配插件")
                        .await;
                    self.broadcast_snapshot().await;
                    return Ok(());
                }

                if should_stop {
                    self.civ6.lock().await.disable_async().await;
                    *self.civ6_owner_session_id.write().await = None;
                }
                {
                    let mut lr = slot.last_req.write().await;
                    lr.civ6_addon = false;
                    lr.civ6_host_ip_override = None;
                }
                slot.info.write().await.civ6_addon = false;
            } else if should_stop {
                self.civ6.lock().await.disable_async().await;
                *self.civ6_owner_session_id.write().await = None;
            }

            if should_stop {
                self.restore_broadcast_relay_after_civ6().await;
            }
            self.append_log("info", "civ6", "已关闭当前房间的文明 6 可选适配插件")
                .await;
            self.broadcast_snapshot().await;
            return Ok(());
        }

        // Separate lock scopes (never hold `info` guard across `.await` of sibling locks!)
        let (session, notun_port, applied_notun_target) = if let Some(ref slot) = target_slot {
            let info = slot.info.read().await.clone();
            let port = *slot.civ6_notun_tunnel_port.read().await;
            let applied = slot.civ6_notun_applied_target.read().await.clone();
            (info, port, applied)
        } else {
            (crate::models::ActiveSessionInfo::default(), None, None)
        };

        // When not connected, simply persist the room's `civ6_addon = true` preference (starts automatically on connect).
        let Some(slot) = target_slot.filter(|_| session.status == SessionStatus::Connected) else {
            self.append_log(
                "info",
                "civ6",
                "已为当前房间开启文明 6 协议插件（连接房间后自动生效）",
            )
            .await;
            self.broadcast_snapshot().await;
            return Ok(());
        };

        let host_ip = validated_explicit_target.unwrap_or_else(|| {
            if session.host_virtual_ip.is_empty() {
                HOST_DEFAULT_VIP.to_string()
            } else {
                session.host_virtual_ip.clone()
            }
        });

        let local_ip = if session.virtual_ip.is_empty() {
            let prefix = parse_subnet_prefix(&host_ip);
            format!("{}.{}.{}.2", prefix.0, prefix.1, prefix.2)
        } else {
            session.virtual_ip.clone()
        };

        let prev_owner_id = self.civ6_owner_session_id.read().await.clone();
        // Capture the previous owner's rebuild parameters before `enable()` calls `disable_async()`
        // on the shared bridge, so a failed room switch can restore the live old-owner bridge.
        let prev_owner_restore = if let Some(ref oid) = prev_owner_id {
            if let Some(prev_slot) = self.find_slot(Some(oid)).await {
                // Separate lock scopes: never hold `info` while reading `last_req`!
                let (prev_mode, prev_role, prev_vip_str, prev_default_host) = {
                    let s = prev_slot.info.read().await;
                    (
                        s.mode,
                        s.role,
                        s.virtual_ip.clone(),
                        s.host_virtual_ip.clone(),
                    )
                };
                let prev_override = prev_slot
                    .last_req
                    .read()
                    .await
                    .civ6_host_ip_override
                    .clone();
                let prev_host_str = prev_override
                    .filter(|o| !o.trim().is_empty())
                    .unwrap_or_else(|| {
                        if prev_default_host.is_empty() {
                            HOST_DEFAULT_VIP.to_string()
                        } else {
                            prev_default_host
                        }
                    });
                let prefix = parse_subnet_prefix(&prev_host_str);
                let prev_host = prev_host_str
                    .parse::<Ipv4Addr>()
                    .unwrap_or_else(|_| Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 1));
                let prev_local = if prev_vip_str.is_empty() {
                    Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 2)
                } else {
                    prev_vip_str
                        .parse::<Ipv4Addr>()
                        .unwrap_or_else(|_| Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 2))
                };
                let prev_port = *prev_slot.civ6_notun_tunnel_port.read().await;
                Some((
                    oid.clone(),
                    prev_slot.gen,
                    prev_mode,
                    prev_role,
                    prev_local,
                    prev_host,
                    prev_port,
                    prev_slot.peer_vips_shared.clone(),
                ))
            } else {
                None
            }
        } else {
            None
        };

        // Compare against the ACTUAL EasyTier applied tunnel target (`civ6_notun_applied_target`),
        // never inferred from `last_req` (which may have been cleared on a prior disable).
        let needs_notun_reload = session.mode == NetworkMode::NoTun
            && session.role == RoomRole::Client
            && (notun_port.is_none() || applied_notun_target.as_deref() != Some(host_ip.as_str()));

        if needs_notun_reload {
            // Keep `_op_guard` held across the entire candidate reload, verification, and rollback!
            let prev_req = slot.last_req.read().await.clone();
            let prev_expected_target = prev_req
                .civ6_host_ip_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&session.host_virtual_ip)
                .to_string();
            let mut next_req = prev_req.clone();
            next_req.civ6_addon = true;
            next_req.civ6_host_ip_override = if host_ip != session.host_virtual_ip {
                Some(host_ip.clone())
            } else {
                None
            };
            let reload_sid = slot.session_id.clone();
            let expected_gen = slot.gen;
            let reload_res = self
                .hot_reload_session_slot_with_req_locked(
                    &reload_sid,
                    expected_gen,
                    next_req,
                    true,
                    "启用/更新文明 6 插件",
                    true,
                )
                .await;
            let live_after = self.find_slot(Some(&reload_sid)).await;
            let civ6_ctx = self.civ6.lock().await.probe_context();
            let still_active_here = live_after.as_ref().is_some_and(|s| {
                civ6_ctx.enabled
                    && civ6_ctx.owner_session_id.as_deref() == Some(reload_sid.as_str())
                    && civ6_ctx.owner_session_gen == Some(s.gen)
            });
            let civ6_actually_active = still_active_here
                && civ6_ctx.active_mode == Some(NetworkMode::NoTun)
                && civ6_ctx.target_host_ip == host_ip;
            if let Err(err) = reload_res {
                if let Some(ref rid) = target_room_id {
                    let desired_persisted = if still_active_here {
                        prev_room_civ6
                    } else {
                        false
                    };
                    let _ = self
                        .mutate_persisted(|cfg| {
                            if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                                room.civ6_addon = desired_persisted;
                            }
                            Ok(())
                        })
                        .await;
                }
                self.broadcast_snapshot().await;
                return Err(format!("启用文明 6 插件后热重载失败: {err}"));
            }
            if !civ6_actually_active {
                // Roll back the reloaded EasyTier tunnel AND Civ6 runtime cleanly to `prev_req`,
                // then verify the ACTUAL post-rollback state before reporting the outcome to the user.
                enum Civ6RollbackOutcome {
                    Restored,
                    NetworkOnly,
                    Failed(String),
                }
                let outcome = if let Some(live_slot) = live_after {
                    let rollback_gen = live_slot.gen;
                    match self
                        .hot_reload_session_slot_with_req_locked(
                            &reload_sid,
                            rollback_gen,
                            prev_req,
                            prev_slot_civ6,
                            "回滚文明 6 免权限重载",
                            true,
                        )
                        .await
                    {
                        Ok(()) => {
                            let restored_slot = self.find_slot(Some(&reload_sid)).await;
                            let rb_ctx = self.civ6.lock().await.probe_context();
                            if let Some(ref rs) = restored_slot {
                                let rs_connected =
                                    rs.info.read().await.status == SessionStatus::Connected;
                                let rs_port = *rs.civ6_notun_tunnel_port.read().await;
                                let rs_applied = rs.civ6_notun_applied_target.read().await.clone();
                                if !rs_connected {
                                    Civ6RollbackOutcome::Failed("原房间未恢复连接".into())
                                } else if prev_slot_civ6 {
                                    let bridge_restored = rb_ctx.enabled
                                        && rb_ctx.owner_session_id.as_deref()
                                            == Some(reload_sid.as_str())
                                        && rb_ctx.owner_session_gen == Some(rs.gen)
                                        && rb_ctx.active_mode == Some(NetworkMode::NoTun)
                                        && rb_ctx.target_host_ip == prev_expected_target
                                        && rs_port.is_some()
                                        && rs_applied.as_deref()
                                            == Some(prev_expected_target.as_str());
                                    if bridge_restored {
                                        Civ6RollbackOutcome::Restored
                                    } else {
                                        Civ6RollbackOutcome::NetworkOnly
                                    }
                                } else if rs_port.is_none()
                                    && (!rb_ctx.enabled
                                        || rb_ctx.owner_session_id.as_deref()
                                            != Some(reload_sid.as_str()))
                                {
                                    Civ6RollbackOutcome::Restored
                                } else {
                                    Civ6RollbackOutcome::NetworkOnly
                                }
                            } else {
                                Civ6RollbackOutcome::Failed("回滚后未找到原会话".into())
                            }
                        }
                        Err(rb_err) => {
                            tracing::warn!("回滚文明 6 免权限重载失败: {rb_err}");
                            // Ensure no surviving Civ6 bridge owned by this slot stays bound while
                            // UI & persisted state report `civ6_addon = false`.
                            let rb_ctx = self.civ6.lock().await.probe_context();
                            if rb_ctx.enabled
                                && rb_ctx.owner_session_id.as_deref() == Some(reload_sid.as_str())
                            {
                                self.civ6.lock().await.disable_async().await;
                                *self.civ6_owner_session_id.write().await = None;
                                self.restore_broadcast_relay_after_civ6().await;
                            }
                            if let Some(cur_slot) = self.find_slot(Some(&reload_sid)).await {
                                {
                                    let mut lr = cur_slot.last_req.write().await;
                                    lr.civ6_addon = false;
                                    lr.civ6_host_ip_override = None;
                                }
                                cur_slot.info.write().await.civ6_addon = false;
                            }
                            Civ6RollbackOutcome::Failed(rb_err)
                        }
                    }
                } else {
                    Civ6RollbackOutcome::Failed("重载后会话已丢失".into())
                };

                let final_persisted_civ6 = match outcome {
                    Civ6RollbackOutcome::Restored => prev_room_civ6,
                    Civ6RollbackOutcome::NetworkOnly | Civ6RollbackOutcome::Failed(_) => false,
                };
                if let Some(ref rid) = target_room_id {
                    let _ = self
                        .mutate_persisted(|cfg| {
                            if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                                room.civ6_addon = final_persisted_civ6;
                            }
                            Ok(())
                        })
                        .await;
                }
                self.broadcast_snapshot().await;
                return match outcome {
                    Civ6RollbackOutcome::Restored => Err(
                        "文明 6 免权限桥接启动失败（可能本地 127.0.127.1:62900/62056 被占用），已完整恢复原连接与插件状态，请查看运行日志。"
                            .into(),
                    ),
                    Civ6RollbackOutcome::NetworkOnly => Err(
                        "文明 6 免权限桥接启动失败；房间网络已恢复，但原文明 6 桥接未能重新启动，请检查 127.0.127.1 端口占用并查看运行日志。"
                            .into(),
                    ),
                    Civ6RollbackOutcome::Failed(rb_err) => Err(format!(
                        "文明 6 免权限桥接启动失败，且自动回滚原配置失败（{rb_err}），请重新连接房间并查看运行日志。"
                    )),
                };
            }
            self.broadcast_snapshot().await;
            return Ok(());
        }

        let prev_civ6_override = slot.last_req.read().await.civ6_host_ip_override.clone();
        {
            let mut lr = slot.last_req.write().await;
            lr.civ6_addon = true;
            lr.civ6_host_ip_override = if host_ip != session.host_virtual_ip {
                Some(host_ip.clone())
            } else {
                None
            };
        }

        let enable_res = {
            let mut civ6 = self.civ6.lock().await;
            civ6.set_target_host_ip(host_ip.clone());
            civ6.enable(
                Some(slot.session_id.clone()),
                Some(slot.gen),
                session.mode,
                session.role,
                &local_ip,
                &host_ip,
                notun_port,
                Some(slot.peer_vips_shared.clone()),
            )
            .await
        };
        if let Err(err) = enable_res {
            // Roll back persisted & live flags cleanly to their previous state if bind failed
            {
                let mut lr = slot.last_req.write().await;
                lr.civ6_addon = prev_slot_civ6;
                lr.civ6_host_ip_override = prev_civ6_override;
            }
            slot.info.write().await.civ6_addon = prev_slot_civ6;
            if let Some(ref rid) = target_room_id {
                let _ = self
                    .mutate_persisted(|cfg| {
                        if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                            room.civ6_addon = prev_room_civ6;
                        }
                        Ok(())
                    })
                    .await;
            }
            // Try to restore the previously owning room's live bridge that `enable()` tore down.
            let restored_prev_owner = if let Some((
                ref prev_oid,
                prev_gen,
                prev_mode,
                prev_role,
                prev_local,
                prev_host,
                prev_port,
                prev_peers,
            )) = prev_owner_restore
            {
                let mut civ6 = self.civ6.lock().await;
                civ6.set_target_host_ip(prev_host.to_string());
                match civ6
                    .enable(
                        Some(prev_oid.clone()),
                        Some(prev_gen),
                        prev_mode,
                        prev_role,
                        &prev_local.to_string(),
                        &prev_host.to_string(),
                        prev_port,
                        Some(prev_peers),
                    )
                    .await
                {
                    Ok(()) => Some(prev_oid.clone()),
                    Err(restore_err) => {
                        tracing::warn!(
                            "恢复旧房间文明 6 桥接失败 (session {prev_oid}): {restore_err}"
                        );
                        civ6.disable_async().await;
                        None
                    }
                }
            } else {
                self.civ6.lock().await.disable_async().await;
                None
            };
            if let Some(prev_oid) = restored_prev_owner {
                *self.civ6_owner_session_id.write().await = Some(prev_oid.clone());
                if let Some(prev_slot) = self.find_slot(Some(&prev_oid)).await {
                    prev_slot.info.write().await.civ6_addon = true;
                }
            } else {
                // Never leave a ghost owner whose UI says enabled while the live bridge is dead.
                *self.civ6_owner_session_id.write().await = None;
                if let Some(prev_oid) = prev_owner_id.as_deref() {
                    if let Some(prev_slot) = self.find_slot(Some(prev_oid)).await {
                        prev_slot.info.write().await.civ6_addon = false;
                    }
                }
            }
            self.broadcast_snapshot().await;
            return Err(err);
        }

        if let Some(prev_owner) = prev_owner_id {
            if prev_owner != slot.session_id {
                if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                    prev_slot.info.write().await.civ6_addon = false;
                }
            }
        }
        *self.civ6_owner_session_id.write().await = Some(slot.session_id.clone());
        slot.info.write().await.civ6_addon = true;
        // Reconcile any active broadcast relay on this host so Civ6 service ports are never contended.
        self.reconcile_broadcast_relay_for_civ6().await;

        self.append_log(
            "ok",
            "civ6",
            format!("已为当前房间启用文明 6 协议插件（目标房主 IP: {host_ip}）"),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(())
    }

    /// Generic adapter toggle dispatcher (foundation for pluggable game protocol adapters).
    pub async fn toggle_adapter(
        self: &Arc<Self>,
        adapter_id: &str,
        enable: bool,
        target_host_ip: Option<String>,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        match adapter_id {
            "civ6" => self.toggle_civ6_addon(enable, target_host_ip, session_id).await,
            other => Err(format!("未注册的游戏适配插件: {other}")),
        }
    }

    /// Generic adapter action dispatcher.
    pub async fn run_adapter_action(
        &self,
        adapter_id: &str,
        action: &str,
        target_host_ip: Option<String>,
        session_id: Option<&str>,
    ) -> Result<String, String> {
        match (adapter_id, action) {
            ("civ6", "probe") => self.probe_civ6(target_host_ip, session_id).await,
            _ => Err(format!("插件 `{adapter_id}` 不支持操作 `{action}`")),
        }
    }

    pub async fn probe_civ6(
        &self,
        target_ip: Option<String>,
        session_id: Option<&str>,
    ) -> Result<String, String> {
        let explicit_ip = match target_ip
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(ip) => {
                let parsed = ip
                    .parse::<std::net::Ipv4Addr>()
                    .map_err(|_| "探测目标 IP 格式无效，需为内网 IPv4 地址".to_string())?;
                if !parsed.is_private()
                    || parsed.is_loopback()
                    || parsed.is_unspecified()
                    || parsed.is_multicast()
                    || parsed.is_broadcast()
                    || parsed.is_link_local()
                    || crate::network::is_proxy_fake_ipv4(parsed)
                {
                    return Err("探测目标 IP 必须为 RFC1918 内网单播地址（如 10.144.144.1）".into());
                }
                Some(parsed.to_string())
            }
            None => None,
        };

        let target_slot = self.find_slot(session_id).await;
        if session_id.is_some() && target_slot.is_none() {
            return Err("目标会话已结束，请刷新后重试".into());
        }

        // Read `info` and `last_req` in separate scopes (never nest locks!).
        let (
            slot_sid,
            slot_gen,
            slot_mode,
            slot_role,
            slot_local_vip,
            slot_default_host,
            slot_civ6_override,
        ) = if let Some(ref slot) = target_slot {
            let (mode, role, vip_str, host_str) = {
                let info = slot.info.read().await;
                (
                    info.mode,
                    info.role,
                    info.virtual_ip.clone(),
                    info.host_virtual_ip.clone(),
                )
            };
            let civ6_ov = slot
                .last_req
                .read()
                .await
                .civ6_host_ip_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            (
                Some(slot.session_id.clone()),
                Some(slot.gen),
                Some(mode),
                Some(role),
                vip_str.parse::<Ipv4Addr>().ok(),
                if host_str.is_empty() {
                    None
                } else {
                    Some(host_str)
                },
                civ6_ov,
            )
        } else {
            (None, None, None, None, None, None, None)
        };

        let resolved = explicit_ip.or_else(|| {
            if slot_mode == Some(NetworkMode::NoTun) && slot_role == Some(RoomRole::Client) {
                None
            } else {
                slot_civ6_override.or(slot_default_host)
            }
        });

        // Copy probe context under a brief lock, then run ALL UDP network I/O completely unlocked.
        let ctx = self.civ6.lock().await.probe_context();
        let res = crate::adapters::civ6::Civ6AddonManager::probe_with_context(
            &ctx,
            resolved.as_deref(),
            slot_local_vip,
            slot_mode,
            slot_role,
            slot_sid.as_deref(),
            slot_gen,
        )
        .await;
        match res {
            Ok((pkts, bytes)) => {
                let msg = format!(
                    "探测成功！收到房主房间响应 {pkts} 包（共 {bytes} 字节），可切回游戏刷新局域网。"
                );
                self.append_log("ok", "civ6", &msg).await;
                self.broadcast_snapshot().await;
                Ok(msg)
            }
            Err(e) => {
                self.append_log("warn", "civ6", &e).await;
                self.broadcast_snapshot().await;
                Err(e)
            }
        }
    }
}
