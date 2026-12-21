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
        let presets = self.all_game_presets();
        let preset = presets
            .into_iter()
            .find(|p| p.id == preset_id)
            .ok_or_else(|| format!("未找到游戏预设: {preset_id}"))?;

        let explicit_room_id = room_id_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // Target explicit room first, else focused live session (ephemeral or saved), else active_room_id.
        let focused_slot = self.focused_slot().await;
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
                    if !lr.game_presets.iter().any(|p| p == preset_id) {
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
                                if !room.game_presets.iter().any(|p| p == preset_id) {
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

            // Find any live slot matching this saved room so its `last_req.game_presets` & No-TUN reload stay synced.
            let matching_slot = if let Some(ref rid) = effective_room_id {
                let slots = self.sessions.read().await;
                slots
                    .iter()
                    .find(|s| s.room_id.as_deref() == Some(rid.as_str()))
                    .cloned()
            } else {
                None
            };
            if let Some(ref slot) = matching_slot {
                let mut lr = slot.last_req.write().await;
                if enable {
                    if !lr.game_presets.iter().any(|p| p == preset_id) {
                        lr.game_presets.push(preset_id.to_string());
                    }
                } else {
                    lr.game_presets.retain(|p| p != preset_id);
                }
            }
            let reload_sid = matching_slot.as_ref().map(|s| s.session_id.clone());
            (changed, reload_sid, matching_slot, effective_room_id)
        };

        if enable {
            if let Some(bport) = preset.broadcast_port {
                // Only auto-enable THIS preset's broadcast port on the target room (never inject unrelated 4445!).
                if let Some(ref slot) = target_slot_for_broadcast {
                    let is_target_tun = {
                        let s = slot.info.read().await;
                        if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting) {
                            s.mode == NetworkMode::Tun
                        } else {
                            self.is_effective_tun_mode().await
                        }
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
        if req.local_port == crate::poke::POKE_UDP_PORT
            || req.local_port == crate::wol::WOL_UDP_PORT
            || req.local_port == crate::easytier::CIV6_TUNNEL_PORT
            || req.local_port == 1900
            || req.local_port == 5353
        {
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
                let active_bound_conflict = slot.bound_notun_ports.read().await.iter().any(|&(proto, p)| {
                    p == rule.local_port
                        && (proto == PortProtocol::Both
                            || rule.protocol == PortProtocol::Both
                            || proto == rule.protocol)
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
                        if !room.game_presets.iter().any(|p| p == pid) {
                            room.game_presets.push(pid.clone());
                        }
                    }
                }
                Ok((rule, effective_room_id))
            })
            .await?;
        self.broadcast_snapshot().await;

        let reload_sid = if let Some(ref rid) = effective_room_id {
            self.sessions
                .read()
                .await
                .iter()
                .find(|s| s.room_id.as_deref() == Some(rid.as_str()))
                .map(|s| s.session_id.clone())
        } else {
            None
        };
        if let Some(sid) = reload_sid {
            self.hot_reload_session_slot(&sid, "新增端口映射规则", true)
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

        // Persist per-room broadcast relay flag on the target room profile (never as a global switch!)
        let target_room_id = if let Some(ref slot) = target_slot {
            slot.room_id.clone()
        } else {
            self.persisted.read().await.active_room_id.clone()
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

        let connected_tun_slot = match target_slot {
            Some(ref slot) => {
                let s = slot.info.read().await;
                (s.status == SessionStatus::Connected && s.mode == NetworkMode::Tun)
                    .then(|| Arc::clone(slot))
            }
            None => None,
        };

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
            // Strictly respect THIS room's configured broadcast ports (never pull in unrelated global presets!).
            let room_saved_ports = slot.last_req.read().await.broadcast_ports.clone();
            let source_ports = sanitized_custom
                .filter(|p| !p.is_empty())
                .or_else(|| (!room_saved_ports.is_empty()).then_some(room_saved_ports))
                .unwrap_or_else(|| DEFAULT_BROADCAST_PORTS.to_vec());
            let ports =
                crate::config::sanitize_broadcast_ports(&source_ports, self.listen_port);
            if ports.is_empty() {
                return Err(
                    "请至少提供一个有效的非保留 UDP 广播端口（1024~65535）".into(),
                );
            }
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
            let prev_ports = guard.as_ref().map(|r| r.bound_ports.clone());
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
                        }
                        slot.last_req.write().await.broadcast_relay = false;
                        slot.info.write().await.broadcast_relay = false;
                        if let Some(ref rid) = target_room_id {
                            let _ = self
                                .mutate_persisted(|cfg| {
                                    if let Some(room) =
                                        cfg.rooms.iter_mut().find(|r| &r.id == rid)
                                    {
                                        room.broadcast_relay = false;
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
            let mut guard = self.broadcast_relay.lock().await;
            let should_stop_live = match (&target_slot, self.broadcast_owner_session_id.read().await.as_deref()) {
                (Some(slot), Some(owner)) => owner == slot.session_id,
                (None, None) => true,
                _ => false,
            };
            if should_stop_live {
                if let Some(mut existing) = guard.take() {
                    existing.stop();
                }
                *self.broadcast_owner_session_id.write().await = None;
            }
            if let Some(ref slot) = target_slot {
                slot.info.write().await.broadcast_relay = false;
            }
            drop(guard);
            self.append_log("info", "broadcast", "已关闭当前房间的局域网广播转发")
                .await;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn toggle_civ6_addon(
        self: &Arc<Self>,
        enable: bool,
        target_host_ip: Option<String>,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        let op_guard = self.session_op_lock.lock().await;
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
            let mut lr = slot.last_req.write().await;
            let prev = lr.civ6_addon;
            lr.civ6_addon = enable;
            prev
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
            if should_stop {
                self.civ6.lock().await.disable();
                *self.civ6_owner_session_id.write().await = None;
            }
            if let Some(ref slot) = target_slot {
                slot.info.write().await.civ6_addon = false;
            }
            self.append_log("info", "civ6", "已关闭当前房间的文明 6 可选适配插件")
                .await;
            self.broadcast_snapshot().await;
            return Ok(());
        }

        let (session, notun_port) = if let Some(ref slot) = target_slot {
            (
                slot.info.read().await.clone(),
                *slot.civ6_notun_tunnel_port.read().await,
            )
        } else {
            (crate::models::ActiveSessionInfo::default(), None)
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

        let host_ip = target_host_ip
            .map(|s| s.trim().to_string())
            .filter(|s| {
                s.parse::<Ipv4Addr>().is_ok_and(|ip| {
                    ip.is_private()
                        && !ip.is_loopback()
                        && !ip.is_multicast()
                        && !ip.is_unspecified()
                        && !ip.is_broadcast()
                })
            })
            .unwrap_or_else(|| {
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
        // Capture the previous owner's rebuild parameters before `enable()` calls `disable()`
        // on the shared bridge, so a failed room switch can restore the live old-owner bridge.
        let prev_owner_restore = if let Some(ref oid) = prev_owner_id {
                if let Some(prev_slot) = self.find_slot(Some(oid)).await {
                    let (prev_mode, prev_role, prev_local, prev_host) = {
                        let s = prev_slot.info.read().await;
                        let prev_host_str = if s.host_virtual_ip.is_empty() {
                            HOST_DEFAULT_VIP.to_string()
                        } else {
                            s.host_virtual_ip.clone()
                        };
                        let prefix = parse_subnet_prefix(&prev_host_str);
                        let prev_host = prev_host_str
                            .parse::<Ipv4Addr>()
                            .unwrap_or_else(|_| Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 1));
                        let prev_local = if s.virtual_ip.is_empty() {
                            Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 2)
                        } else {
                            s.virtual_ip
                                .parse::<Ipv4Addr>()
                                .unwrap_or_else(|_| Ipv4Addr::new(prefix.0, prefix.1, prefix.2, 2))
                        };
                        (s.mode, s.role, prev_local, prev_host)
                    };
                    let prev_port = *prev_slot.civ6_notun_tunnel_port.read().await;
                    Some((
                        oid.clone(),
                        prev_mode,
                        prev_role,
                        prev_local,
                        prev_host,
                        prev_port,
                    ))
                } else {
                    None
                }
            } else {
                None
            };

        if session.mode == NetworkMode::NoTun
            && session.role == RoomRole::Client
            && notun_port.is_none()
        {
            let prev_host_override = slot.last_req.read().await.host_virtual_ip_override.clone();
            slot.last_req.write().await.host_virtual_ip_override = Some(host_ip.clone());
            // Persist target host IP and immediately hot-reload the No-TUN slot so EasyTier allocates
            // the dedicated UDP tunnel port and starts Civ6 in the exact No-TUN Client role.
            self.civ6.lock().await.set_target_host_ip(host_ip.clone());
            let reload_sid = slot.session_id.clone();
            drop(op_guard);
            if let Err(err) = self
                .hot_reload_session_slot_result(&reload_sid, "启用文明 6 插件", true)
                .await
            {
                slot.last_req.write().await.civ6_addon = prev_slot_civ6;
                slot.last_req.write().await.host_virtual_ip_override = prev_host_override;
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
                self.broadcast_snapshot().await;
                return Err(format!("启用文明 6 插件后热重载失败: {err}"));
            }
            return Ok(());
        }

        let enable_res = {
            let mut civ6 = self.civ6.lock().await;
            civ6.set_target_host_ip(host_ip.clone());
            civ6.enable(session.mode, session.role, &local_ip, &host_ip, notun_port)
                .await
        };
        if let Err(err) = enable_res {
            // Roll back persisted & live flags cleanly to their previous state if bind failed
            slot.last_req.write().await.civ6_addon = prev_slot_civ6;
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
                prev_mode,
                prev_role,
                prev_local,
                prev_host,
                prev_port,
            )) = prev_owner_restore
            {
                let mut civ6 = self.civ6.lock().await;
                civ6.set_target_host_ip(prev_host.to_string());
                match civ6
                    .enable(
                        prev_mode,
                        prev_role,
                        &prev_local.to_string(),
                        &prev_host.to_string(),
                        prev_port,
                    )
                    .await
                {
                    Ok(()) => Some(prev_oid.clone()),
                    Err(restore_err) => {
                        tracing::warn!(
                            "恢复旧房间文明 6 桥接失败 (session {prev_oid}): {restore_err}"
                        );
                        civ6.disable();
                        None
                    }
                }
            } else {
                self.civ6.lock().await.disable();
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
    ) -> Result<String, String> {
        match (adapter_id, action) {
            ("civ6", "probe") => self.probe_civ6(target_host_ip).await,
            _ => Err(format!("插件 `{adapter_id}` 不支持操作 `{action}`")),
        }
    }

    pub async fn probe_civ6(&self, target_ip: Option<String>) -> Result<String, String> {
        let resolved = match target_ip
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
                {
                    return Err("探测目标 IP 必须为 RFC1918 内网单播地址（如 10.144.144.1）".into());
                }
                Some(ip)
            }
            None => {
                // Always prefer focused session's real host IP (supports dynamic subnet avoidance)
                if let Some(slot) = self.focused_slot().await {
                    let host_ip = slot.info.read().await.host_virtual_ip.clone();
                    if host_ip.is_empty() {
                        None
                    } else {
                        Some(host_ip)
                    }
                } else {
                    None
                }
            }
        };
        let res = self
            .civ6
            .lock()
            .await
            .probe_room(resolved.as_deref())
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
