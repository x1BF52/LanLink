use std::collections::HashSet;
use std::sync::Arc;

use chrono::Utc;

use crate::config::{encode_invite, generate_random_room_credentials, normalize_easytier_uri};
use crate::easytier::HOST_DEFAULT_VIP;
use crate::models::{
    GenerateInviteRequest, GenerateInviteResponse, InvitePayload, InvitePortForward, NetworkMode,
    PortForwardRule, ProxyNetworkRule, RelayNode, RoomProfile, RoomProfileInput, RoomRole,
    RotateRoomSecretResponse, SessionStatus, StoredRoomProfile, WolDevice,
};
use crate::network::{
    detect_occupied_ipv4_networks, suggest_room_host_vip, validate_private_cidr_or_host_ip,
};

use super::AppState;

fn parse_private_host_ipv4(raw: &str) -> Result<std::net::Ipv4Addr, String> {
    let ip = raw
        .trim()
        .parse::<std::net::Ipv4Addr>()
        .map_err(|_| format!("固定虚拟 IP 格式无效：`{raw}`（示例：10.144.144.10）"))?;
    let octets = ip.octets();
    if !ip.is_private()
        || ip.is_loopback()
        || ip.is_multicast()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || octets[3] == 0
        || octets[3] == 255
    {
        return Err(format!(
            "固定虚拟 IP 必须是私有内网单播地址（10.x.x.x / 172.16-31.x.x / 192.168.x.x，末位 1~254）：`{raw}`"
        ));
    }
    Ok(ip)
}

