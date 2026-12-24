use std::net::Ipv4Addr;
use std::sync::Arc;

use chrono::Utc;

use crate::config::generate_random_room_credentials;
use crate::easytier::parse_subnet_prefix;
use crate::models::{
    ContinuousPingReport, ContinuousPingRequest, NetworkMode, PokePeerRequest, PortForwardRule,
    RoomProfile, RoomProfileInput, RoomRole, SessionStatus, StartSessionRequest,
    ToggleAcceptRouteRequest, WakeWolRequest, WakeWolResponse, WolDevice,
};
use crate::network::{detect_occupied_ipv4_networks, suggest_room_host_vip, Ipv4Network};
use crate::poke::{send_poke_udp, OUTGOING_PER_TARGET_COOLDOWN};
use crate::wol::{parse_and_normalize_mac, send_signed_wol_via_peer};

use crate::state::AppState;

use super::collect_default_relay_uris;

impl AppState {
    /// Start an ephemeral (temporary) quick Host room without cluttering Saved Rooms.
    pub async fn start_quick_ephemeral_host(
        self: &Arc<Self>,
        mode: Option<NetworkMode>,
        concurrent: bool,
    ) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        let (room_name, room_secret) = generate_random_room_credentials();
        let (nickname, preferred_mode, enable_kcp, peer_uris) = {
            let cfg = self.persisted.read().await;
            (
                cfg.settings.nickname.clone(),
                mode.unwrap_or(cfg.settings.preferred_mode),
                cfg.settings.enable_kcp,
                collect_default_relay_uris(&cfg, true),
            )
        };
        let mut occupied = detect_occupied_ipv4_networks();
        for s in self.sessions.read().await.iter() {
            let info = s.info.read().await;
            if info.mode == NetworkMode::Tun {
                let (a, b, c) = parse_subnet_prefix(&info.host_virtual_ip);
                occupied.push(Ipv4Network::from_prefix(Ipv4Addr::new(a, b, c, 1), 24));
            }
        }
        let suggested_vip = suggest_room_host_vip(&room_name, &occupied);

