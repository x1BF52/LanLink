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

    /// Atomically enable or disable a built-in game preset:
    /// - Adds/removes all linked port forwards for No-TUN mode in one step
    /// - Optionally enables LAN broadcast relay when the game uses LAN discovery
    /// - Performs a single seamless hot-reload if currently connected in No-TUN mode.
    pub async fn toggle_game_preset(
        self: &Arc<Self>,
        preset_id: &str,
        enable: bool,
    ) -> Result<bool, String> {
        let presets = self.all_game_presets();
        let preset = presets
            .into_iter()
            .find(|p| p.id == preset_id)
            .ok_or_else(|| format!("未找到游戏预设: {preset_id}"))?;

        // Target focused active session's saved room first (multi-connect safe), else active_room_id.
        let focused_slot = self.focused_slot().await;
        let target_room_id_opt = focused_slot
            .as_ref()
            .and_then(|s| s.room_id.clone());

        let (changed, cfg_to_save) = {
            let mut cfg = self.persisted.write().await;
            let effective_room_id = target_room_id_opt.clone().or_else(|| cfg.active_room_id.clone());
            if enable {
                let mut added = false;
                for port in &preset.ports {
                    let exists = cfg.port_forwards.iter().any(|r| {
                        r.preset_id.as_deref() == Some(preset_id)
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
                        });
                        added = true;
                    }
                }
                // Remember bound preset on the target room profile so switching rooms restores it
                if let Some(active_id) = effective_room_id {
                    if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == active_id) {
                        if !room.game_presets.iter().any(|p| p == preset_id) {
                            room.game_presets.push(preset_id.to_string());
                            added = true;
                        }
                    }
                }
                (added, added.then(|| cfg.clone()))
            } else {
                let before = cfg.port_forwards.len();
                cfg.port_forwards.retain(|r| {
                    if r.preset_id.as_deref() == Some(preset_id) {
                        return false;
                    }
                    !preset.ports.iter().any(|p| {
                        r.remote_port == p.port
                            && r.protocol == p.protocol
                            && r.name.starts_with(&preset.name_zh)
                    })
                });
                let mut removed = cfg.port_forwards.len() != before;
                if let Some(active_id) = effective_room_id {
                    if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == active_id) {
                        let room_before = room.game_presets.len();
                        room.game_presets.retain(|p| p != preset_id);
                        if room.game_presets.len() != room_before {
                            removed = true;
                        }
                    }
                }
                (removed, removed.then(|| cfg.clone()))
            }
        };

        if let Some(cfg_clone) = cfg_to_save {
            self.save_config_snapshot(cfg_clone).await?;
        }

        if enable {
            if let Some(bport) = preset.broadcast_port {
                // Only auto-enable THIS preset's broadcast port on the current room (never inject unrelated 4445!).
                if self.is_effective_tun_mode().await {
                    let existing_room_ports: Vec<u16> = if let Some(ref slot) = focused_slot {
                        let lr = slot.last_req.read().await;
                        if lr.broadcast_relay {
                            lr.broadcast_ports.clone()
                        } else {
                            Vec::new()
                        }
                    } else {
                        let cfg = self.persisted.read().await;
                        let rid = cfg.active_room_id.as_deref();
                        rid.and_then(|id| cfg.rooms.iter().find(|r| r.id == id))
                            .filter(|r| r.broadcast_relay)
                            .map(|r| r.broadcast_ports.clone())
                            .unwrap_or_default()
                    };
                    let mut ports = existing_room_ports;
                    if !ports.contains(&bport) {
                        ports.push(bport);
                    }
                    let target_sid = focused_slot.as_ref().map(|s| s.session_id.as_str());
                    if let Err(e) = self
                        .toggle_broadcast_relay(true, Some(ports), target_sid)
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
            }
            self.append_log(
                "ok",
                "games",
                format!("已启用游戏预设「{}」并联动端口转发", preset.name_zh),
            )
            .await;
        } else {
            self.append_log(
                "info",
                "games",
                format!("已关闭游戏预设「{}」并清理联动端口", preset.name_zh),
            )
            .await;
        }

        self.broadcast_snapshot().await;
        if changed {
            self.hot_reload_if_notun(&format!(
                "{}游戏预设「{}」",
                if enable { "开启" } else { "关闭" },
                preset.name_zh
            ))
            .await;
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
        let rule = PortForwardRule {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            protocol: req.protocol,
            local_port: req.local_port,
            remote_port: req.remote_port,
            enabled: true,
            preset_id: req.preset_id,
        };
        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            if cfg.port_forwards.len() >= 64 {
                return Err("端口映射规则数量已达上限（最多 64 条）".into());
            }
            let conflicts = cfg.port_forwards.iter().any(|existing| {
                existing.enabled
                    && existing.local_port == rule.local_port
                    && (existing.protocol == PortProtocol::Both
                        || rule.protocol == PortProtocol::Both
                        || existing.protocol == rule.protocol)
            });
            if conflicts {
                return Err(format!(
                    "本地端口 {} 已被另一条已启用的映射规则占用，请先删除或更换本地端口",
                    rule.local_port
                ));
            }
            cfg.port_forwards.push(rule.clone());
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.broadcast_snapshot().await;
        self.hot_reload_if_notun("新增端口映射规则").await;
        Ok(rule)
    }

    pub async fn remove_port_forward(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            cfg.port_forwards.retain(|r| r.id != id);
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.broadcast_snapshot().await;
        self.hot_reload_if_notun("删除端口映射规则").await;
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
            let cfg_clone = {
                let mut cfg = self.persisted.write().await;
                if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                    room.broadcast_relay = enable;
                    if let Some(ref clean) = sanitized_custom {
                        room.broadcast_ports = clean.clone();
                    }
                }
                cfg.clone()
            };
            self.save_config_snapshot(cfg_clone).await?;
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
            ) {
                Ok(r) => r,
                Err(e) => {
                    if let (Some(old_ports), Some((old_peers, old_vip, old_prefix))) = (
                        prev_ports.filter(|p| !p.is_empty()),
                        prev_owner_restore,
                    ) {
                        if let Ok(restored) =
                            LanBroadcastRelay::start(old_ports, old_peers, old_vip, old_prefix)
                        {
                            *guard = Some(restored);
                        }
                    }
                    return Err(e);
                }
            };
            let bound = relay.bound_ports.clone();
            let failed = relay.failed_ports.clone();
            *guard = Some(relay);
            drop(guard);

            // Clear flag on any previous owner slot so only 1 room owns UDP broadcast ports at a time
            if let Some(prev_owner) = prev_owner_id {
                if prev_owner != slot.session_id {
                    if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                        prev_slot.info.write().await.broadcast_relay = false;
                        prev_slot.last_req.write().await.broadcast_relay = false;
                    }
                }
            }
            *self.broadcast_owner_session_id.write().await = Some(slot.session_id.clone());
            slot.info.write().await.broadcast_relay = true;

            if failed.is_empty() {
                self.append_log(
                    "ok",
                    "broadcast",
                    format!(
                        "已为房间「{}」开启局域网广播转发 (绑定端口: {:?})",
                        slot.label, bound
                    ),
                )
                .await;
            } else {
                self.append_log(
                    "warn",
                    "broadcast",
                    format!(
                        "已为房间「{}」开启局域网广播转发 (正常端口: {:?}，被占用跳过: {:?})",
                        slot.label, bound, failed
                    ),
                )
                .await;
            }
        } else {
            let mut guard = self.broadcast_relay.lock().await;
            let should_stop_live = match (&target_slot, self.broadcast_owner_session_id.read().await.as_deref()) {
                (Some(slot), Some(owner)) => owner == slot.session_id,
                (None, _) => true,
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
        let target_slot = self.find_slot(session_id).await;

        // Persist per-room Civ6 flag on the target room profile (never as a global app switch!)
        let target_room_id = if let Some(ref slot) = target_slot {
            slot.room_id.clone()
        } else {
            self.persisted.read().await.active_room_id.clone()
        };
        if let Some(ref rid) = target_room_id {
            let cfg_clone = {
                let mut cfg = self.persisted.write().await;
                if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                    room.civ6_addon = enable;
                }
                cfg.clone()
            };
            self.save_config_snapshot(cfg_clone).await?;
        }
        if let Some(ref slot) = target_slot {
            slot.last_req.write().await.civ6_addon = enable;
        }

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

        if session.mode == NetworkMode::NoTun
            && session.role == RoomRole::Client
            && notun_port.is_none()
        {
            slot.last_req.write().await.host_virtual_ip_override = Some(host_ip.clone());
            if let Some(prev_owner) = prev_owner_id {
                if prev_owner != slot.session_id {
                    if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                        prev_slot.info.write().await.civ6_addon = false;
                        prev_slot.last_req.write().await.civ6_addon = false;
                    }
                }
            }
            *self.civ6_owner_session_id.write().await = Some(slot.session_id.clone());
            slot.info.write().await.civ6_addon = true;
            {
                let mut civ6 = self.civ6.lock().await;
                civ6.set_target_host_ip(host_ip.clone());
                let _ = civ6
                    .enable(NetworkMode::Tun, RoomRole::Host, &local_ip, &host_ip, None)
                    .await;
            }
            self.hot_reload_if_notun("启用文明 6 插件").await;
            return Ok(());
        }

        let mut civ6 = self.civ6.lock().await;
        civ6.set_target_host_ip(host_ip.clone());
        civ6.enable(session.mode, session.role, &local_ip, &host_ip, notun_port)
            .await?;
        // Release `civ6` mutex BEFORE acquiring `civ6_owner_session_id` write lock to eliminate any lock-order cycle.
        drop(civ6);

        if let Some(prev_owner) = prev_owner_id {
            if prev_owner != slot.session_id {
                if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                    prev_slot.info.write().await.civ6_addon = false;
                    prev_slot.last_req.write().await.civ6_addon = false;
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
            Some(ip) => Some(ip),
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