impl AppState {
    pub async fn create_random_room(
        self: &Arc<Self>,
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
                local_virtual_ip: None,
                proxy_networks: Vec::new(),
                accept_routes: Vec::new(),
                allow_wol_relay: false,
                wol_whitelist_only: false,
                wol_devices: Vec::new(),
            },
        )
        .await
    }

    pub async fn upsert_room(
        self: &Arc<Self>,
        existing_id: Option<String>,
        input: RoomProfileInput,
    ) -> Result<RoomProfile, String> {
        let room_name = input.room_name.trim().to_string();
        let room_secret = input.room_secret.trim().to_string();
        if room_name.is_empty() || room_name.chars().count() > 64 || room_name.len() > 250 {
            return Err("房间名称不能为空且最多 64 个字符（UTF-8 不超过 250 字节）".into());
        }
        if room_secret.is_empty() || room_secret.chars().count() > 128 || room_secret.len() > 250 {
            return Err("房间密码不能为空且最多 128 个字符（UTF-8 不超过 250 字节）".into());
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
            || label.len() > 250
            || crate::models::has_forbidden_control_or_format_chars(&label)
        {
            return Err("房间显示名称最多 64 个字符（UTF-8 不超过 250 字节）且不能包含控制或隐藏格式字符".into());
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

        let parsed_host_virtual_ip = match input
            .host_virtual_ip
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(
                parse_private_host_ipv4(raw)
                    .map_err(|_| {
                        format!(
                            "房主虚拟 IP 必须是私有内网单播地址（10.x.x.x / 172.16-31.x.x / 192.168.x.x，末位 1~254）：`{raw}`"
                        )
                    })?
                    .to_string(),
            ),
            None => None,
        };
        let mut host_virtual_ip = parsed_host_virtual_ip.or_else(|| {
            if !is_editing && input.role == RoomRole::Host {
                let occupied = detect_occupied_ipv4_networks();
                Some(suggest_room_host_vip(&room_name, &occupied))
            } else {
                None
            }
        });

        let local_virtual_ip = match input
            .local_virtual_ip
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            None => None,
            Some(raw) => {
                let ip = parse_private_host_ipv4(raw)?;
                if input.role == RoomRole::Host {
                    // For Host rooms, pinning local_virtual_ip pins the room's host_virtual_ip too.
                    host_virtual_ip = Some(ip.to_string());
                } else {
                    let effective_host = host_virtual_ip
                        .as_deref()
                        .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
                        .unwrap_or_else(|| HOST_DEFAULT_VIP.parse().unwrap());
                    let ho = effective_host.octets();
                    let lo = ip.octets();
                    if ho[0] != lo[0] || ho[1] != lo[1] || ho[2] != lo[2] {
                        return Err(format!(
                            "成员固定 IP `{ip}` 必须与房主在同一网段（{}.{}.{}.x）",
                            ho[0], ho[1], ho[2]
                        ));
                    }
                    if ip == effective_host {
                        return Err(format!(
                            "成员固定 IP `{ip}` 不能与房主 IP 相同，请更换末位数字"
                        ));
                    }
                }
                Some(ip.to_string())
            }
        };

        let encrypted_secret = self
            .store
            .encrypt_secret(&room_secret)
            .map_err(|e| e.to_string())?;
        let now = Utc::now();
        let is_existing_room = existing_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let id = existing_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        let mut clean_presets = Vec::new();
        for pid in &input.game_presets {
            if clean_presets.len() >= super::MAX_GAME_PRESETS {
                break;
            }
            let trimmed = pid.trim();
            if !trimmed.is_empty() && !clean_presets.iter().any(|x| x == trimmed) {
                clean_presets.push(trimmed.to_string());
            }
        }
        let clean_broadcast_ports =
            crate::config::sanitize_broadcast_ports(&input.broadcast_ports, self.listen_port);

        // Compute all virtual `/24` subnets belonging to this room (always including default `10.144.144.0/24`
        // when no explicit host VIP is set) so partial-range overlaps like `10.144.144.128/25` are caught too.
        let mut room_virtual_subnets: Vec<std::net::Ipv4Addr> = Vec::new();
        let effective_host_v4 = host_virtual_ip
            .as_deref()
            .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
            .unwrap_or_else(|| HOST_DEFAULT_VIP.parse().unwrap());
        let ho = effective_host_v4.octets();
        room_virtual_subnets.push(std::net::Ipv4Addr::new(ho[0], ho[1], ho[2], 0));
        if let Some(lv) = local_virtual_ip
            .as_deref()
            .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
        {
            let lo = lv.octets();
            let net = std::net::Ipv4Addr::new(lo[0], lo[1], lo[2], 0);
            if !room_virtual_subnets.contains(&net) {
                room_virtual_subnets.push(net);
            }
        }

        let mut clean_proxy_networks: Vec<ProxyNetworkRule> = Vec::new();
        for rule in &input.proxy_networks {
            if clean_proxy_networks.len() >= 8 {
                break;
            }
            let raw_cidr = rule.cidr.trim();
            if raw_cidr.is_empty() {
                continue;
            }
            let (cidr_net, cidr_prefix, norm_cidr) =
                validate_private_cidr_or_host_ip(raw_cidr, 16, 32)?;
            if room_virtual_subnets
                .iter()
                .any(|&vnet| crate::network::cidrs_overlap(cidr_net, cidr_prefix, vnet, 24))
            {
                return Err(format!(
                    "分享子网 `{norm_cidr}` 与本房间的虚拟网段冲突，请更换其他子网"
                ));
            }
            let norm_mapped = match rule
                .mapped_cidr
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                None => None,
                Some(raw_map) => {
                    let (map_net, map_prefix, norm_map) =
                        validate_private_cidr_or_host_ip(raw_map, 16, 32)?;
                    if map_prefix != cidr_prefix {
                        return Err(format!(
                            "映射网段 `{norm_map}` 的掩码长度（/{map_prefix}）必须与原始网段 `{norm_cidr}`（/{cidr_prefix}）一致"
                        ));
                    }
                    if room_virtual_subnets
                        .iter()
                        .any(|&vnet| crate::network::cidrs_overlap(map_net, map_prefix, vnet, 24))
                    {
                        return Err(format!(
                            "映射网段 `{norm_map}` 与本房间的虚拟网段冲突，请更换其他映射网段"
                        ));
                    }
                    if norm_map == norm_cidr {
                        None
                    } else {
                        Some(norm_map)
                    }
                }
            };
            if !clean_proxy_networks.iter().any(|x| x.cidr == norm_cidr) {
                clean_proxy_networks.push(ProxyNetworkRule {
                    cidr: norm_cidr,
                    mapped_cidr: norm_mapped,
                });
            }
        }

        let mut clean_accept_routes: Vec<String> = Vec::new();
        for raw_route in &input.accept_routes {
            if clean_accept_routes.len() >= 16 {
                break;
            }
            let trimmed = raw_route.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (route_net, route_prefix, norm_route) =
                validate_private_cidr_or_host_ip(trimmed, 12, 32)?;
            if room_virtual_subnets
                .iter()
                .any(|&vnet| crate::network::cidrs_overlap(route_net, route_prefix, vnet, 24))
            {
                return Err(format!(
                    "放行远端网段 `{norm_route}` 与本房间的虚拟网段冲突（请让远端配置防冲突映射网段）"
                ));
            }
            if !clean_accept_routes.contains(&norm_route) {
                clean_accept_routes.push(norm_route);
            }
        }

        let mut clean_wol_devices: Vec<WolDevice> = Vec::new();
        for dev in &input.wol_devices {
            if clean_wol_devices.len() >= 16 {
                break;
            }
            let raw_mac = dev.mac.trim();
            if raw_mac.is_empty() {
                continue;
            }
            let (_, norm_mac) = crate::wol::parse_and_normalize_mac(raw_mac)?;
            let clean_name = dev.name.trim();
            let name = if clean_name.is_empty() {
                format!("设备 {}", &norm_mac[norm_mac.len().saturating_sub(5)..])
            } else {
                if clean_name.chars().count() > 48
                    || crate::models::has_forbidden_control_or_format_chars(clean_name)
                {
                    return Err("唤醒设备名称最多 48 个字符且不能包含控制或隐藏格式字符".into());
                }
                clean_name.to_string()
            };
            let clean_relay_ip = match dev
                .relay_ip
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                None => None,
                Some(raw_ip) => Some(parse_private_host_ipv4(raw_ip)?.to_string()),
            };
            let dev_id = if dev.id.trim().is_empty() {
                uuid::Uuid::new_v4().to_string()
            } else {
                dev.id.trim().to_string()
            };
            if !clean_wol_devices.iter().any(|x| x.mac == norm_mac) {
                clean_wol_devices.push(WolDevice {
                    id: dev_id,
                    name,
                    mac: norm_mac,
                    relay_ip: clean_relay_ip,
                });
            }
        }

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
            local_virtual_ip: local_virtual_ip.clone(),
            proxy_networks: clean_proxy_networks.clone(),
            accept_routes: clean_accept_routes.clone(),
            allow_wol_relay: input.allow_wol_relay,
            wol_whitelist_only: input.wol_whitelist_only,
            wol_devices: clean_wol_devices.clone(),
            updated_at: now,
        };

        let all_presets = self.all_game_presets();
        self.mutate_persisted(|cfg| {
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
            Ok(())
        })
        .await?;

        let profile = RoomProfile {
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
            local_virtual_ip,
            proxy_networks: clean_proxy_networks,
            accept_routes: clean_accept_routes,
            allow_wol_relay: input.allow_wol_relay,
            wol_whitelist_only: input.wol_whitelist_only,
            wol_devices: clean_wol_devices,
            updated_at: now,
        };

        // Immediately propagate WoL relay toggle / MAC whitelist changes (both start and revoke)
        // to any live session backed by this room (serialized with `session_op_lock`).
        // SECURITY: if room_name, room_secret, or role changed, NEVER apply the new room's WoL
        // allowlist to the old room's live session — immediately revoke any old WoL listener instead.
        if is_existing_room {
            self.sync_live_wol_for_room(&profile).await;
        }

        self.broadcast_snapshot().await;

        Ok(profile)
    }

    pub async fn select_room(&self, id: &str) -> Result<(), String> {
        let all_presets = self.all_game_presets();
        self.mutate_persisted(|cfg| {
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
            Ok(())
        })
        .await?;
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
        if target_room_name.is_some() {
            let slots = self.sessions.read().await.clone();
            for slot in slots {
                let s = slot.info.read().await;
                let matches_room = slot.room_id.as_deref() == Some(id);
                if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting)
                    && matches_room
                {
                    return Err("该房间正在联机中，请先断开联机后再删除".into());
                }
            }
        }

        self.mutate_persisted(|cfg| {
            cfg.rooms.retain(|r| r.id != id);
            cfg.port_forwards
                .retain(|r| r.room_id.as_deref() != Some(id));
            cfg.settings.auto_start_room_ids.retain(|rid| rid != id);
            if cfg.active_room_id.as_deref() == Some(id) {
                cfg.active_room_id = cfg.rooms.first().map(|r| r.id.clone());
            }
            Ok(())
        })
        .await?;
        self.broadcast_snapshot().await;
        Ok(())
    }

    /// Synchronize WoL relay authorization & MAC whitelist onto any live session backed by `room`
    /// (strictly gated on `pro_mode` and matching room identity so revoked MACs or Simple Mode
    /// take effect immediately without waiting for reconnect).
    async fn sync_live_wol_for_room(self: &Arc<Self>, room: &RoomProfile) {
        let _op_guard = self.session_op_lock.lock().await;
        // Re-read the latest persisted room config & pro_mode AFTER acquiring the op lock so
        // concurrent `upsert_room` / `update_room_wol_devices` (e.g. revoking WoL) can never be
        // overwritten by a stale snapshot captured outside the lock.
        let (pro_mode, latest_room) = {
            let cfg = self.persisted.read().await;
            let latest = cfg.rooms.iter().find(|r| r.id == room.id).cloned().map(
                |stored| {
                    let room_secret = match self.store.decrypt_secret(&stored.encrypted_secret) {
                        Ok(secret) => secret,
                        Err(e) => {
                            tracing::warn!(
                                "sync_live_wol_for_room failed to decrypt room `{}` secret: {e}",
                                stored.id
                            );
                            String::new()
                        }
                    };
                    (stored, room_secret)
                },
            );
            (cfg.settings.pro_mode, latest)
        };
        let live_slots = self.sessions.read().await.clone();
        for slot in live_slots {
            if slot.room_id.as_deref() != Some(room.id.as_str()) {
                continue;
            }
            let Some((stored_room, room_secret)) = latest_room.as_ref() else {
                // Room was deleted concurrently: revoke any live WoL listener for it.
                if let Some(wol) = slot.wol_listener.lock().await.take() {
                    wol.stop();
                }
                slot.info.write().await.allow_wol_relay = false;
                continue;
            };
            let effective_allow = pro_mode && stored_room.allow_wol_relay;
            let next_mac_vec = if effective_allow && stored_room.wol_whitelist_only {
                Some(
                    stored_room
                        .wol_devices
                        .iter()
                        .map(|d| d.mac.clone())
                        .collect::<Vec<_>>(),
                )
            } else {
                None
            };
            let (identity_changed, live_room_name, live_room_secret) = {
                let mut lr = slot.last_req.write().await;
                let changed = lr.room_name != stored_room.room_name
                    || lr.room_secret != *room_secret
                    || lr.role != stored_room.role;
                if !changed {
                    lr.allow_wol_relay = effective_allow;
                    lr.wol_allowed_macs = next_mac_vec.clone();
                }
                (changed, lr.room_name.clone(), lr.room_secret.clone())
            };
            if identity_changed || !effective_allow {
                if let Some(wol) = slot.wol_listener.lock().await.take() {
                    wol.stop();
                }
                slot.info.write().await.allow_wol_relay = false;
            } else {
                let allowed_set = next_mac_vec
                    .map(|v| v.into_iter().collect::<std::collections::HashSet<String>>());
                let mut wol_guard = slot.wol_listener.lock().await;
                if let Some(ref wol) = *wol_guard {
                    wol.set_allowed_macs(allowed_set);
                } else {
                    let (is_ready_tun, local_v4) = {
                        let s = slot.info.read().await;
                        (
                            s.status == SessionStatus::Connected && s.mode == NetworkMode::Tun,
                            s.virtual_ip.parse::<std::net::Ipv4Addr>().ok(),
                        )
                    };
                    if is_ready_tun {
                        if let Some(vip) = local_v4 {
                            let (wol_log_tx, mut wol_log_rx) =
                                tokio::sync::mpsc::unbounded_channel::<(String, String)>();
                            let state_wol = Arc::clone(self);
                            tokio::spawn(async move {
                                while let Some((lvl, msg)) = wol_log_rx.recv().await {
                                    state_wol.append_log(&lvl, "wol", msg).await;
                                }
                            });
                            let listener = crate::wol::WolRelayListener::start(
                                vip,
                                live_room_name,
                                live_room_secret,
                                allowed_set,
                                wol_log_tx,
                            );
                            *wol_guard = Some(listener);
                            slot.info.write().await.allow_wol_relay = true;
                        }
                    }
                }
            }
        }
    }

    /// Atomically replace ONLY `wol_devices` on a saved room without touching its secret,
    /// WoL relay authorization flag, whitelist policy, or any other concurrent room edits.
    pub async fn update_room_wol_devices(
        self: &Arc<Self>,
        id: &str,
        wol_devices: Vec<WolDevice>,
    ) -> Result<RoomProfile, String> {
        let mut clean_wol_devices: Vec<WolDevice> = Vec::new();
        for dev in &wol_devices {
            if clean_wol_devices.len() >= 16 {
                break;
            }
            let raw_mac = dev.mac.trim();
            if raw_mac.is_empty() {
                continue;
            }
            let (_, norm_mac) = crate::wol::parse_and_normalize_mac(raw_mac)?;
            let clean_name = dev.name.trim();
            let name = if clean_name.is_empty() {
                format!("设备 {}", &norm_mac[norm_mac.len().saturating_sub(5)..])
            } else {
                if clean_name.chars().count() > 48
                    || crate::models::has_forbidden_control_or_format_chars(clean_name)
                {
                    return Err("唤醒设备名称最多 48 个字符且不能包含控制或隐藏格式字符".into());
                }
                clean_name.to_string()
            };
            let clean_relay_ip = match dev
                .relay_ip
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                None => None,
                Some(raw_ip) => Some(parse_private_host_ipv4(raw_ip)?.to_string()),
            };
            let dev_id = if dev.id.trim().is_empty() {
                uuid::Uuid::new_v4().to_string()
            } else {
                dev.id.trim().to_string()
            };
            if !clean_wol_devices.iter().any(|x| x.mac == norm_mac) {
                clean_wol_devices.push(WolDevice {
                    id: dev_id,
                    name,
                    mac: norm_mac,
                    relay_ip: clean_relay_ip,
                });
            }
        }

        let updated = self
            .mutate_persisted(|cfg| {
                let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == id) else {
                    return Err("未找到对应的房间".into());
                };
                let room_secret = match self.store.decrypt_secret(&room.encrypted_secret) {
                    Ok(secret) => secret,
                    Err(e) => {
                        tracing::warn!(
                            "update_room_wol_devices failed to decrypt room `{}` secret: {e}",
                            room.id
                        );
                        return Err(format!("房间密码解密失败，无法更新唤醒设备: {e}"));
                    }
                };
                room.wol_devices = clean_wol_devices.clone();
                room.updated_at = Utc::now();
                Ok(RoomProfile {
                    id: room.id.clone(),
                    label: room.label.clone(),
                    role: room.role,
                    mode: room.mode,
                    room_name: room.room_name.clone(),
                    room_secret,
                    peer_uris: room.peer_uris.clone(),
                    use_public_relays: room.use_public_relays,
                    civ6_addon: room.civ6_addon,
                    broadcast_relay: room.broadcast_relay,
                    broadcast_ports: room.broadcast_ports.clone(),
                    game_presets: room.game_presets.clone(),
                    host_virtual_ip: room.host_virtual_ip.clone(),
                    local_virtual_ip: room.local_virtual_ip.clone(),
                    proxy_networks: room.proxy_networks.clone(),
                    accept_routes: room.accept_routes.clone(),
                    allow_wol_relay: room.allow_wol_relay,
                    wol_whitelist_only: room.wol_whitelist_only,
                    wol_devices: room.wol_devices.clone(),
                    updated_at: room.updated_at,
                })
            })
            .await?;
        self.sync_live_wol_for_room(&updated).await;
        self.broadcast_snapshot().await;
        Ok(updated)
    }

    /// Rotate a saved room's secret in one click, hot-reloading any live session backed by it.
    pub async fn rotate_room_secret(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<RotateRoomSecretResponse, String> {
        let _op_guard = self.session_op_lock.lock().await;
        let (_, new_secret) = generate_random_room_credentials();
        let new_secret_enc = self
            .store
            .encrypt_secret(&new_secret)
            .map_err(|e| format!("加密新房间密码失败: {e}"))?;

        let (updated_room, room_label, prev_secret_enc, prev_updated_at) = self
            .mutate_persisted(|cfg| {
                let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == id) else {
                    return Err("未找到对应的房间".into());
                };
                let prev_secret_enc = room.encrypted_secret.clone();
                let prev_updated_at = room.updated_at;
                room.encrypted_secret = new_secret_enc.clone();
                room.updated_at = Utc::now();
                let public_room = RoomProfile {
                    id: room.id.clone(),
                    label: room.label.clone(),
                    role: room.role,
                    mode: room.mode,
                    room_name: room.room_name.clone(),
                    room_secret: new_secret.clone(),
                    peer_uris: room.peer_uris.clone(),
                    use_public_relays: room.use_public_relays,
                    civ6_addon: room.civ6_addon,
                    broadcast_relay: room.broadcast_relay,
                    broadcast_ports: room.broadcast_ports.clone(),
                    game_presets: room.game_presets.clone(),
                    host_virtual_ip: room.host_virtual_ip.clone(),
                    local_virtual_ip: room.local_virtual_ip.clone(),
                    proxy_networks: room.proxy_networks.clone(),
                    accept_routes: room.accept_routes.clone(),
                    allow_wol_relay: room.allow_wol_relay,
                    wol_whitelist_only: room.wol_whitelist_only,
                    wol_devices: room.wol_devices.clone(),
                    updated_at: room.updated_at,
                };
                Ok((
                    public_room,
                    room.label.clone(),
                    prev_secret_enc,
                    prev_updated_at,
                ))
            })
            .await?;

        let live_slots: Vec<_> = {
            let slots = self.sessions.read().await.clone();
            let mut matched = Vec::new();
            for slot in slots {
                if slot.room_id.as_deref() != Some(id) {
                    continue;
                }
                let status = slot.info.read().await.status;
                if matches!(status, SessionStatus::Connected | SessionStatus::Starting) {
                    matched.push(slot);
                }
            }
            matched
        };

        let mut reloaded = false;
        let mut reloaded_slots: Vec<(String, bool, crate::models::StartSessionRequest)> = Vec::new();
        for slot in live_slots {
            let prev_req = slot.last_req.read().await.clone();
            let mut reload_req = prev_req.clone();
            reload_req.room_secret = new_secret.clone();
            if let Err(e) = self
                .start_session_locked(
                    reload_req,
                    slot.is_ephemeral,
                    false,
                    Some(slot.session_id.clone()),
                )
                .await
            {
                // 1. Restore persisted secret first so future joins use the old password again.
                let rollback_res = self
                    .mutate_persisted(|cfg| {
                        if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == id) {
                            room.encrypted_secret = prev_secret_enc.clone();
                            room.updated_at = prev_updated_at;
                        }
                        Ok(())
                    })
                    .await;
                if let Err(ref rb_err) = rollback_res {
                    tracing::error!(
                        "重置房间「{room_label}」密钥热重载失败后回滚持久化密钥写盘失败: {rb_err}"
                    );
                }

                // 2. Earlier slots already reloaded onto `new_secret` must also be rolled back onto
                // the old password so a partial multi-slot failure never splits the live room.
                let mut partial_live_new_secret = false;
                if !reloaded_slots.is_empty() {
                    match self.store.decrypt_secret(&prev_secret_enc) {
                        Ok(prev_secret) if !prev_secret.trim().is_empty() => {
                            for (sid, is_ephemeral, prev_slot_req) in &reloaded_slots {
                                let mut restore_req = prev_slot_req.clone();
                                restore_req.room_secret = prev_secret.clone();
                                if let Err(rb_err) = self
                                    .start_session_locked(
                                        restore_req,
                                        *is_ephemeral,
                                        false,
                                        Some(sid.clone()),
                                    )
                                    .await
                                {
                                    partial_live_new_secret = true;
                                    tracing::error!(
                                        "房间「{room_label}」密钥轮换回滚时，会话 {sid} 恢复旧密码失败（可能仍在使用新密钥）: {rb_err}"
                                    );
                                }
                            }
                        }
                        Ok(_) => {
                            partial_live_new_secret = true;
                            tracing::error!(
                                "房间「{room_label}」旧密钥为空，无法回滚已用新密钥重载的联机会话"
                            );
                        }
                        Err(dec_err) => {
                            partial_live_new_secret = true;
                            tracing::error!(
                                "房间「{room_label}」旧密钥解密失败，无法回滚已用新密钥重载的联机会话: {dec_err}"
                            );
                        }
                    }
                }

                self.append_log(
                    "warn",
                    "rooms",
                    format!(
                        "重置房间「{room_label}」密钥后热重载失败: {e}（持久化密钥回滚: {}{}）",
                        if rollback_res.is_ok() {
                            "已恢复旧密码"
                        } else {
                            "写盘失败"
                        },
                        if partial_live_new_secret {
                            "；部分会话可能仍在新密钥"
                        } else {
                            ""
                        }
                    ),
                )
                .await;
                self.broadcast_snapshot().await;

                let mut err_msg = match rollback_res {
                    Ok(()) => e,
                    Err(rb_err) => format!(
                        "{e}（回滚持久化密钥写盘失败: {rb_err}；持久化密钥可能与当前实际连接状态不一致，请检查磁盘后重试）"
                    ),
                };
                if partial_live_new_secret {
                    err_msg.push_str(
                        "（部分联机会话回滚失败或无法回滚，可能仍在使用新密钥运行，请手动断开并重新连接后再试）",
                    );
                }
                return Err(err_msg);
            }
            reloaded = true;
            reloaded_slots.push((slot.session_id.clone(), slot.is_ephemeral, prev_req));
        }

        let invite = match self
            .generate_invite(GenerateInviteRequest {
                include_secret: true,
                include_relays: true,
                room_id: Some(id.to_string()),
            })
            .await
        {
            Ok(invite) => invite,
            Err(e) => {
                let reload_note = if reloaded {
                    "（已自动热重载联机）"
                } else {
                    ""
                };
                tracing::warn!(
                    "房间「{room_label}」密钥已重置并生效{reload_note}，但生成新邀请码失败: {e}"
                );
                self.append_log(
                    "warn",
                    "rooms",
                    format!(
                        "已重置房间「{room_label}」密钥{reload_note}，但生成新邀请码失败: {e}（新密钥已生效，请稍后重试生成邀请码）"
                    ),
                )
                .await;
                self.broadcast_snapshot().await;
                return Err(format!(
                    "房间「{room_label}」密钥已重置并生效{reload_note}，但生成新邀请码失败：{e}"
                ));
            }
        };
        self.append_log(
            "ok",
            "rooms",
            format!(
                "已重置房间「{room_label}」密钥，旧邀请码已失效{}",
                if reloaded {
                    "（已自动热重载联机）"
                } else {
                    ""
                }
            ),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(RotateRoomSecretResponse {
            room: updated_room,
            invite_code: invite.invite_code,
            reloaded,
        })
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

        let collect_custom_forwards = |rules: &[PortForwardRule]| -> Vec<InvitePortForward> {
            let mut out = Vec::new();
            for r in rules {
                if !r.enabled || r.preset_id.is_some() {
                    continue;
                }
                let entry = InvitePortForward {
                    name: r.name.clone(),
                    protocol: r.protocol,
                    local_port: r.local_port,
                    remote_port: r.remote_port,
                };
                if !out.contains(&entry) {
                    out.push(entry);
                    if out.len() >= 16 {
                        break;
                    }
                }
            }
            out
        };

        let compact_invite_relays = |raw_uris: &[String],
                                     use_public: bool,
                                     relays: &[RelayNode],
                                     connected_name: Option<&str>|
         -> Vec<String> {
            let public_uri_set: HashSet<&str> = relays
                .iter()
                .filter(|r| r.is_public)
                .map(|r| r.uri.as_str())
                .collect();
            let mut private_uris: Vec<String> = Vec::new();
            for u in raw_uris {
                if !public_uri_set.contains(u.as_str()) && !private_uris.contains(u) {
                    private_uris.push(u.clone());
                    if private_uris.len() >= 8 {
                        break;
                    }
                }
            }
            if !use_public {
                return private_uris;
            }
            // Public-relay room: include all private relays + at most ONE anchor public relay
            // (preferring the live connected relay, then fastest reachable public relay) so invite
            // links stay ultra-short (~60 chars) while guaranteeing both peers meet on a common node.
            if private_uris.is_empty() {
                let anchor = connected_name
                    .and_then(|cname| {
                        relays
                            .iter()
                            .find(|r| r.is_public && r.enabled && r.name == cname)
                            .map(|r| r.uri.clone())
                    })
                    .or_else(|| {
                        let mut pubs: Vec<&RelayNode> = relays
                            .iter()
                            .filter(|r| r.is_public && r.enabled && r.reachable != Some(false))
                            .collect();
                        pubs.sort_by(|a, b| {
                            a.last_rtt_ms
                                .unwrap_or(500.0)
                                .partial_cmp(&b.last_rtt_ms.unwrap_or(500.0))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        });
                        pubs.first().map(|r| r.uri.clone())
                    })
                    .or_else(|| raw_uris.first().cloned());
                if let Some(a) = anchor {
                    private_uris.push(a);
                }
            }
            private_uris
        };

        let (
            room_name,
            room_secret,
            room_label,
            mode,
            host_vip,
            peer_uris,
            use_public_relays,
            civ6_suggested,
            broadcast_suggested,
            broadcast_ports,
            room_presets,
            custom_port_forwards,
        ) = if use_live_session {
            let slot = focused_slot.as_ref().unwrap();
            let secret = slot.room_secret.read().await.clone();
            let is_civ6_owner =
                self.civ6_owner_session_id.read().await.as_deref() == Some(slot.session_id.as_str());
            let civ6_for_slot = is_civ6_owner && self.civ6.lock().await.is_enabled();
            let (bports_for_slot, last_use_public, last_presets) = {
                let lr = slot.last_req.read().await;
                (
                    lr.broadcast_ports.clone(),
                    lr.use_public_relays,
                    lr.game_presets.clone(),
                )
            };
            // Strictly scope invite presets & custom forwards to THIS room / ephemeral session.
            let (presets_for_slot, custom_fws, effective_use_public, compact_peers, invite_label) =
                if let Some(ref rid) = slot.room_id {
                    let cfg = self.persisted.read().await;
                    let room_rules: Vec<PortForwardRule> = cfg
                        .port_forwards
                        .iter()
                        .filter(|r| r.enabled && r.room_id.as_deref() == Some(rid.as_str()))
                        .cloned()
                        .collect();
                    let mut ids: HashSet<String> = room_rules
                        .iter()
                        .filter_map(|r| r.preset_id.clone())
                        .collect();
                    let stored_opt = cfg.rooms.iter().find(|r| &r.id == rid);
                    let use_pub = stored_opt.map(|s| s.use_public_relays).unwrap_or(true);
                    if let Some(stored) = stored_opt {
                        for pid in &stored.game_presets {
                            ids.insert(pid.clone());
                        }
                    }
                    let presets = all_presets
                        .iter()
                        .filter(|p| !p.requires_special_adapter && ids.contains(&p.id))
                        .map(|p| p.id.clone())
                        .collect::<Vec<_>>();
                    let custom = collect_custom_forwards(&room_rules);
                    let peers = compact_invite_relays(
                        &session.peer_uris,
                        use_pub,
                        &cfg.relays,
                        session.connected_relay_name.as_deref(),
                    );
                    let lbl = stored_opt
                        .map(|s| s.label.trim().to_string())
                        .filter(|l| !l.is_empty() && l != &session.room_name);
                    (presets, custom, use_pub, peers, lbl)
                } else {
                    let eph_rules = slot.ephemeral_port_forwards.read().await.clone();
                    let mut ids: HashSet<String> = eph_rules
                        .iter()
                        .filter(|r| r.enabled)
                        .filter_map(|r| r.preset_id.clone())
                        .collect();
                    for pid in &last_presets {
                        ids.insert(pid.clone());
                    }
                    let presets = all_presets
                        .iter()
                        .filter(|p| !p.requires_special_adapter && ids.contains(&p.id))
                        .map(|p| p.id.clone())
                        .collect::<Vec<_>>();
                    let custom = collect_custom_forwards(&eph_rules);
                    let use_pub = last_use_public.unwrap_or(true);
                    let cfg = self.persisted.read().await;
                    let peers = compact_invite_relays(
                        &session.peer_uris,
                        use_pub,
                        &cfg.relays,
                        session.connected_relay_name.as_deref(),
                    );
                    let trimmed_lbl = session.label.trim();
                    let is_auto_temp = trimmed_lbl.is_empty()
                        || trimmed_lbl == session.room_name
                        || trimmed_lbl.starts_with("临时房间 (");
                    let lbl = (!is_auto_temp).then(|| trimmed_lbl.to_string());
                    (presets, custom, use_pub, peers, lbl)
                };
            let live_bports = if session.broadcast_relay && session.mode == NetworkMode::Tun {
                let is_broadcast_owner = self
                    .broadcast_owner_session_id
                    .read()
                    .await
                    .as_deref()
                    == Some(slot.session_id.as_str());
                if !is_broadcast_owner {
                    bports_for_slot
                } else {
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
                }
            } else {
                Vec::new()
            };
            (
                session.room_name,
                secret,
                invite_label,
                session.mode,
                session.host_virtual_ip,
                compact_peers,
                effective_use_public,
                civ6_for_slot,
                session.broadcast_relay && session.mode == NetworkMode::Tun,
                live_bports,
                presets_for_slot,
                custom_fws,
            )
        } else {
            let cfg = self.persisted.read().await;
            let explicit_id = req.room_id.as_deref().filter(|s| !s.trim().is_empty());
            let focused_bound_room_id = focused_slot.as_ref().and_then(|s| s.room_id.as_deref());
            // Security: resolve strictly by explicit room_id -> focused slot's bound room_id -> active_room_id.
            // NEVER fall back to matching by `room_name` alone (would risk sharing another same-named room's secret).
            let stored = if let Some(id) = explicit_id {
                cfg.rooms.iter().find(|r| r.id == id)
            } else if let Some(bound_id) = focused_bound_room_id {
                cfg.rooms.iter().find(|r| r.id == bound_id)
            } else {
                cfg.active_room_id
                    .as_deref()
                    .and_then(|id| cfg.rooms.iter().find(|r| r.id == id))
            }
            .ok_or_else(|| "未找到当前房间配置，请先创建或选择一个房间".to_string())?;
            let (matching_slot_host_vip, matching_relay_name) = {
                let slots = self.sessions.read().await.clone();
                let mut matched_vip = None;
                let mut matched_relay = None;
                for slot in slots {
                    if slot.room_id.as_deref() == Some(stored.id.as_str()) {
                        let s = slot.info.read().await;
                        if !s.host_virtual_ip.is_empty() {
                            matched_vip = Some(s.host_virtual_ip.clone());
                            matched_relay = s.connected_relay_name.clone();
                            break;
                        }
                    }
                }
                (matched_vip, matched_relay)
            };
            let active_host_vip = matching_slot_host_vip
                .or_else(|| {
                    if explicit_id.is_none()
                        && focused_bound_room_id == Some(stored.id.as_str())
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
            let sec = match self.store.decrypt_secret(&stored.encrypted_secret) {
                Ok(s) if !s.trim().is_empty() => Some(s),
                Ok(_) => {
                    if req.include_secret {
                        return Err("房间密码为空，无法生成含密码的邀请口令，请先重置房间密钥".into());
                    }
                    None
                }
                Err(e) => {
                    tracing::warn!("generate_invite failed to decrypt room `{}` secret: {e}", stored.room_name);
                    if req.include_secret {
                        return Err(
                            "房间密码无法解密（本地密钥文件可能已变更），请先重置房间密钥后再分享含密码口令"
                                .into(),
                        );
                    }
                    None
                }
            };
            let mut raw_uris = stored.peer_uris.clone();
            for r in cfg.relays.iter().filter(|r| !r.is_public && r.enabled) {
                if !raw_uris.contains(&r.uri) {
                    raw_uris.push(r.uri.clone());
                }
            }
            let uris = compact_invite_relays(
                &raw_uris,
                stored.use_public_relays,
                &cfg.relays,
                matching_relay_name.as_deref(),
            );
            let room_rules: Vec<PortForwardRule> = cfg
                .port_forwards
                .iter()
                .filter(|r| r.enabled && r.room_id.as_deref() == Some(stored.id.as_str()))
                .cloned()
                .collect();
            let mut preset_ids: HashSet<String> = room_rules
                .iter()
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
            let custom = collect_custom_forwards(&room_rules);
            let invite_label = (!stored.label.trim().is_empty()
                && stored.label.trim() != stored.room_name)
                .then(|| stored.label.trim().to_string());
            (
                stored.room_name.clone(),
                sec,
                invite_label,
                stored.mode,
                active_host_vip,
                uris,
                stored.use_public_relays,
                stored.civ6_addon,
                stored.broadcast_relay && stored.mode == NetworkMode::Tun,
                if stored.broadcast_relay && stored.mode == NetworkMode::Tun {
                    stored.broadcast_ports.clone()
                } else {
                    Vec::new()
                },
                presets,
                custom,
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
            label: room_label,
            peer_uris: if req.include_relays {
                peer_uris
            } else {
                Vec::new()
            },
            use_public_relays,
            recommended_mode: mode,
            host_virtual_ip: host_vip,
            game_presets: room_presets,
            custom_port_forwards,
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