        self.start_session_locked(
            StartSessionRequest {
                role: RoomRole::Host,
                nickname,
                room_name: room_name.clone(),
                room_secret,
                mode: preferred_mode,
                peer_uris,
                enable_kcp,
                virtual_ip_override: None,
                host_virtual_ip_override: Some(suggested_vip),
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                civ6_addon: false,
                concurrent,
                room_id: None,
                label: Some(format!("临时房间 ({room_name})")),
                game_presets: Vec::new(),
                use_public_relays: Some(true),
                custom_port_forwards: Vec::new(),
                proxy_networks: Vec::new(),
                accept_routes: Vec::new(),
                allow_wol_relay: false,
                wol_allowed_macs: None,
                enable_quic_proxy: false,
                latency_first: false,
                use_smoltcp: false,
                listen_port: None,
                mtu: None,
                force_relay: false,
                disable_auto_relay_fallback: false,
                auto_virtual_ip: None,
                civ6_host_ip_override: None,
            },
            true,
            false,
            None,
        )
        .await
    }

    /// Manually bookmark the currently running (temporary) session into Saved Rooms.
    pub async fn save_current_session_as_room(
        self: &Arc<Self>,
        custom_label: Option<String>,
        session_id: Option<&str>,
    ) -> Result<RoomProfile, String> {
        static SAVE_CURRENT_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
            std::sync::OnceLock::new();
        let _save_guard = SAVE_CURRENT_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _op_guard = self.session_op_lock.lock().await;
        let Some(slot) = self.find_slot(session_id).await else {
            return Err("当前没有正在运行的房间".into());
        };
        let session = slot.info.read().await.clone();
        if !matches!(
            session.status,
            SessionStatus::Connected | SessionStatus::Starting
        ) || session.room_name.trim().is_empty()
        {
            return Err("当前没有正在运行的房间".into());
        }
        let Some(secret) = slot
            .room_secret
            .read()
            .await
            .clone()
            .filter(|s| !s.is_empty())
        else {
            return Err("无法获取当前房间密码".into());
        };
        let existing_room = {
            let cfg = self.persisted.read().await;
            let decrypted = self.store.decrypt_rooms(&cfg.rooms);
            if let Some(ref bound_rid) = slot.room_id {
                decrypted.into_iter().find(|r| &r.id == bound_rid)
            } else {
                // Security: NEVER match saved rooms by `room_name` alone — require identical
                // room_name, role, and non-empty room_secret so an untrusted ephemeral room
                // can never overwrite or inject rules into an unrelated saved room.
                decrypted.into_iter().find(|r| {
                    r.room_name == session.room_name
                        && r.role == session.role
                        && !r.room_secret.is_empty()
                        && r.room_secret == secret
                })
            }
        };
        let label = custom_label
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let suffix = session
                    .room_name
                    .strip_prefix("lan-")
                    .unwrap_or(&session.room_name);
                format!("联机房 · {suffix}")
            });
        let (
            saved_presets,
            saved_peers,
            saved_bports,
            saved_use_public,
            saved_wol_whitelist_only,
            saved_wol_devices,
        ) = {
            let lr = slot.last_req.read().await;
            let wol_devices = lr
                .wol_allowed_macs
                .as_ref()
                .map(|macs| {
                    macs.iter()
                        .filter_map(|m| {
                            let (_, norm) = parse_and_normalize_mac(m).ok()?;
                            let tail = &norm[norm.len().saturating_sub(5)..];
                            Some(WolDevice {
                                id: String::new(),
                                name: format!("设备 {tail}"),
                                mac: norm,
                                relay_ip: None,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            (
                lr.game_presets.clone(),
                lr.peer_uris.clone(),
                lr.broadcast_ports.clone(),
                lr.use_public_relays.unwrap_or(true),
                lr.wol_allowed_macs.is_some(),
                wol_devices,
            )
        };
        let is_civ6_owner = self
            .civ6_owner_session_id
            .read()
            .await
            .as_deref()
            == Some(slot.session_id.as_str());
        let civ6_addon_active = if is_civ6_owner {
            self.civ6.lock().await.is_enabled()
        } else {
            false
        };
        let ephemeral_forwards: Vec<PortForwardRule> =
            slot.ephemeral_port_forwards.read().await.clone();
        let (saved, created_new) = if let Some(found) = existing_room {
            (found, false)
        } else {
            let saved = self
                .upsert_room(
                    None,
                    RoomProfileInput {
                        label,
                        role: session.role,
                        mode: session.mode,
                        room_name: session.room_name.clone(),
                        room_secret: secret,
                        peer_uris: saved_peers,
                        use_public_relays: saved_use_public,
                        civ6_addon: civ6_addon_active,
                        broadcast_relay: session.broadcast_relay,
                        broadcast_ports: saved_bports,
                        game_presets: saved_presets,
                        host_virtual_ip: (!session.host_virtual_ip.is_empty())
                            .then_some(session.host_virtual_ip.clone()),
                        local_virtual_ip: None,
                        proxy_networks: session.proxy_networks.clone(),
                        accept_routes: session.accept_routes.clone(),
                        allow_wol_relay: session.allow_wol_relay,
                        wol_whitelist_only: saved_wol_whitelist_only,
                        wol_devices: saved_wol_devices,
                    },
                )
                .await?;
            (saved, true)
        };
        // Migrate ephemeral port forwards onto the saved room, deduplicating by
        // (room_id, preset_id, local_port, remote_port, protocol).
        if !ephemeral_forwards.is_empty() {
            let saved_id = saved.id.clone();
            let migrated = self
                .mutate_persisted_opt(|cfg| {
                    let mut changed = false;
                    for mut rule in ephemeral_forwards {
                        let duplicate = cfg.port_forwards.iter().any(|existing| {
                            existing.room_id.as_deref() == Some(saved_id.as_str())
                                && existing.preset_id == rule.preset_id
                                && existing.local_port == rule.local_port
                                && existing.remote_port == rule.remote_port
                                && existing.protocol == rule.protocol
                        });
                        if duplicate {
                            continue;
                        }
                        // Mint a distinct rule ID for the persisted copy so deleting the live
                        // ephemeral rule never leaves an unremovable duplicate ID in persisted config.
                        rule.id = uuid::Uuid::new_v4().to_string();
                        rule.room_id = Some(saved_id.clone());
                        cfg.port_forwards.push(rule);
                        changed = true;
                    }
                    Ok((changed, changed))
                })
                .await
                .map_err(|e| format!("房间已保存，但迁移端口转发规则失败: {e}"))?;
            if migrated {
                self.broadcast_snapshot().await;
            }
        }
        if created_new {
            self.append_log(
                "ok",
                "room",
                format!("已将当前临时房间保存为常用房间「{}」", saved.label),
            )
            .await;
        }
        Ok(saved)
    }

    /// One-click fix for dual-host virtual IP conflict: switch focused active session from Host -> Client.
    pub async fn switch_active_role_to_client(
        self: &Arc<Self>,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        let Some(slot) = self.find_slot(session_id).await else {
            return Err("当前未在联机中，无法切换角色".into());
        };
        let mut req = slot.last_req.read().await.clone();
        if req.role == RoomRole::Client {
            return Ok(());
        }
        req.role = RoomRole::Client;
        req.virtual_ip_override = None;
        req.auto_virtual_ip = None;

        let mut prev_persisted = None;
        if let Some(ref rid) = slot.room_id {
            let rid_owned = rid.clone();
            let prev = {
                let cfg = self.persisted.read().await;
                cfg.rooms
                    .iter()
                    .find(|r| r.id == rid_owned)
                    .map(|r| (r.role, r.local_virtual_ip.clone(), r.updated_at))
            };
            if let Some((prev_role, prev_local, prev_updated)) = prev {
                if let Err(e) = self
                    .mutate_persisted_opt(|cfg| {
                        if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == rid_owned) {
                            room.role = RoomRole::Client;
                            room.local_virtual_ip = None;
                            room.updated_at = Utc::now();
                            Ok(((), true))
                        } else {
                            Ok(((), false))
                        }
                    })
                    .await
                {
                    return Err(format!("保存房间角色变更失败: {e}"));
                }
                prev_persisted = Some((prev_role, prev_local, prev_updated));
            }
        }
        self.append_log(
            "info",
            "session",
            format!(
                "已将房间「{}」切换为「加入者」角色，正在自动重连以消除虚拟 IP 冲突...",
                slot.label
            ),
        )
        .await;
        if let Err(e) = self
            .start_session_locked(req, slot.is_ephemeral, false, Some(slot.session_id.clone()))
            .await
        {
            if let (Some(ref rid), Some((prev_role, prev_local, prev_updated))) =
                (&slot.room_id, prev_persisted)
            {
                let rid_owned = rid.clone();
                let rollback_res = self
                    .mutate_persisted_opt(|cfg| {
                        if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == rid_owned) {
                            room.role = prev_role;
                            room.local_virtual_ip = prev_local;
                            room.updated_at = prev_updated;
                            Ok(((), true))
                        } else {
                            Ok(((), false))
                        }
                    })
                    .await;
                if let Err(rb_err) = rollback_res {
                    self.append_log(
                        "error",
                        "session",
                        format!(
                            "切换角色失败后回滚房间「{}」配置写盘失败: {rb_err}",
                            slot.label
                        ),
                    )
                    .await;
                }
                self.broadcast_snapshot().await;
            }
            return Err(e);
        }
        Ok(())
    }

    /// Send an authenticated virtual-LAN UDP poke to an online peer inside a TUN session.
    pub async fn poke_peer(&self, req: PokePeerRequest) -> Result<String, String> {
        let target_ip: Ipv4Addr = req
            .target_ip
            .trim()
            .parse()
            .map_err(|_| "目标成员虚拟 IP 无效".to_string())?;
        let Some(slot) = self.find_slot(req.session_id.as_deref()).await else {
            return Err("当前未在联机房间中".into());
        };
        let (status, mode, local_vip_str, room_name, my_nick) = {
            let s = slot.info.read().await;
            (
                s.status,
                s.mode,
                s.virtual_ip.clone(),
                s.room_name.clone(),
                s.nickname.clone(),
            )
        };
        if status != SessionStatus::Connected {
            return Err("当前房间尚未连接就绪".into());
        }
        if mode != NetworkMode::Tun {
            return Err("当前房间为免权限模式，无法使用虚拟局域网通知".into());
        }
        let local_vip: Ipv4Addr = local_vip_str
            .parse()
            .map_err(|_| "本机虚拟 IP 尚未就绪".to_string())?;
        if target_ip == local_vip {
            return Err("不能戳自己".into());
        }
        let lo = local_vip.octets();
        let to = target_ip.octets();
        if to[0] != lo[0] || to[1] != lo[1] || to[2] != lo[2] || to[3] == 0 || to[3] == 255 {
            return Err("目标成员虚拟 IP 不在当前房间虚拟子网内".into());
        }

        // Verify target IP is currently a live non-self, non-public-server peer in this room
        let target_name = {
            let peers = slot.peers.read().await;
            peers
                .iter()
                .find(|p| {
                    !p.is_self
                        && !p.is_public_server
                        && p.virtual_ip == target_ip.to_string()
                })
                .map(|p| {
                    if p.hostname.trim().is_empty() {
                        p.virtual_ip.clone()
                    } else {
                        p.hostname.clone()
                    }
                })
        }
        .ok_or_else(|| "对方当前不在此房间在线列表中".to_string())?;

        let secret = slot
            .room_secret
            .read()
            .await
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "当前房间凭证不可用".to_string())?;

        // Enforce per-target outgoing cooldown before sending, and only record it after send succeeds.
        let key = (slot.session_id.clone(), target_ip);
        {
            let now = std::time::Instant::now();
            let cds = self.poke_cooldowns.lock().await;
            if let Some(&prev) = cds.get(&key) {
                if now.duration_since(prev) < OUTGOING_PER_TARGET_COOLDOWN {
                    let remain = (OUTGOING_PER_TARGET_COOLDOWN - now.duration_since(prev))
                        .as_secs()
                        .max(1);
                    return Err(format!("操作太频繁，请 {remain} 秒后再试"));
                }
            }
        }

        send_poke_udp(local_vip, target_ip, &room_name, &secret, &my_nick).await?;
        {
            let now = std::time::Instant::now();
            let mut cds = self.poke_cooldowns.lock().await;
            if cds.len() >= 128 {
                cds.retain(|_, t| now.duration_since(*t) < std::time::Duration::from_secs(60));
            }
            cds.insert(key, now);
        }
        Ok(target_name)
    }

    /// Send an authenticated Wake-on-LAN request either directly onto the local LAN
    /// (when `relay_ip` equals this device's virtual IP) or via an online virtual-LAN relay peer
    /// (e.g. an always-on home OpenWrt router / NAS / PC with `allow_wol_relay == true`).
    pub async fn wake_wol_device(&self, req: WakeWolRequest) -> Result<WakeWolResponse, String> {
        let (_, mac_norm) = parse_and_normalize_mac(&req.mac)?;
        let Some(slot) = self.find_slot(req.session_id.as_deref()).await else {
            return Err("当前未在联机房间中，请先连接房间后再远程唤醒".into());
        };
        let (status, mode, local_vip_str, host_vip_str, room_name, my_nick) = {
            let s = slot.info.read().await;
            (
                s.status,
                s.mode,
                s.virtual_ip.clone(),
                s.host_virtual_ip.clone(),
                s.room_name.clone(),
                s.nickname.clone(),
            )
        };
        if status != SessionStatus::Connected {
            return Err("当前房间尚未连接就绪".into());
        }
        let local_vip: Ipv4Addr = local_vip_str
            .parse()
            .map_err(|_| "本机虚拟 IP 尚未就绪".to_string())?;
        let relay_str = req
            .relay_ip
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&host_vip_str);
        let relay_ip: Ipv4Addr = relay_str
            .parse()
            .map_err(|_| format!("代发节点虚拟 IP 无效：`{relay_str}`"))?;
        let lo = local_vip.octets();
        let ro = relay_ip.octets();
        if ro[0] != lo[0] || ro[1] != lo[1] || ro[2] != lo[2] || ro[3] == 0 || ro[3] == 255 {
            return Err(format!("代发节点虚拟 IP `{relay_ip}` 不在当前房间虚拟子网内"));
        }

        if relay_ip != local_vip {
            if mode != NetworkMode::Tun {
                return Err("远程代发 WoL 需要本机使用虚拟局域网 (TUN) 模式".into());
            }
            let peer_online = {
                let peers = slot.peers.read().await;
                peers.iter().any(|p| {
                    !p.is_self
                        && !p.is_public_server
                        && p.virtual_ip == relay_ip.to_string()
                })
            };
            if !peer_online {
                return Err(format!(
                    "代发节点 {relay_ip} 当前不在此房间在线列表中，请确认该路由器/常驻主机已上线"
                ));
            }
        }

        let secret = slot
            .room_secret
            .read()
            .await
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "当前房间凭证不可用".to_string())?;

        let msg = send_signed_wol_via_peer(
            local_vip,
            relay_ip,
            &room_name,
            &secret,
            &my_nick,
            &mac_norm,
        )
        .await?;
        self.append_log("ok", "wol", msg.clone()).await;
        Ok(WakeWolResponse {
            ok: true,
            mac: mac_norm,
            relay_ip: relay_ip.to_string(),
            message: msg,
        })
    }

    /// One-click toggle of a discovered remote private CIDR (`/12..=/32`) into the active room's `accept_routes`,
    /// persisting to the saved room profile (if backed by one) and smoothly hot-reloading the session.
    pub async fn toggle_accept_route(
        self: &Arc<Self>,
        req: ToggleAcceptRouteRequest,
    ) -> Result<Vec<String>, String> {
        let _op_guard = self.session_op_lock.lock().await;
        let pro_mode = self.persisted.read().await.settings.pro_mode;
        if !pro_mode {
            return Err("请先在「设置」中开启「专业组网模式」后再管理远端共享网段".into());
        }
        let (net, prefix, norm_cidr) =
            crate::network::validate_private_cidr_or_host_ip(&req.cidr, 12, 32)?;
        let Some(slot) = self.find_slot(req.session_id.as_deref()).await else {
            return Err("当前未在联机房间中".into());
        };
        let (local_vip, room_id, status, session_mode) = {
            let info = slot.info.read().await;
            (
                info.virtual_ip
                    .parse::<Ipv4Addr>()
                    .ok()
                    .or_else(|| info.host_virtual_ip.parse::<Ipv4Addr>().ok()),
                slot.room_id.clone(),
                info.status,
                info.mode,
            )
        };
        if status == SessionStatus::Starting {
            return Err("房间正在启动中，请稍候片刻再切换远端网段".into());
        }
        let is_connected = status == SessionStatus::Connected;
        if req.accept {
            if session_mode == NetworkMode::NoTun {
                return Err("免权限模式没有虚拟网卡，请先切换到 TUN 模式后再放行远端网段".into());
            }
            let advertised = {
                let peers = slot.peers.read().await;
                peers
                    .iter()
                    .filter(|p| !p.is_self && !p.is_public_server)
                    .any(|p| {
                        p.proxy_cidrs.iter().any(|c| {
                            crate::network::validate_private_cidr_or_host_ip(c, 12, 32)
                                .is_ok_and(|(_, _, norm)| norm == norm_cidr)
                        })
                    })
            };
            if !advertised {
                return Err(format!(
                    "远端在线成员当前未广播网段 `{norm_cidr}`，请在房间编辑中手动配置或等待分享端上线"
                ));
            }
            if local_vip.is_some_and(|vip| {
                let o = vip.octets();
                crate::network::cidrs_overlap(
                    net,
                    prefix,
                    Ipv4Addr::new(o[0], o[1], o[2], 0),
                    24,
                )
            }) {
                return Err(format!(
                    "远端网段 `{norm_cidr}` 与本房间虚拟网段冲突，无法放行"
                ));
            }
            let live_tun_nets = self.live_tun_subnets().await;
            if crate::network::cidr_overlaps_local_physical_lan_excluding(&norm_cidr, &live_tun_nets)
            {
                return Err(format!(
                    "远端网段 {norm_cidr} 与本机局域网冲突，已拒绝放行；请让分享端改用其他映射网段。"
                ));
            }
        }

        let (previous_routes, updated_routes, reload_req) = {
            let mut lr = slot.last_req.write().await;
            let previous_routes = lr.accept_routes.clone();
            if req.accept {
                if !lr.accept_routes.contains(&norm_cidr) {
                    if lr.accept_routes.len() >= 16 {
                        return Err("单房间最多放行 16 条远端网段".into());
                    }
                    lr.accept_routes.push(norm_cidr.clone());
                }
            } else {
                lr.accept_routes.retain(|c| c != &norm_cidr);
            }
            (previous_routes, lr.accept_routes.clone(), lr.clone())
        };

        if let Some(ref rid) = room_id {
            let rid_owned = rid.clone();
            let routes_save = updated_routes.clone();
            if let Err(e) = self
                .mutate_persisted_opt(|cfg| {
                    if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == rid_owned) {
                        room.accept_routes = routes_save;
                        room.updated_at = Utc::now();
                        Ok(((), true))
                    } else {
                        Ok(((), false))
                    }
                })
                .await
            {
                slot.last_req.write().await.accept_routes = previous_routes;
                return Err(format!("保存远端网段授权变更失败: {e}"));
            }
        }

        if is_connected {
            let reason = if req.accept {
                "已一键放行远端共享网段"
            } else {
                "已取消放行远端共享网段"
            };
            self.append_log(
                "info",
                "session",
                format!("检测到{reason}，正在热重载房间「{}」使其立即生效...", slot.label),
            )
            .await;
            if let Err(e) = self
                .start_session_locked(
                    reload_req,
                    slot.is_ephemeral,
                    false,
                    Some(slot.session_id.clone()),
                )
                .await
            {
                slot.last_req.write().await.accept_routes = previous_routes.clone();
                if let Some(ref rid) = room_id {
                    let rid_owned = rid.clone();
                    let prev_save = previous_routes.clone();
                    if let Err(rb_err) = self
                        .mutate_persisted_opt(|cfg| {
                            if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == rid_owned) {
                                room.accept_routes = prev_save;
                                room.updated_at = Utc::now();
                                Ok(((), true))
                            } else {
                                Ok(((), false))
                            }
                        })
                        .await
                    {
                        self.append_log(
                            "error",
                            "session",
                            format!(
                                "热重载失败后回滚房间「{}」远端网段配置写盘失败: {rb_err}",
                                slot.label
                            ),
                        )
                        .await;
                    }
                }
                self.append_log(
                    "warn",
                    "session",
                    format!("热重载失败，已回滚远端网段变更: {e}"),
                )
                .await;
                self.broadcast_snapshot().await;
                return Err(e);
            }
        }
        Ok(updated_routes)
    }

    /// Run continuous latency/jitter/loss diagnostics against a private LAN IP, enriching the report
    /// with live EasyTier peer route/protocol metadata if the target is in the active room.
    pub async fn ping_target(&self, req: ContinuousPingRequest) -> ContinuousPingReport {
        let trimmed = req.target_ip.trim();
        let (route_type, tunnel_proto) = if let Some(slot) = self.find_slot(req.session_id.as_deref()).await {
            let peers = slot.peers.read().await;
            peers
                .iter()
                .find(|p| p.virtual_ip == trimmed)
                .map(|p| (Some(p.route_type.clone()), Some(p.tunnel_proto.clone())))
                .unwrap_or((None, None))
        } else {
            (None, None)
        };
        crate::network::run_continuous_ping(
            trimmed,
            req.port,
            req.count.unwrap_or(5),
            route_type,
            tunnel_proto,
        )
        .await
    }
}
