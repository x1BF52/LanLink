use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{mpsc, Mutex, RwLock};

use crate::config::normalize_easytier_uri;
use crate::easytier::{
    assign_virtual_ip, discover_easytier_binaries, parse_subnet_prefix, EasyTierRunner,
    HOST_DEFAULT_VIP,
};
use crate::lan_broadcast::LanBroadcastRelay;
use crate::models::{
    ActiveSessionInfo, NetworkMode, PeerInfo, PortForwardRule, PortProtocol, RoomProfile,
    RoomRole, SessionStatus, StartSessionRequest,
};
use crate::poke::PokeListener;
use crate::wol::{parse_and_normalize_mac, WolRelayListener};
use crate::network::{
    cleanup_windows_virtual_lan_firewall_rule_for, detect_occupied_ipv4_networks_excluding,
    has_linux_tun_capability, is_elevated_admin, pick_non_conflicting_host_vip_cidr,
    suggest_room_host_vip, Ipv4Network,
};
#[cfg(windows)]
use crate::network::{
    fix_windows_firewall_for_lanlink_adapter, set_lanlink_adapter_metric_win32_for,
};

use crate::state::{AppState, SessionSlot, SessionTrafficTracker, MAX_CONCURRENT_SESSIONS};

use super::{collect_default_relay_uris, expand_protocols, pick_free_dev_name};

/// Minimal delta mutations applied by background poller tasks inside `session_op_lock`
/// onto the latest `slot.last_req` so concurrent same-generation user toggles are never lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionAutoAdjustment {
    SyncHostVip(String),
    AvoidClientVipConflict(String),
}

pub(crate) fn apply_session_auto_adjustment(
    req: &mut StartSessionRequest,
    adjustment: SessionAutoAdjustment,
) {
    match adjustment {
        SessionAutoAdjustment::SyncHostVip(next_vip) => {
            req.host_virtual_ip_override = Some(next_vip);
            req.auto_virtual_ip = None;
        }
        SessionAutoAdjustment::AvoidClientVipConflict(new_vip) => {
            req.auto_virtual_ip = Some(new_vip);
        }
    }
}

impl AppState {
    /// Verify that a persisted saved room still holds the same identity (name, decrypted secret,
    /// and role) as a running/reloading session before inheriting its Pro config, port forwards,
    /// or WoL MAC whitelist authorization across hot-reload or async `Starting` transitions.
    fn saved_room_matches_identity(
        &self,
        room: &crate::models::StoredRoomProfile,
        room_name: &str,
        room_secret: &str,
        role: RoomRole,
    ) -> bool {
        if room.role != role || room.room_name != room_name.trim() {
            return false;
        }
        self.store
            .decrypt_secret(&room.encrypted_secret)
            .is_ok_and(|stored| stored == room_secret.trim())
    }
    pub async fn start_active_room(
        self: &Arc<Self>,
        room_id: Option<&str>,
        concurrent: bool,
    ) -> Result<(), String> {
        // Acquire `session_op_lock` BEFORE reading & decrypting the saved room so concurrent
        // secret rotation or room deletion can never race a queued start into using stale creds.
        let _op_guard = self.session_op_lock.lock().await;
        let (profile, nickname, enable_kcp, selected_relays) = {
            let cfg = self.persisted.read().await;
            let target_id = room_id
                .map(|s| s.to_string())
                .or_else(|| cfg.active_room_id.clone())
                .ok_or_else(|| "请先创建或选择一个房间".to_string())?;
            let stored = cfg
                .rooms
                .iter()
                .find(|r| r.id == target_id)
                .ok_or_else(|| "选中的房间配置不存在".to_string())?;
            let secret = self
                .store
                .decrypt_secret(&stored.encrypted_secret)
                .map_err(|_| "解密房间口令失败，请重新编辑保存房间".to_string())?;
            let profile = RoomProfile {
                id: stored.id.clone(),
                label: stored.label.clone(),
                role: stored.role,
                mode: stored.mode,
                room_name: stored.room_name.clone(),
                room_secret: secret,
                peer_uris: stored.peer_uris.clone(),
                use_public_relays: stored.use_public_relays,
                civ6_addon: stored.civ6_addon,
                broadcast_relay: stored.broadcast_relay,
                broadcast_ports: stored.broadcast_ports.clone(),
                game_presets: stored.game_presets.clone(),
                host_virtual_ip: stored.host_virtual_ip.clone(),
                local_virtual_ip: stored.local_virtual_ip.clone(),
                proxy_networks: stored.proxy_networks.clone(),
                accept_routes: stored.accept_routes.clone(),
                allow_wol_relay: stored.allow_wol_relay,
                wol_whitelist_only: stored.wol_whitelist_only,
                wol_devices: stored.wol_devices.clone(),
                updated_at: stored.updated_at,
            };

            let relay_uris = collect_default_relay_uris(&cfg, profile.use_public_relays);

            (
                profile,
                cfg.settings.nickname.clone(),
                cfg.settings.enable_kcp,
                relay_uris,
            )
        };

        let mut peer_uris = profile.peer_uris.clone();
        for u in selected_relays {
            if !peer_uris.contains(&u) {
                peer_uris.push(u);
            }
        }

        let wol_allowed_macs = if profile.allow_wol_relay && profile.wol_whitelist_only {
            Some(
                profile
                    .wol_devices
                    .iter()
                    .map(|d| d.mac.clone())
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };

        self.start_session_locked(
            StartSessionRequest {
                role: profile.role,
                nickname,
                room_name: profile.room_name,
                room_secret: profile.room_secret,
                mode: profile.mode,
                peer_uris,
                enable_kcp,
                virtual_ip_override: profile.local_virtual_ip,
                host_virtual_ip_override: profile.host_virtual_ip,
                broadcast_relay: profile.broadcast_relay,
                broadcast_ports: profile.broadcast_ports,
                civ6_addon: profile.civ6_addon,
                concurrent,
                room_id: Some(profile.id),
                label: Some(profile.label),
                game_presets: profile.game_presets,
                use_public_relays: Some(profile.use_public_relays),
                custom_port_forwards: Vec::new(),
                proxy_networks: profile.proxy_networks,
                accept_routes: profile.accept_routes,
                allow_wol_relay: profile.allow_wol_relay,
                wol_allowed_macs,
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
            false,
            profile.civ6_addon,
            None,
        )
        .await
    }

    pub async fn start_session(self: &Arc<Self>, req: StartSessionRequest) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        // Security (P0-01): NEVER implicitly associate a roomless/temporary session with a saved
        // room by `room_name` alone — an untrusted invite sharing a room name must never inherit
        // local saved room IDs, presets, broadcast settings, or Pro authorizations.
        let (
            matched_room_id,
            matched_label,
            matched_civ6,
            matched_broadcast,
            matched_broadcast_ports,
            matched_presets,
        ) = if let Some(ref explicit_id) = req.room_id {
            let cfg = self.persisted.read().await;
            if let Some(r) = cfg.rooms.iter().find(|r| &r.id == explicit_id) {
                // Security: verify that the supplied room credentials actually match the saved room
                // so a caller cannot attach arbitrary credentials to an existing `room_id` and inherit
                // its port forwards, presets, or WoL MAC whitelist authorization.
                let stored_secret = self
                    .store
                    .decrypt_secret(&r.encrypted_secret)
                    .map_err(|_| "无法解密目标已保存房间的密码，请重新编辑房间后再连接".to_string())?;
                if r.room_name != req.room_name.trim() || stored_secret != req.room_secret.trim() {
                    return Err("请求凭据与指定已保存房间不匹配，已拒绝启动".into());
                }
                (
                    Some(r.id.clone()),
                    Some(r.label.clone()),
                    r.civ6_addon,
                    r.broadcast_relay,
                    r.broadcast_ports.clone(),
                    r.game_presets.clone(),
                )
            } else {
                (None, None, false, false, Vec::new(), Vec::new())
            }
        } else {
            (None, None, false, false, Vec::new(), Vec::new())
        };
        let is_ephemeral = matched_room_id.is_none();
        let effective_civ6 = req.civ6_addon || matched_civ6;
        let req = StartSessionRequest {
            room_id: matched_room_id,
            label: req.label.or(matched_label),
            broadcast_relay: req.broadcast_relay || matched_broadcast,
            broadcast_ports: if req.broadcast_ports.is_empty() {
                matched_broadcast_ports
            } else {
                req.broadcast_ports
            },
            civ6_addon: effective_civ6,
            game_presets: if req.game_presets.is_empty() {
                matched_presets
            } else {
                req.game_presets
            },
            auto_virtual_ip: None,
            ..req
        };
        self.start_session_locked(req, is_ephemeral, effective_civ6, None)
            .await
    }

    /// Switch the UI focus to a specific active session slot in multi-connect mode.
    pub async fn focus_session(&self, session_id: &str) -> Result<(), String> {
        let trimmed = session_id.trim();
        let slots = self.sessions.read().await;
        if !slots.iter().any(|s| s.session_id == trimmed) {
            return Err("指定的联机会话不存在或已断开".into());
        }
        // Keep the existence check and focus write in one critical section following the
        // canonical lock order `sessions -> focused_session_id` to close the check/write race.
        *self.focused_session_id.write().await = Some(trimmed.to_string());
        drop(slots);
        self.broadcast_snapshot().await;
        Ok(())
    }

    /// Internal locked entry point for starting or replacing a session slot.
    /// - When `replace_slot_id` is `Some(id)`: replaces ONLY that slot (used by mode switch / hot-reload).
    ///   If the new engine fails to start AFTER tearing down the old slot, automatically restores the
    ///   previous session configuration so transient hot-reload errors never silently drop a live room.
    /// - When `req.concurrent` is `true` (Desktop only): keeps existing active slots running and adds a new slot.
    /// - Otherwise: tears down existing active slots first (single-room behavior).
    pub(crate) async fn start_session_locked(
        self: &Arc<Self>,
        req: StartSessionRequest,
        is_ephemeral: bool,
        force_civ6_addon: bool,
        replace_slot_id: Option<String>,
    ) -> Result<(), String> {
        let rollback_snapshot = if let Some(ref repl_id) = replace_slot_id {
            if let Some(old_slot) = self.find_slot(Some(repl_id.as_str())).await {
                let mut prev_req = old_slot.last_req.read().await.clone();
                let prev_civ6 = old_slot.info.read().await.civ6_addon;
                prev_req.civ6_addon = prev_civ6;
                let prev_ephemeral = old_slot.is_ephemeral;
                let prev_ephemeral_forwards = old_slot.ephemeral_port_forwards.read().await.clone();
                Some((
                    repl_id.clone(),
                    prev_req,
                    prev_ephemeral,
                    prev_civ6,
                    prev_ephemeral_forwards,
                ))
            } else {
                None
            }
        } else {
            None
        };

        let res = self
            .start_session_locked_inner(
                req,
                is_ephemeral,
                force_civ6_addon,
                replace_slot_id,
                false,
                None,
            )
            .await;

        if let Err(ref err_msg) = res {
            if let Some((
                repl_id,
                mut prev_req,
                prev_ephemeral,
                prev_civ6,
                prev_ephemeral_forwards,
            )) = rollback_snapshot
            {
                let old_slot_gone = self.find_slot(Some(repl_id.as_str())).await.is_none();
                if old_slot_gone && !self.is_shutting_down() {
                    // Pass `Some(repl_id)` so the restored slot preserves the EXACT original
                    // `session_id` and `other_slots` leaves any surviving sibling rooms untouched.
                    prev_req.concurrent = false;
                    self.append_log(
                        "warn",
                        "session",
                        format!("热重载启动失败（{err_msg}），正在自动恢复原联机会话..."),
                    )
                    .await;
                    if let Err(rec_err) = self
                        .start_session_locked_inner(
                            prev_req,
                            prev_ephemeral,
                            prev_civ6,
                            Some(repl_id),
                            true,
                            Some(prev_ephemeral_forwards),
                        )
                        .await
                    {
                        self.append_log(
                            "error",
                            "session",
                            format!("自动恢复原联机会话失败: {rec_err}"),
                        )
                        .await;
                    }
                }
            }
        }
        res
    }

    async fn start_session_locked_inner(
        self: &Arc<Self>,
        mut req: StartSessionRequest,
        is_ephemeral: bool,
        force_civ6_addon: bool,
        replace_slot_id: Option<String>,
        is_rollback: bool,
        rollback_ephemeral_forwards: Option<Vec<PortForwardRule>>,
    ) -> Result<(), String> {
        // Simple <-> Pro runtime isolation:
        // In Simple Mode (`pro_mode == false`), Pro-only overrides (pinned VIP, subnet routes,
        // smoltcp, custom listen port, MTU) are ignored at runtime without deleting saved config.
        let (pro_mode, cfg_kcp, cfg_quic, cfg_latency_first, cfg_smoltcp, cfg_listen_port, cfg_mtu) = {
            let s = &self.persisted.read().await.settings;
            (
                s.pro_mode,
                s.enable_kcp,
                s.enable_quic_proxy,
                s.latency_first,
                s.use_smoltcp,
                s.listen_port,
                s.mtu,
            )
        };
        // TCP acceleration (KCP / QUIC) and Latency-First routing benefit regular multiplayer too!
        // On hot-reload/mode-switch (`replace_slot_id.is_some()`), always re-sync from latest
        // global settings so disabling QUIC / latency_first / use_smoltcp takes effect cleanly.
        let mut per_req_quic_override = false;
        let mut kcp_suppressed_by_quic = false;
        if !is_rollback {
            // Rollback restores the exact previously running engine parameters; never re-apply
            // global hot-reload overrides on top of the rollback snapshot.
            if replace_slot_id.is_some() {
                req.enable_quic_proxy = cfg_quic;
                req.enable_kcp = cfg_kcp && !cfg_quic;
                kcp_suppressed_by_quic = cfg_quic;
                req.latency_first = cfg_latency_first;
            } else {
                if req.enable_quic_proxy && !cfg_quic {
                    per_req_quic_override = true;
                }
                req.enable_quic_proxy = req.enable_quic_proxy || cfg_quic;
                if req.enable_quic_proxy {
                    req.enable_kcp = false;
                    kcp_suppressed_by_quic = true;
                }
                req.latency_first = req.latency_first || cfg_latency_first;
            }
        }

        if !is_rollback {
            // Keep snapshot fields untouched during rollback.
            if !pro_mode {
                req.virtual_ip_override = None;
                req.proxy_networks.clear();
                req.accept_routes.clear();
                req.allow_wol_relay = false;
                req.wol_allowed_macs = None;
                req.use_smoltcp = false;
                req.listen_port = None;
                req.mtu = None;
            } else {
                // Pro fields are hydrated by the caller (initial start / restart_session) or by
                // `update_settings` on a Simple -> Pro transition. Normal hot-reload/rollback must
                // preserve explicit per-call disables and cleared fields.
                req.use_smoltcp = if replace_slot_id.is_some() {
                    cfg_smoltcp
                } else {
                    req.use_smoltcp || cfg_smoltcp
                };
                // Only apply global fixed listen_port when no other concurrent room is already running,
                // preventing guaranteed bind collisions in multi-room concurrent mode.
                let has_other_live = if req.concurrent && replace_slot_id.is_none() {
                    !self.sessions.read().await.is_empty()
                } else if let Some(ref repl_id) = replace_slot_id {
                    self.sessions
                        .read()
                        .await
                        .iter()
                        .any(|s| s.session_id != *repl_id)
                } else {
                    false
                };
                if replace_slot_id.is_some() {
                    req.listen_port = if has_other_live { None } else { cfg_listen_port };
                    req.mtu = cfg_mtu;
                } else {
                    if !has_other_live && req.listen_port.is_none() {
                        req.listen_port = cfg_listen_port;
                    }
                    if req.mtu.is_none() {
                        req.mtu = cfg_mtu;
                    }
                }
            }
        }

        // Canonicalize & validate `accept_routes` (strict RFC1918 /12../32) and reject any
        // route overlapping this host's physical LAN (covers direct API start, hot-reload,
        // and keeps Android VpnService's `slot.info.accept_routes` 100% consistent with TOML).
        let live_tun_nets = self.live_tun_subnets().await;
        let mut conflicting_accept_routes: Vec<String> = Vec::new();
        let mut clean_accept_routes: Vec<String> = Vec::new();
        for raw_r in &req.accept_routes {
            let Ok((_, _, norm_r)) = crate::network::validate_private_cidr_or_host_ip(raw_r, 12, 32)
            else {
                continue;
            };
            if crate::network::cidr_overlaps_local_physical_lan_excluding(&norm_r, &live_tun_nets) {
                conflicting_accept_routes.push(norm_r);
                continue;
            }
            if !clean_accept_routes.contains(&norm_r) && clean_accept_routes.len() < 16 {
                clean_accept_routes.push(norm_r);
            }
        }
        req.accept_routes = clean_accept_routes;
        if !conflicting_accept_routes.is_empty() {
            self.append_log(
                "warn",
                "session",
                format!(
                    "已自动跳过与本机物理局域网冲突的远端路由: {}",
                    conflicting_accept_routes.join(", ")
                ),
            )
            .await;
        }

        let trimmed_room_name = req.room_name.trim().to_string();
        let trimmed_room_secret = req.room_secret.trim().to_string();
        if trimmed_room_name.is_empty() {
            return Err("房间名称不能为空".into());
        }
        if trimmed_room_name.chars().count() > 64 || trimmed_room_name.len() > 250 {
            return Err("房间名称长度不能超过 64 个字符（且 UTF-8 不超过 250 字节）".into());
        }
        if trimmed_room_secret.is_empty() {
            return Err("房间密码不能为空（EasyTier 将使用密码进行端到端加密）".into());
        }
        if trimmed_room_secret.chars().count() > 128 || trimmed_room_secret.len() > 250 {
            return Err("房间密码长度不能超过 128 个字符（且 UTF-8 不超过 250 字节）".into());
        }
        if crate::models::has_forbidden_control_or_format_chars(&trimmed_room_name)
            || crate::models::has_forbidden_control_or_format_chars(&trimmed_room_secret)
        {
            return Err("房间名称或密码不能包含控制字符、双向格式字符或换行符".into());
        }
        let trimmed_nick = req.nickname.trim();
        if !trimmed_nick.is_empty()
            && (trimmed_nick.chars().count() > 32
                || crate::models::has_forbidden_control_or_format_chars(trimmed_nick))
        {
            return Err("联机昵称长度不能超过 32 个字符，且不能包含控制字符或双向格式字符".into());
        }

        // Android strictly allows 1 active session (single VpnService).
        let effective_concurrent =
            cfg!(not(target_os = "android")) && req.concurrent && replace_slot_id.is_none();

        if !effective_concurrent && replace_slot_id.is_none() {
            *self.last_error_session.write().await = None;
        }

        // Preserve Civ6 and ephemeral port forwards when replacing an existing slot (inspected BEFORE teardown!).
        // Respect explicit request intent (`req.civ6_addon` / `req.broadcast_relay` / `req.broadcast_ports`)
        // so `restart_session` can cleanly disable addons or reset broadcast ports to default 4445.
        let was_civ6_enabled = force_civ6_addon || req.civ6_addon;
        let mut was_ephemeral_port_forwards: Option<Vec<PortForwardRule>> =
            rollback_ephemeral_forwards;
        let mut preserve_session_id: Option<String> = None;

        if let Some(ref repl_id) = replace_slot_id {
            if let Some(old_slot) = self.find_slot(Some(repl_id.as_str())).await {
                if old_slot.room_id.is_none() && was_ephemeral_port_forwards.is_none() {
                    was_ephemeral_port_forwards =
                        Some(old_slot.ephemeral_port_forwards.read().await.clone());
                }
            }
            preserve_session_id = Some(repl_id.clone());
        } else if effective_concurrent {
            // Multi-connect conflict checks BEFORE touching any running session!
            let active_slots = self.sessions.read().await.clone();
            if active_slots.len() >= MAX_CONCURRENT_SESSIONS {
                return Err(format!(
                    "最多同时连接 {MAX_CONCURRENT_SESSIONS} 个房间，请先断开一个房间再添加"
                ));
            }
            for existing in &active_slots {
                let info = existing.info.read().await;
                if info.room_name.eq_ignore_ascii_case(&trimmed_room_name) {
                    return Err(format!(
                        "房间「{}」已在连接中，无需重复连接",
                        existing.label
                    ));
                }
            }
        }

        // Gather occupied subnets, TUN adapter names, and No-TUN ports from OTHER slots that will remain live.
        // All validation runs BEFORE tearing down `replace_slot_id` or existing sessions so any validation
        // or TUN subnet conflict error never destroys an already-running room!
        let other_slots: Vec<Arc<SessionSlot>> = if effective_concurrent {
            self.sessions.read().await.clone()
        } else if let Some(ref repl_id) = replace_slot_id {
            self.sessions
                .read()
                .await
                .iter()
                .filter(|s| s.session_id != *repl_id)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let mut other_tun_subnets: Vec<(Ipv4Network, String)> = Vec::new();
        let mut used_dev_names: Vec<String> = Vec::new();
        let mut other_notun_binds: HashMap<(PortProtocol, u16), String> = HashMap::new();
        for s in &other_slots {
            let (info_mode, host_virtual_ip, virtual_ip) = {
                let info = s.info.read().await;
                (
                    info.mode,
                    info.host_virtual_ip.clone(),
                    info.virtual_ip.clone(),
                )
            };
            if info_mode == NetworkMode::Tun {
                used_dev_names.push(s.dev_name.clone());
                let (a, b, c) = parse_subnet_prefix(if !host_virtual_ip.is_empty() {
                    &host_virtual_ip
                } else {
                    &virtual_ip
                });
                other_tun_subnets.push((
                    Ipv4Network::from_prefix(Ipv4Addr::new(a, b, c, 1), 24),
                    s.label.clone(),
                ));
            } else if info_mode == NetworkMode::NoTun {
                let bound_ports = s.bound_notun_ports.read().await.clone();
                for (proto, port) in bound_ports {
                    other_notun_binds.insert((proto, port), s.label.clone());
                }
            }
        }

        let dev_name = if req.mode == NetworkMode::Tun {
            pick_free_dev_name(&used_dev_names)
        } else {
            "LanLink".to_string()
        };

        let (nickname, machine_salt, fallback_relays) = {
            let cfg = self.persisted.read().await;
            let nick = if req.nickname.trim().is_empty() {
                cfg.settings.nickname.clone()
            } else {
                req.nickname.trim().to_string()
            };
            let rels = match req.use_public_relays {
                Some(true) => collect_default_relay_uris(&cfg, true),
                Some(false) => Vec::new(),
                None => {
                    if req.peer_uris.is_empty() {
                        collect_default_relay_uris(&cfg, true)
                    } else {
                        Vec::new()
                    }
                }
            };
            (nick, cfg.machine_salt.clone(), rels)
        };

        let mut normalized_peers = Vec::new();
        for raw in &req.peer_uris {
            if !raw.trim().is_empty() {
                let norm = normalize_easytier_uri(raw).map_err(|e| e.to_string())?;
                if !normalized_peers.contains(&norm) {
                    normalized_peers.push(norm);
                }
            }
        }
        for u in fallback_relays {
            if !normalized_peers.contains(&u) {
                normalized_peers.push(u);
            }
        }

        // Collect TUN IPs of slots that are about to be torn down (either the explicitly replaced
        // slot OR all existing slots on a non-concurrent switch) so Host/Client subnet validation
        // never treats our own soon-to-be-stopped LanLink TUN adapter as a physical LAN conflict.
        let mut replaced_self_ips: Vec<Ipv4Addr> = Vec::new();
        if let Some(ref repl_id) = replace_slot_id {
            if let Some(old_slot) = self.find_slot(Some(repl_id.as_str())).await {
                let old_info = old_slot.info.read().await;
                if old_info.mode == NetworkMode::Tun {
                    if let Ok(ip) = old_info.virtual_ip.parse::<Ipv4Addr>() {
                        replaced_self_ips.push(ip);
                    }
                }
            }
        } else if !effective_concurrent {
            for old_slot in self.sessions.read().await.iter() {
                let old_info = old_slot.info.read().await;
                if old_info.mode == NetworkMode::Tun {
                    if let Ok(ip) = old_info.virtual_ip.parse::<Ipv4Addr>() {
                        if !replaced_self_ips.contains(&ip) {
                            replaced_self_ips.push(ip);
                        }
                    }
                }
            }
        }

        // Subnet allocation + strict multi-session TUN collision check
        let seed = format!(
            "{}:{}",
            self.store.data_dir().to_string_lossy(),
            machine_salt
        );
        let (host_virtual_ip, subnet_avoided_conflict) = if req.role == RoomRole::Host {
            let mut occupied = detect_occupied_ipv4_networks_excluding(&replaced_self_ips);
            for (net, _) in &other_tun_subnets {
                occupied.push(*net);
            }
            let (chosen_vip, avoided) = if req.host_virtual_ip_override.is_some() {
                pick_non_conflicting_host_vip_cidr(
                    req.host_virtual_ip_override.as_deref(),
                    &occupied,
                )
            } else if !other_tun_subnets.is_empty() {
                // Concurrent Host without explicit IP: deterministically assign a clean non-colliding /24
                let suggested = suggest_room_host_vip(&trimmed_room_name, &occupied);
                (suggested, true)
            } else {
                pick_non_conflicting_host_vip_cidr(None, &occupied)
            };
            // If every RFC1918 fallback subnet was exhausted and the returned IP still collides with
            // an occupied local/sibling network in TUN mode, refuse to start TUN instead of hijacking
            // the host network or opening a conflicting firewall rule.
            #[cfg(not(test))]
            if req.mode == NetworkMode::Tun {
                let (a, b, c) = parse_subnet_prefix(&chosen_vip);
                let cand_net = Ipv4Network::from_prefix(Ipv4Addr::new(a, b, c, 1), 24);
                if let Some(phys) = occupied.iter().find(|net| net.overlaps(&cand_net)) {
                    return Err(format!(
                        "无法为房间分配无冲突的虚拟网段（候选 {a}.{b}.{c}.0/24 与现有网段 {}/{} 冲突），已拒绝开启 TUN 以保护本机网络。请改用免权限模式，或先断开冲突网络",
                        phys.network_addr(),
                        phys.prefix_len()
                    ));
                }
            }
            (chosen_vip, avoided)
        } else {
            let h = req
                .host_virtual_ip_override
                .as_deref()
                .and_then(|s| s.trim().parse::<Ipv4Addr>().ok())
                .filter(|ip| {
                    ip.is_private()
                        && !ip.is_loopback()
                        && !ip.is_multicast()
                        && !ip.is_unspecified()
                        && !ip.is_broadcast()
                })
                .map(|ip| ip.to_string())
                .unwrap_or_else(|| HOST_DEFAULT_VIP.to_string());

            if req.mode == NetworkMode::Tun {
                let (a, b, c) = parse_subnet_prefix(&h);
                let cand_net = Ipv4Network::from_prefix(Ipv4Addr::new(a, b, c, 1), 24);
                if let Some((_, other_label)) =
                    other_tun_subnets.iter().find(|(net, _)| net.overlaps(&cand_net))
                {
                    return Err(format!(
                        "该房间虚拟网段 {a}.{b}.{c}.0/24 与已连接的房间「{other_label}」冲突，请先断开后者或切换为免权限模式连接"
                    ));
                }
                // Guard against colliding with a local physical LAN or third-party VPN subnet
                // (prevents routing hijack and overly broad Windows firewall localip/remoteip allow rules).
                // Only exclude active sibling LanLink TUN subnets (already checked above) and the
                // replaced session's own IPs — NEVER blindly exempt all 10.144.* physical LANs/VPNs!
                #[cfg(not(test))]
                {
                    let occupied = detect_occupied_ipv4_networks_excluding(&replaced_self_ips);
                    if let Some(phys) = occupied.iter().find(|net| {
                        let is_known_live_lanlink = other_tun_subnets
                            .iter()
                            .any(|(live_net, _)| live_net.network_addr() == net.network_addr() && net.prefix_len() == 24);
                        !is_known_live_lanlink && net.overlaps(&cand_net)
                    }) {
                        return Err(format!(
                            "该房间虚拟网段 {a}.{b}.{c}.0/24 与本机局域网网段 {}/{} 冲突，已拒绝开启 TUN 以保护本机网络。请改用免权限模式加入，或请房主更换房间虚拟网段",
                            phys.network_addr(),
                            phys.prefix_len()
                        ));
                    }
                }
            }
            (h, false)
        };

        let subnet_prefix = parse_subnet_prefix(&host_virtual_ip);
        // Strip any accept_route overlapping this session's own virtual `/24` so Android
        // VpnService and EasyTier TOML never receive conflicting self-overlapping routes.
        let virtual_net_addr = Ipv4Addr::new(subnet_prefix.0, subnet_prefix.1, subnet_prefix.2, 0);
        req.accept_routes.retain(|r| {
            crate::network::validate_private_cidr_or_host_ip(r, 12, 32)
                .is_ok_and(|(net, p, _)| !crate::network::cidrs_overlap(net, p, virtual_net_addr, 24))
        });
        // Only retain internal auto-avoided client IP when still Client on the same /24 subnet.
        if req.role != RoomRole::Client
            || req
                .auto_virtual_ip
                .as_deref()
                .is_some_and(|ip| parse_subnet_prefix(ip) != subnet_prefix)
        {
            req.auto_virtual_ip = None;
        }
        let effective_vip_override = req
            .auto_virtual_ip
            .as_deref()
            .or(req.virtual_ip_override.as_deref());
        let virtual_ip = assign_virtual_ip(
            req.role,
            &nickname,
            &seed,
            subnet_prefix,
            effective_vip_override,
        );

        // Only consume a global session generation AFTER all fallible pre-validation passes,
        // so a rejected/colliding start never leaves a permanent gap in session generations.
        let my_gen = Self::next_session_gen();
        self.session_gen.store(my_gen, Ordering::SeqCst);
        let session_id = preserve_session_id
            .unwrap_or_else(|| format!("sess-{}-{}", my_gen, &uuid::Uuid::new_v4().to_string()[..8]));
        let display_label = req
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| trimmed_room_name.clone());

        // Pre-validation passed! Now safely tear down the replaced slot (or all slots for single-session start).
        if let Some(ref repl_id) = replace_slot_id {
            self.stop_single_slot_locked(repl_id, false, false, true)
                .await;
        } else if !effective_concurrent {
            let had_any = !self.sessions.read().await.is_empty();
            if had_any {
                self.stop_all_sessions_locked(false).await;
            }
        }

        if subnet_avoided_conflict {
            self.append_log(
                "ok",
                "session",
                format!(
                    "房间「{display_label}」检测到网段冲突，已自动分配独立网段 {}.{}.{}.0/24（房主 IP: {}）",
                    subnet_prefix.0, subnet_prefix.1, subnet_prefix.2, host_virtual_ip
                ),
            )
            .await;
        }

        let civ6_enabled = was_civ6_enabled;
        let all_presets = self.all_game_presets();
        let ephemeral_rules: Vec<PortForwardRule> = if req.room_id.is_none() {
            was_ephemeral_port_forwards.unwrap_or_else(|| {
                let mut rules =
                    super::super::build_preset_port_forwards(&req.game_presets, &all_presets, None);
                for cf in &req.custom_port_forwards {
                    if cf.remote_port == 0
                        || crate::config::is_reserved_local_port(cf.local_port, self.listen_port)
                    {
                        continue;
                    }
                    let conflicts = rules.iter().any(|existing| {
                        existing.enabled
                            && existing.local_port == cf.local_port
                            && (existing.protocol == PortProtocol::Both
                                || cf.protocol == PortProtocol::Both
                                || existing.protocol == cf.protocol)
                    });
                    if !conflicts {
                        rules.push(PortForwardRule {
                            id: uuid::Uuid::new_v4().to_string(),
                            name: if cf.name.trim().is_empty() {
                                format!("Port {}", cf.remote_port)
                            } else {
                                cf.name.trim().to_string()
                            },
                            protocol: cf.protocol,
                            local_port: cf.local_port,
                            remote_port: cf.remote_port,
                            enabled: true,
                            preset_id: None,
                            room_id: None,
                            remote_ip: None,
                        });
                    }
                }
                rules
            })
        } else {
            Vec::new()
        };

        // Determine strictly per-room No-TUN port forwards & filter out runtime bind conflicts with other concurrent rooms.
        // In Simple Mode, classic Client-only forwards target `host_virtual_ip`;
        // in Pro Mode, No-TUN forwards work for any role and respect per-rule `remote_ip`.
        let enable_notun_forwards = req.mode == NetworkMode::NoTun
            && (req.role == RoomRole::Client || pro_mode);
        let (effective_port_forwards, mut bound_notun_pairs) = if enable_notun_forwards {
            let mut room_rules: Vec<PortForwardRule> = if let Some(ref rid) = req.room_id {
                let mut all_rules: Vec<PortForwardRule> = {
                    let cfg = self.persisted.read().await;
                    let identity_ok = cfg.rooms.iter().find(|r| &r.id == rid).is_some_and(|room| {
                        self.saved_room_matches_identity(
                            room,
                            &req.room_name,
                            &req.room_secret,
                            req.role,
                        )
                    });
                    if identity_ok {
                        cfg.port_forwards
                            .iter()
                            .filter(|r| r.room_id.as_deref() == Some(rid.as_str()))
                            .cloned()
                            .collect()
                    } else {
                        Vec::new()
                    }
                };
                // Ensure any presets requested on the room are materialized even if not yet stored.
                // Check against the FULL room rule set (including disabled rules) first so a
                // disabled preset rule is never silently resurrected as a duplicate enabled rule.
                for extra in super::super::build_preset_port_forwards(
                    &req.game_presets,
                    &all_presets,
                    Some(rid.clone()),
                ) {
                    let exists = all_rules.iter().any(|r| {
                        r.preset_id == extra.preset_id
                            && r.remote_port == extra.remote_port
                            && r.protocol == extra.protocol
                    });
                    if !exists {
                        all_rules.push(extra);
                    }
                }
                all_rules.into_iter().filter(|r| r.enabled).collect()
            } else {
                ephemeral_rules
                    .iter()
                    .filter(|r| r.enabled)
                    .cloned()
                    .collect()
            };
            if !pro_mode {
                for r in &mut room_rules {
                    r.remote_ip = None;
                }
            }
            let mut filtered: Vec<PortForwardRule> = Vec::new();
            let mut bound: Vec<(PortProtocol, u16)> = Vec::new();
            for rule in room_rules {
                let mut conflict_owner: Option<String> = None;
                for &p in expand_protocols(rule.protocol) {
                    if let Some(owner) = other_notun_binds.get(&(p, rule.local_port)) {
                        conflict_owner = Some(owner.clone());
                        break;
                    }
                }
                if let Some(owner) = conflict_owner {
                    self.append_log(
                        "warn",
                        "session",
                        format!(
                            "本地端口 {} 已被同时连接的房间「{}」占用，房间「{}」已自动跳过该转发以避免冲突",
                            rule.local_port, owner, display_label
                        ),
                    )
                    .await;
                    continue;
                }
                for &p in expand_protocols(rule.protocol) {
                    bound.push((p, rule.local_port));
                }
                // Pre-check whether another OS process already occupies `127.0.0.1:<local_port>`
                let occupied_proto: Option<&str> = expand_protocols(rule.protocol)
                    .iter()
                    .find_map(|&p| match p {
                        PortProtocol::Tcp => {
                            let res = std::net::TcpListener::bind(("127.0.0.1", rule.local_port));
                            matches!(res, Err(ref e) if e.kind() == std::io::ErrorKind::AddrInUse)
                                .then_some("TCP")
                        }
                        PortProtocol::Udp => {
                            let res = std::net::UdpSocket::bind(("127.0.0.1", rule.local_port));
                            matches!(res, Err(ref e) if e.kind() == std::io::ErrorKind::AddrInUse)
                                .then_some("UDP")
                        }
                        PortProtocol::Both => None,
                    });
                if let Some(proto_label) = occupied_proto {
                    self.append_log(
                        "warn",
                        "session",
                        format!(
                            "本地 {proto_label} 端口 {} 已被本机其他程序占用，端口转发「{}」可能无法生效",
                            rule.local_port, rule.name
                        ),
                    )
                    .await;
                }
                filtered.push(rule);
            }
            (filtered, bound)
        } else {
            (Vec::new(), Vec::new())
        };

        let civ6_tunnel_port =
            if req.mode == NetworkMode::NoTun && req.role == RoomRole::Client && civ6_enabled {
                let mut free_port = None;
                for _ in 0..8 {
                    match crate::easytier::try_pick_free_local_udp_port() {
                        Ok(port) if port > 0 => {
                            let collides = other_notun_binds
                                .contains_key(&(PortProtocol::Udp, port))
                                || bound_notun_pairs.contains(&(PortProtocol::Udp, port));
                            if !collides {
                                free_port = Some(port);
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            tracing::debug!("分配文明 6 免权限隧道本地 UDP 端口失败: {e}");
                        }
                    }
                }
                if let Some(port) = free_port {
                    bound_notun_pairs.push((PortProtocol::Udp, port));
                    Some(port)
                } else {
                    tracing::warn!(
                        "未能分配到可用的文明 6 免权限隧道本地 UDP 端口，已跳过隧道端口预留"
                    );
                    None
                }
            } else {
                None
            };

        let normalized_req = StartSessionRequest {
            nickname: nickname.clone(),
            room_name: trimmed_room_name.clone(),
            room_secret: trimmed_room_secret.clone(),
            peer_uris: normalized_peers.clone(),
            host_virtual_ip_override: Some(host_virtual_ip.clone()),
            ..req
        };

        let init_info = ActiveSessionInfo {
            session_id: session_id.clone(),
            room_id: normalized_req.room_id.clone(),
            label: display_label.clone(),
            dev_name: dev_name.clone(),
            broadcast_relay: false,
            civ6_addon: false,
            proxy_networks: normalized_req.proxy_networks.clone(),
            accept_routes: normalized_req.accept_routes.clone(),
            allow_wol_relay: normalized_req.allow_wol_relay
                && normalized_req.mode == NetworkMode::Tun,
            discovered_routes: Vec::new(),
            status: SessionStatus::Starting,
            role: normalized_req.role,
            mode: normalized_req.mode,
            nickname: nickname.clone(),
            room_name: trimmed_room_name.clone(),
            virtual_ip: virtual_ip.clone(),
            host_virtual_ip: host_virtual_ip.clone(),
            peer_uris: normalized_peers,
            enable_kcp: normalized_req.enable_kcp,
            started_at: Some(Utc::now()),
            error_message: None,
            connected_relay_name: None,
            connected_relay_rtt_ms: None,
            total_rx_bytes: 0,
            total_tx_bytes: 0,
            subnet_avoided_conflict,
            config_dirty_reason: None,
            ip_conflict_warning: None,
            force_relay: normalized_req.force_relay,
            force_relay_reason: normalized_req
                .force_relay
                .then(|| "已切换稳定中继（防 UDP 直连丢包）".to_string()),
            engine_generation: my_gen,
            effective_mtu: normalized_req.mtu,
        };

        let civ6_applied_target = if civ6_tunnel_port.is_some() {
            Some(
                normalized_req
                    .civ6_host_ip_override
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&host_virtual_ip)
                    .to_string(),
            )
        } else {
            None
        };

        let slot = Arc::new(SessionSlot {
            session_id: session_id.clone(),
            room_id: normalized_req.room_id.clone(),
            label: display_label.clone(),
            dev_name: dev_name.clone(),
            gen: my_gen,
            is_ephemeral,
            seen_expected_host: AtomicBool::new(false),
            udp_p2p_loss_streak: AtomicU8::new(0),
            auto_relay_fallback_triggered: AtomicBool::new(
                normalized_req.force_relay || normalized_req.disable_auto_relay_fallback,
            ),
            fw_subnet_cidr: RwLock::new(None),
            traffic_tracker: RwLock::new(SessionTrafficTracker::default()),
            info: RwLock::new(init_info),
            room_secret: RwLock::new(Some(normalized_req.room_secret.clone())),
            last_req: RwLock::new(normalized_req.clone()),
            peers: RwLock::new(Vec::new()),
            peer_vips_shared: Arc::new(RwLock::new(Vec::new())),
            runner: Mutex::new(None),
            poller_task: Mutex::new(None),
            poke_listener: Mutex::new(None),
            wol_listener: Mutex::new(None),
            civ6_notun_tunnel_port: RwLock::new(civ6_tunnel_port),
            civ6_notun_applied_target: RwLock::new(civ6_applied_target),
            bound_notun_ports: RwLock::new(bound_notun_pairs),
            ephemeral_port_forwards: RwLock::new(ephemeral_rules),
        });

        *self.last_error_session.write().await = None;
        {
            let mut slots = self.sessions.write().await;
            slots.push(Arc::clone(&slot));
            let mut fid = self.focused_session_id.write().await;
            let keep_other_focus = replace_slot_id.is_some()
                && fid.as_deref().is_some_and(|cur| {
                    cur != session_id.as_str()
                        && slots.iter().any(|s| s.session_id.as_str() == cur)
                });
            if !keep_other_focus {
                *fid = Some(session_id.clone());
            }
        }

        let nick_save = nickname.clone();
        let mode_save = normalized_req.mode;
        let kcp_save = normalized_req.enable_kcp;
        if let Err(e) = self
            .mutate_persisted_opt(|cfg| {
                let update_kcp = !is_rollback
                    && !per_req_quic_override
                    && !kcp_suppressed_by_quic
                    && !normalized_req.enable_quic_proxy
                    && cfg.settings.enable_kcp != kcp_save;
                let changed = cfg.settings.nickname != nick_save
                    || cfg.settings.preferred_mode != mode_save
                    || update_kcp;
                if changed {
                    cfg.settings.nickname = nick_save;
                    cfg.settings.preferred_mode = mode_save;
                    if update_kcp {
                        cfg.settings.enable_kcp = kcp_save;
                    }
                }
                Ok(((), changed))
            })
            .await
        {
            tracing::warn!("failed to save settings on start_session: {e}");
        }

        self.broadcast_snapshot().await;

        let bins = discover_easytier_binaries(self.easytier_dir.as_deref());

        // Pre-resolve relay domains to real IPv4 when local proxy TUN or upstream router Fake-IP
        // (`198.18.0.0/15`) hijacks domain lookups, keeping original domains in saved room/invite config.
        let (effective_runtime_peers, rewritten_fake_ip_peers) =
            crate::network::pre_resolve_fake_ip_peer_uris(&normalized_req.peer_uris).await;
        if !rewritten_fake_ip_peers.is_empty() {
            let summary = rewritten_fake_ip_peers
                .iter()
                .map(|(orig, dst)| format!("{orig} -> {dst}"))
                .collect::<Vec<_>>()
                .join(", ");
            self.append_log(
                "info",
                "session",
                format!(
                    "检测到代理/路由器 Fake-IP，已通过 DoH/直连 DNS 预解析 {} 个中继节点绕过劫持 ({summary})",
                    rewritten_fake_ip_peers.len()
                ),
            )
            .await;
        }
        let mut runtime_req = normalized_req.clone();
        runtime_req.peer_uris = effective_runtime_peers;

        // Spawn EasyTier with 1 automatic retry if an immediate (<1s) startup exit occurs
        // on desktop (guards against transient RPC port TOCTOU collisions).
        let mut runner_opt: Option<EasyTierRunner> = None;
        let mut initial_peers: Option<Vec<PeerInfo>> = None;
        let mut rpc_ever_ready = false;
        let mut rpc_ready_elapsed_ms: Option<u128> = None;
        let mut rpc_wait_elapsed_ms: u128 = 0;

        const INITIAL_RPC_WAIT: Duration = Duration::from_millis(3500);
        const EXTENDED_RPC_WAIT: Duration = Duration::from_secs(10);
        const MAX_INITIAL_PEER_QUERIES: u8 = 2;

        for spawn_attempt in 0..2u8 {
            rpc_ever_ready = false;
            rpc_ready_elapsed_ms = None;
            let (log_tx, mut log_rx) = mpsc::unbounded_channel::<(String, String)>();
            let state_for_logs = Arc::clone(self);
            tokio::spawn(async move {
                while let Some((level, line)) = log_rx.recv().await {
                    state_for_logs.append_log(&level, "easytier", line).await;
                }
            });

            let spawn_started_at = std::time::Instant::now();
            let mut candidate = match EasyTierRunner::spawn(
                &bins,
                self.store.data_dir(),
                &runtime_req,
                virtual_ip.clone(),
                &host_virtual_ip,
                &effective_port_forwards,
                civ6_tunnel_port,
                &dev_name,
                log_tx,
            )
            .await
            {
                Ok(r) => r,
                Err(err) => {
                    self.fail_and_remove_starting_slot(&slot, err.clone()).await;
                    return Err(err);
                }
            };

            // Startup verification: poll up to 3.5s normally, and if easytier-core is still alive
            // (e.g. slow CPU / software-rendered VM / heavy load), grant a bounded extended wait
            // up to 10s total before declaring RPC startup timeout.
            let mut exited_early: Option<(Duration, String)> = None;
            let mut logged_extended_wait = false;
            let mut peer_query_attempts = 0u8;
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let elapsed = spawn_started_at.elapsed();
                rpc_wait_elapsed_ms = elapsed.as_millis();
                if self.is_shutting_down() {
                    candidate.stop().await;
                    self.remove_slot_from_list(&slot.session_id).await;
                    self.broadcast_snapshot().await;
                    return Err("核心引擎正在退出，已中止启动".to_string());
                }
                if let Some(exit_err) = candidate.try_check_exited() {
                    exited_early = Some((elapsed, exit_err));
                    break;
                }
                if !rpc_ever_ready {
                    let rpc_ready = candidate.probe_ready().await;
                    if !rpc_ready {
                        let post_probe_elapsed = spawn_started_at.elapsed();
                        rpc_wait_elapsed_ms = post_probe_elapsed.as_millis();
                        if post_probe_elapsed >= EXTENDED_RPC_WAIT {
                            break;
                        }
                        if post_probe_elapsed >= INITIAL_RPC_WAIT && !logged_extended_wait {
                            logged_extended_wait = true;
                            self.append_log(
                                "info",
                                "session",
                                format!(
                                    "EasyTier 引擎进程仍在运行，本地 RPC (127.0.0.1:{}) 已等待 {}ms 尚未就绪，继续等待至多 {} 秒...",
                                    candidate.rpc_port,
                                    post_probe_elapsed.as_millis(),
                                    EXTENDED_RPC_WAIT.as_secs()
                                ),
                            )
                            .await;
                        }
                        continue;
                    }
                    rpc_ever_ready = true;
                    rpc_ready_elapsed_ms = Some(spawn_started_at.elapsed().as_millis());
                }
                if let Some(p) = candidate.query_peers_json().await {
                    initial_peers = Some(p);
                    break;
                }
                peer_query_attempts += 1;
                if peer_query_attempts >= MAX_INITIAL_PEER_QUERIES
                    || spawn_started_at.elapsed() >= EXTENDED_RPC_WAIT
                {
                    break;
                }
            }

            if let Some((exit_elapsed, exit_err)) = exited_early {
                candidate.stop().await;
                let has_tun_priv = is_elevated_admin()
                    || bins
                        .core_path
                        .as_deref()
                        .is_some_and(has_linux_tun_capability)
                    || self.diagnostics.read().await.is_elevated_admin;
                let can_retry_rpc_race = spawn_attempt == 0
                    && !cfg!(target_os = "android")
                    && exit_elapsed < Duration::from_secs(1)
                    && !exit_err.contains("0xc0000135")
                    && (normalized_req.mode != NetworkMode::Tun || has_tun_priv);
                if can_retry_rpc_race {
                    self.append_log(
                        "warn",
                        "session",
                        format!("引擎首次启动异常（{exit_err}），正在切换本地 RPC 端口自动重试..."),
                    )
                    .await;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
                let friendly = if normalized_req.mode == NetworkMode::Tun
                    && !has_tun_priv
                    && !exit_err.contains("0xc0000135")
                {
                    "TUN 模式需要授权：请在联机页打开 TUN 开关完成授权，或改用免权限模式。".to_string()
                } else {
                    exit_err
                };
                self.fail_and_remove_starting_slot(&slot, friendly.clone())
                    .await;
                return Err(friendly);
            }

            runner_opt = Some(candidate);
            break;
        }

        let mut runner = match runner_opt {
            Some(r) => r,
            None => {
                let err_msg = "EasyTier 引擎启动失败，请重试。".to_string();
                self.fail_and_remove_starting_slot(&slot, err_msg.clone())
                    .await;
                return Err(err_msg);
            }
        };

        if !rpc_ever_ready {
            let rpc_port = runner.rpc_port;
            let waited_secs = (rpc_wait_elapsed_ms as f64) / 1000.0;
            runner.stop().await;
            let err_msg = if cfg!(target_os = "android") {
                format!("EasyTier 引擎在 {waited_secs:.1} 秒内未就绪，请检查网络或重试。")
            } else {
                self.append_log(
                    "error",
                    "session",
                    format!(
                        "EasyTier 子进程仍在运行，但本地 RPC 127.0.0.1:{rpc_port} 在 {waited_secs:.1} 秒内未就绪"
                    ),
                )
                .await;
                format!("引擎启动超时（{waited_secs:.1} 秒未就绪），请重试或查看日志。")
            };
            self.fail_and_remove_starting_slot(&slot, err_msg.clone())
                .await;
            return Err(err_msg);
        }

        let rpc_port = runner.rpc_port;
        *slot.runner.lock().await = Some(runner);
        slot.seen_expected_host.store(false, Ordering::SeqCst);

        {
            let mut s = slot.info.write().await;
            s.status = SessionStatus::Connected;
        }
        if let Some(peers) = initial_peers {
            self.apply_peers_update_for(&slot, peers, false).await;
        }
        let startup_ms = rpc_ready_elapsed_ms.unwrap_or(rpc_wait_elapsed_ms);
        self.append_log(
            "ok",
            "session",
            format!(
                "房间「{}」({}) 已就绪（虚拟 IP: {}，网卡: {}，模式: {:?}，节点数: {}，RPC: 127.0.0.1:{}，启动耗时: {}ms）",
                display_label,
                normalized_req.room_name,
                virtual_ip,
                dev_name,
                normalized_req.mode,
                normalized_req.peer_uris.len(),
                rpc_port,
                startup_ms
            ),
        )
        .await;

        if civ6_enabled {
            let prev_civ6_owner = self.civ6_owner_session_id.read().await.clone();
            let prev_owner_restore = if let Some(ref prev_oid) = prev_civ6_owner {
                if prev_oid != &slot.session_id {
                    let prev_enabled = self.civ6.lock().await.is_enabled();
                    if prev_enabled {
                        if let Some(ps) = self.find_slot(Some(prev_oid)).await {
                            // Never nest `info` and `last_req` locks across `.await`!
                            let (prev_mode, prev_role, prev_local, prev_default_host) = {
                                let info = ps.info.read().await;
                                (
                                    info.mode,
                                    info.role,
                                    info.virtual_ip.clone(),
                                    info.host_virtual_ip.clone(),
                                )
                            };
                            let prev_override = ps.last_req.read().await.civ6_host_ip_override.clone();
                            let port = *ps.civ6_notun_tunnel_port.read().await;
                            let prev_target = prev_override
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or(prev_default_host);
                            Some((
                                prev_oid.clone(),
                                ps.gen,
                                prev_mode,
                                prev_role,
                                prev_local,
                                prev_target,
                                port,
                                ps.peer_vips_shared.clone(),
                            ))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let civ6_target_host = normalized_req
                .civ6_host_ip_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&host_virtual_ip);
            let enable_res = {
                let mut civ6 = self.civ6.lock().await;
                civ6.enable(
                    Some(slot.session_id.clone()),
                    Some(slot.gen),
                    normalized_req.mode,
                    normalized_req.role,
                    &virtual_ip,
                    civ6_target_host,
                    civ6_tunnel_port,
                    Some(slot.peer_vips_shared.clone()),
                )
                .await
            };
            match enable_res {
                Ok(()) => {
                    if let Some(prev_owner) = prev_civ6_owner {
                        if prev_owner != slot.session_id {
                            if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                                {
                                    let mut info = prev_slot.info.write().await;
                                    info.civ6_addon = false;
                                }
                                {
                                    let mut lr = prev_slot.last_req.write().await;
                                    lr.civ6_addon = false;
                                }
                            }
                        }
                    }
                    *self.civ6_owner_session_id.write().await = Some(slot.session_id.clone());
                    slot.info.write().await.civ6_addon = true;
                    self.reconcile_broadcast_relay_for_civ6().await;
                }
                Err(e) => {
                    self.append_log("warn", "civ6", format!("文明6插件自动启动失败: {e}"))
                        .await;
                    // Clean up the unused No-TUN Civ6 tunnel port reservation on failure.
                    if let Some(port) = slot.civ6_notun_tunnel_port.write().await.take() {
                        *slot.civ6_notun_applied_target.write().await = None;
                        slot.bound_notun_ports
                            .write()
                            .await
                            .retain(|&(proto, p)| !(proto == PortProtocol::Udp && p == port));
                    }
                    // Restore previous owner's Civ6 bridge if auto-enable tore it down before failing
                    let restored_prev = if let Some((
                        ref prev_oid,
                        prev_gen,
                        prev_mode,
                        prev_role,
                        ref prev_local,
                        ref prev_host,
                        prev_port,
                        prev_peers,
                    )) = prev_owner_restore
                    {
                        let mut civ6 = self.civ6.lock().await;
                        civ6.set_target_host_ip(prev_host.clone());
                        match civ6
                            .enable(
                                Some(prev_oid.clone()),
                                Some(prev_gen),
                                prev_mode,
                                prev_role,
                                prev_local,
                                prev_host,
                                prev_port,
                                Some(prev_peers),
                            )
                            .await
                        {
                            Ok(()) => Some(prev_oid.clone()),
                            Err(_) => {
                                civ6.disable_async().await;
                                None
                            }
                        }
                    } else {
                        None
                    };
                    if let Some(prev_oid) = restored_prev {
                        *self.civ6_owner_session_id.write().await = Some(prev_oid.clone());
                        if let Some(prev_slot) = self.find_slot(Some(&prev_oid)).await {
                            prev_slot.info.write().await.civ6_addon = true;
                        }
                    } else if let Some(prev_oid) = prev_civ6_owner.as_deref() {
                        *self.civ6_owner_session_id.write().await = None;
                        if let Some(prev_slot) = self.find_slot(Some(prev_oid)).await {
                            {
                                let mut info = prev_slot.info.write().await;
                                info.civ6_addon = false;
                            }
                            {
                                let mut lr = prev_slot.last_req.write().await;
                                lr.civ6_addon = false;
                            }
                        }
                    }
                }
            }
        }

        // Per-room virtual-LAN UDP poke listener (strictly bound to this session's virtual IPv4).
        if normalized_req.mode == NetworkMode::Tun {
            if let Ok(local_v4) = virtual_ip.parse::<Ipv4Addr>() {
                let listener = PokeListener::spawn(
                    slot.session_id.clone(),
                    display_label.clone(),
                    normalized_req.room_name.clone(),
                    normalized_req.room_secret.clone(),
                    local_v4,
                    slot.peer_vips_shared.clone(),
                    self.ws_tx.clone(),
                );
                if let Some(old) = slot.poke_listener.lock().await.replace(listener) {
                    old.stop();
                }

                // Opt-in per-room authenticated WoL relay listener (strictly bound to virtual IP).
                // Re-read the latest persisted WoL authorization for saved rooms so any revocation
                // saved while the slot was `Starting` takes effect immediately.
                let (effective_wol_relay, effective_wol_macs) = if let Some(ref rid) = slot.room_id {
                    let cfg = self.persisted.read().await;
                    if !cfg.settings.pro_mode {
                        (false, None)
                    } else if let Some(room) = cfg.rooms.iter().find(|r| &r.id == rid) {
                        if self.saved_room_matches_identity(
                            room,
                            &normalized_req.room_name,
                            &normalized_req.room_secret,
                            normalized_req.role,
                        ) {
                            let macs = if room.allow_wol_relay && room.wol_whitelist_only {
                                Some(room.wol_devices.iter().map(|d| d.mac.clone()).collect())
                            } else {
                                None
                            };
                            (room.allow_wol_relay, macs)
                        } else {
                            (false, None)
                        }
                    } else {
                        (false, None)
                    }
                } else {
                    (
                        normalized_req.allow_wol_relay,
                        normalized_req.wol_allowed_macs.clone(),
                    )
                };
                {
                    let mut lr = slot.last_req.write().await;
                    lr.allow_wol_relay = effective_wol_relay;
                    lr.wol_allowed_macs = effective_wol_macs.clone();
                }
                slot.info.write().await.allow_wol_relay = effective_wol_relay;
                if effective_wol_relay {
                    let (wol_log_tx, mut wol_log_rx) = mpsc::unbounded_channel::<(String, String)>();
                    let state_wol = Arc::clone(self);
                    tokio::spawn(async move {
                        while let Some((lvl, msg)) = wol_log_rx.recv().await {
                            state_wol.append_log(&lvl, "wol", msg).await;
                        }
                    });
                    let allowed_set = effective_wol_macs.as_ref().map(|list| {
                        list.iter()
                            .filter_map(|m| parse_and_normalize_mac(m).ok().map(|(_, n)| n))
                            .collect::<std::collections::HashSet<String>>()
                    });
                    let wol_listener = WolRelayListener::start(
                        local_v4,
                        normalized_req.room_name.clone(),
                        normalized_req.room_secret.clone(),
                        allowed_set,
                        wol_log_tx,
                    );
                    if let Some(old) = slot.wol_listener.lock().await.replace(wol_listener) {
                        old.stop();
                    }
                }
            }
        }

        // Per-room LAN Broadcast Relay (OFF by default; only starts if THIS room opted in or bound a broadcast preset)
        if normalized_req.mode == NetworkMode::Tun {
            // Strictly per-room opt-in: ONLY enable broadcast relay when THIS room enabled it,
            // and use THIS room's explicitly configured ports (falling back to 4445 when empty).
            let slot_civ6_addon = {
                let s = slot.info.read().await;
                s.civ6_addon
            };
            let civ6_running_on_host = if slot_civ6_addon {
                true
            } else {
                self.civ6.lock().await.is_enabled()
            };
            let desired_ports = if normalized_req.broadcast_relay {
                let custom = super::super::effective_broadcast_ports_for_room(
                    &normalized_req.broadcast_ports,
                    self.listen_port,
                    civ6_running_on_host,
                );
                if !custom.is_empty() {
                    Some(custom)
                } else if normalized_req.broadcast_ports.is_empty() || !civ6_running_on_host {
                    Some(crate::lan_broadcast::DEFAULT_BROADCAST_PORTS.to_vec())
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(ports) = desired_ports {
                let local_v4 = virtual_ip
                    .parse::<Ipv4Addr>()
                    .unwrap_or(Ipv4Addr::new(subnet_prefix.0, subnet_prefix.1, subnet_prefix.2, 1));
                let prev_owner_id = self.broadcast_owner_session_id.read().await.clone();
                let prev_owner_restore = if let Some(ref oid) = prev_owner_id {
                    if let Some(prev_slot) = self.find_slot(Some(oid)).await {
                        let s = prev_slot.info.read().await;
                        let pfx = parse_subnet_prefix(if s.host_virtual_ip.is_empty() {
                            HOST_DEFAULT_VIP
                        } else {
                            &s.host_virtual_ip
                        });
                        let vip = s
                            .virtual_ip
                            .parse::<Ipv4Addr>()
                            .unwrap_or(Ipv4Addr::new(pfx.0, pfx.1, pfx.2, 1));
                        Some((prev_slot.peer_vips_shared.clone(), vip, pfx))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let mut guard = self.broadcast_relay.lock().await;
                let prev_ports = guard.as_ref().map(|r| r.bound_ports.clone());
                if let Some(mut prev_relay) = guard.take() {
                    prev_relay.stop();
                }
                match LanBroadcastRelay::start(
                    ports,
                    slot.peer_vips_shared.clone(),
                    local_v4,
                    subnet_prefix,
                    self.listen_port,
                ) {
                    Ok(relay) => {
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
                    }
                    Err(e) => {
                        // Restore previous owner's relay if starting for the new room failed!
                        if let (Some(old_ports), Some((old_peers, old_vip, old_pfx))) = (
                            prev_ports.filter(|p| !p.is_empty()),
                            prev_owner_restore,
                        ) {
                            if let Ok(restored) = LanBroadcastRelay::start(
                                old_ports,
                                old_peers,
                                old_vip,
                                old_pfx,
                                self.listen_port,
                            ) {
                                *guard = Some(restored);
                            } else {
                                drop(guard);
                                *self.broadcast_owner_session_id.write().await = None;
                                if let Some(prev_owner) = prev_owner_id {
                                    if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                                        prev_slot.info.write().await.broadcast_relay = false;
                                    }
                                }
                            }
                        } else {
                            drop(guard);
                            *self.broadcast_owner_session_id.write().await = None;
                            if let Some(prev_owner) = prev_owner_id {
                                if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                                    prev_slot.info.write().await.broadcast_relay = false;
                                }
                            }
                        }
                        self.append_log("warn", "broadcast", format!("广播转发自动启动跳过: {e}"))
                            .await;
                    }
                }
            }
        }

        // Best-effort automatic Windows Firewall private-profile + scoped virtual subnet setup for TUN mode
        #[cfg(windows)]
        if normalized_req.mode == NetworkMode::Tun && is_elevated_admin() {
            let state_metric = Arc::clone(self);
            let slot_metric = Arc::clone(&slot);
            let dev_metric = dev_name.clone();
            tokio::spawn(async move {
                for delay_ms in [0u64, 150, 250, 400, 600, 800, 1000] {
                    if delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                    let still_live = state_metric
                        .sessions
                        .read()
                        .await
                        .iter()
                        .any(|s| s.session_id == slot_metric.session_id && s.gen == my_gen);
                    if !still_live {
                        break;
                    }
                    if set_lanlink_adapter_metric_win32_for(&dev_metric, 200) {
                        break;
                    }
                }
            });
            let core_bin = bins.core_path.clone();
            let state_fw = Arc::clone(self);
            let slot_fw = Arc::clone(&slot);
            let dev_fw = dev_name.clone();
            let subnet_cidr = format!(
                "{}.{}.{}.0/24",
                subnet_prefix.0, subnet_prefix.1, subnet_prefix.2
            );
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                let still_live = state_fw
                    .sessions
                    .read()
                    .await
                    .iter()
                    .any(|s| s.session_id == slot_fw.session_id && s.gen == my_gen);
                if !still_live {
                    return;
                }
                let _fw_guard = state_fw.firewall_op_lock.lock().await;
                let still_live = state_fw
                    .sessions
                    .read()
                    .await
                    .iter()
                    .any(|s| s.session_id == slot_fw.session_id && s.gen == my_gen);
                if !still_live {
                    return;
                }
                match fix_windows_firewall_for_lanlink_adapter(
                    core_bin.as_deref(),
                    Some(&subnet_cidr),
                    &dev_fw,
                )
                .await
                {
                    Ok(msg) => {
                        let still_live = state_fw
                            .sessions
                            .read()
                            .await
                            .iter()
                            .any(|s| s.session_id == slot_fw.session_id && s.gen == my_gen);
                        if !still_live {
                            let used_elsewhere = state_fw
                                .any_active_tun_uses_subnet(&subnet_cidr, Some(&slot_fw.session_id))
                                .await;
                            if !used_elsewhere {
                                cleanup_windows_virtual_lan_firewall_rule_for(Some(&subnet_cidr))
                                    .await;
                            }
                            return;
                        }
                        *slot_fw.fw_subnet_cidr.write().await = Some(subnet_cidr.clone());
                        let still_live_after = state_fw
                            .sessions
                            .read()
                            .await
                            .iter()
                            .any(|s| s.session_id == slot_fw.session_id && s.gen == my_gen);
                        if !still_live_after {
                            *slot_fw.fw_subnet_cidr.write().await = None;
                            let used_elsewhere = state_fw
                                .any_active_tun_uses_subnet(&subnet_cidr, Some(&slot_fw.session_id))
                                .await;
                            if !used_elsewhere {
                                cleanup_windows_virtual_lan_firewall_rule_for(Some(&subnet_cidr))
                                    .await;
                            }
                            return;
                        }
                        state_fw.append_log("info", "firewall", msg).await;
                    }
                    Err(e) => {
                        state_fw
                            .append_log("warn", "firewall", format!("自动配置防火墙跳过: {e}"))
                            .await;
                    }
                }
            });
        }

        // Spawn background peer/health poller for THIS slot
        self.spawn_session_poller(Arc::clone(&slot), my_gen).await;

        self.broadcast_snapshot().await;
        Ok(())
    }

    async fn fail_and_remove_starting_slot(&self, slot: &Arc<SessionSlot>, err_msg: String) {
        let mut err_info = slot.info.read().await.clone();
        err_info.status = SessionStatus::Error;
        err_info.error_message = Some(err_msg.clone());
        self.remove_slot_from_list(&slot.session_id).await;
        if self.sessions.read().await.is_empty() {
            *self.last_error_session.write().await = Some(err_info);
        }
        self.append_log("error", "session", &err_msg).await;
        self.broadcast_snapshot().await;
    }

    async fn remove_slot_from_list(&self, session_id: &str) -> Option<Arc<SessionSlot>> {
        // Always lock `sessions` BEFORE `focused_session_id` (consistent with `focused_slot()`
        // and `find_slot()`) to eliminate any possibility of lock-order inversion deadlock.
        let (removed, fallback_fid) = {
            let mut slots = self.sessions.write().await;
            let rem = slots
                .iter()
                .position(|s| s.session_id == session_id)
                .map(|pos| slots.remove(pos));
            let next = slots.first().map(|s| s.session_id.clone());
            (rem, next)
        };
        let mut fid = self.focused_session_id.write().await;
        if fid.as_deref() == Some(session_id) {
            *fid = fallback_fid;
        }
        removed
    }

    pub(crate) async fn any_active_tun_uses_subnet(
        &self,
        subnet_cidr: &str,
        exclude_session_id: Option<&str>,
    ) -> bool {
        let slots = self.sessions.read().await.clone();
        for s in slots {
            if exclude_session_id == Some(s.session_id.as_str()) {
                continue;
            }
            if s.fw_subnet_cidr.read().await.as_deref() == Some(subnet_cidr) {
                return true;
            }
        }
        false
    }

    /// Stop the focused session (single-session backwards-compatible entry point).
    pub async fn stop_session(&self) {
        self.stop_session_by_id(None, false).await;
    }

    /// Stop all active sessions cleanly (used on daemon shutdown, tray disconnect-all, Android stop).
    pub async fn stop_all_sessions(&self) {
        self.stop_session_by_id(None, true).await;
    }

    /// Stop only sessions whose monotonic `gen <= max_gen` (used by Android generational JNI teardown
    /// so an older destroyed `VpnService` instance can never kill a newly started session).
    pub async fn stop_sessions_up_to_generation(&self, max_gen: u64) {
        let _op_guard = self.session_op_lock.lock().await;
        let target_ids: Vec<String> = self
            .sessions
            .read()
            .await
            .iter()
            .filter(|s| s.gen <= max_gen)
            .map(|s| s.session_id.clone())
            .collect();
        if target_ids.is_empty() {
            return;
        }
        for id in target_ids {
            self.stop_single_slot_locked(&id, false, true, true).await;
        }
        if self.sessions.read().await.is_empty() {
            *self.last_error_session.write().await = None;
        }
        self.broadcast_snapshot().await;
    }

    /// Hot-reload one specific live session (re-hydrating latest saved room & global settings)
    /// without disturbing any other concurrent room.
    pub async fn restart_session(
        self: &Arc<Self>,
        session_id: &str,
        expected_generation: Option<u64>,
    ) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        let trimmed_sid = session_id.trim();
        let slot = if trimmed_sid.is_empty() {
            self.focused_slot().await
        } else {
            self.sessions
                .read()
                .await
                .iter()
                .find(|s| s.session_id == trimmed_sid)
                .cloned()
        }
        .ok_or_else(|| "指定的联机会话不存在或已断开".to_string())?;

        if let Some(exp) = expected_generation {
            if slot.gen != exp {
                return Ok(());
            }
        }

        let mut req = slot.last_req.read().await.clone();
        req.auto_virtual_ip = None;
        let mut force_civ6 = false;
        {
            let cfg = self.persisted.read().await;
            let pro_mode = cfg.settings.pro_mode;
            if !cfg.settings.nickname.trim().is_empty() {
                req.nickname = cfg.settings.nickname.clone();
            }
            req.enable_kcp = cfg.settings.enable_kcp;

            if let Some(ref rid) = slot.room_id {
                if let Some(stored) = cfg.rooms.iter().find(|r| &r.id == rid) {
                    let secret = self
                        .store
                        .decrypt_secret(&stored.encrypted_secret)
                        .map_err(|_| {
                            format!(
                                "解密房间「{}」口令失败，请重新编辑保存房间后再重试",
                                stored.label
                            )
                        })?;
                    if secret.trim().is_empty() {
                        return Err(format!(
                            "房间「{}」口令为空，请重新编辑保存房间后再重试",
                            stored.label
                        ));
                    }
                    req.room_secret = secret;
                    req.label = Some(stored.label.clone());
                    req.role = stored.role;
                    req.mode = stored.mode;
                    req.room_name = stored.room_name.clone();
                    let mut peer_uris = stored.peer_uris.clone();
                    for u in collect_default_relay_uris(&cfg, stored.use_public_relays) {
                        if !peer_uris.contains(&u) {
                            peer_uris.push(u);
                        }
                    }
                    req.peer_uris = peer_uris;
                    req.use_public_relays = Some(stored.use_public_relays);
                    req.civ6_addon = stored.civ6_addon;
                    force_civ6 = stored.civ6_addon;
                    req.broadcast_relay = stored.broadcast_relay;
                    req.broadcast_ports = stored.broadcast_ports.clone();
                    req.game_presets = stored.game_presets.clone();
                    // Rehydrate saved-room overrides on explicit reconnect once `stored` exists and
                    // its secret decrypted above. In Simple mode `start_session_locked_inner` strips
                    // Pro-only fields; rollback (`is_rollback == true`) keeps the pre-reload snapshot.
                    req.host_virtual_ip_override = stored.host_virtual_ip.clone();
                    if pro_mode {
                        req.virtual_ip_override = stored.local_virtual_ip.clone();
                        req.proxy_networks = stored.proxy_networks.clone();
                        req.accept_routes = stored.accept_routes.clone();
                        req.allow_wol_relay = stored.allow_wol_relay;
                        req.wol_allowed_macs = if stored.allow_wol_relay && stored.wol_whitelist_only
                        {
                            Some(stored.wol_devices.iter().map(|d| d.mac.clone()).collect())
                        } else {
                            None
                        };
                    }
                }
            }
        }

        self.append_log(
            "info",
            "session",
            format!("正在平滑重连房间「{}」以应用最新配置...", slot.label),
        )
        .await;
        self.start_session_locked(
            req,
            slot.is_ephemeral,
            force_civ6,
            Some(slot.session_id.clone()),
        )
        .await
    }

    /// Stop either a specific session (`session_id`), the focused session (`None, false`), or all sessions (`stop_all = true`).
    pub async fn stop_session_by_id(&self, session_id: Option<&str>, stop_all: bool) {
        self.stop_session_by_id_if_gen(session_id, stop_all, None)
            .await;
    }

    /// Like `stop_session_by_id`, with optional atomic `expected_generation` guard so a stale
    /// Android VPN teardown event can never stop a newer session generation under the same ID.
    pub async fn stop_session_by_id_if_gen(
        &self,
        session_id: Option<&str>,
        stop_all: bool,
        expected_generation: Option<u64>,
    ) {
        let _op_guard = self.session_op_lock.lock().await;
        if stop_all {
            if let Some(exp_gen) = expected_generation.filter(|&g| g > 0) {
                let matching_ids: Vec<String> = self
                    .sessions
                    .read()
                    .await
                    .iter()
                    .filter(|s| s.gen <= exp_gen)
                    .map(|s| s.session_id.clone())
                    .collect();
                if matching_ids.is_empty() {
                    return;
                }
                *self.last_error_session.write().await = None;
                for id in matching_ids {
                    self.stop_single_slot_locked(&id, false, false, true).await;
                }
                if self.sessions.read().await.is_empty() {
                    self.failover_cooldowns.lock().await.clear();
                    if let Ok(_fw_guard) =
                        tokio::time::timeout(Duration::from_secs(2), self.firewall_op_lock.lock())
                            .await
                    {
                        cleanup_windows_virtual_lan_firewall_rule_for(None).await;
                    } else {
                        self.append_log(
                            "warn",
                            "firewall",
                            "等待防火墙操作锁超时，已跳过清理全局防火墙规则",
                        )
                        .await;
                    }
                }
                self.append_log("info", "session", "已断开匹配代次的联机并清理后台进程")
                    .await;
                self.broadcast_snapshot().await;
            } else {
                *self.last_error_session.write().await = None;
                self.stop_all_sessions_locked(true).await;
            }
        } else if let Some(slot) = self.find_slot(session_id).await {
            if let Some(exp_gen) = expected_generation {
                if exp_gen > 0 && slot.gen != exp_gen {
                    tracing::debug!(
                        "Skip stale stop_session_by_id_if_gen (session={}, expected_gen={}, actual_gen={})",
                        slot.session_id,
                        exp_gen,
                        slot.gen
                    );
                    return;
                }
            }
            *self.last_error_session.write().await = None;
            self.stop_single_slot_locked(&slot.session_id, true, true, true)
                .await;
        } else {
            if expected_generation.unwrap_or(0) == 0 {
                *self.last_error_session.write().await = None;
            }
            self.broadcast_snapshot().await;
        }
    }

    async fn stop_all_sessions_locked(&self, emit_log_and_snapshot: bool) {
        let ids: Vec<String> = self
            .sessions
            .read()
            .await
            .iter()
            .map(|s| s.session_id.clone())
            .collect();
        let had_any = !ids.is_empty();
        for id in ids {
            self.stop_single_slot_locked(&id, false, false, true).await;
        }
        self.failover_cooldowns.lock().await.clear();
        // Clean up legacy unscoped rule as well when 0 sessions remain
        if let Ok(_fw_guard) =
            tokio::time::timeout(Duration::from_secs(2), self.firewall_op_lock.lock()).await
        {
            cleanup_windows_virtual_lan_firewall_rule_for(None).await;
        } else {
            self.append_log(
                "warn",
                "firewall",
                "等待防火墙操作锁超时，已跳过清理全局防火墙规则",
            )
            .await;
        }
        if emit_log_and_snapshot && had_any {
            self.append_log("info", "session", "已断开所有联机并清理后台进程")
                .await;
            self.broadcast_snapshot().await;
        }
    }

    pub(super) async fn stop_single_slot_locked(
        &self,
        session_id: &str,
        emit_log_and_snapshot: bool,
        allow_handoff: bool,
        abort_poller: bool,
    ) {
        let Some(slot) = self.remove_slot_from_list(session_id).await else {
            return;
        };

        if let Some(handle) = slot.poller_task.lock().await.take() {
            // Never abort the currently executing poller task itself, otherwise the very next
            // `.await` cancels teardown (skipping EasyTier stop, firewall cleanup & error broadcast).
            let is_current_task = tokio::task::try_id().is_some_and(|id| id == handle.id());
            if abort_poller && !is_current_task {
                handle.abort();
            }
        }
        if let Some(listener) = slot.poke_listener.lock().await.take() {
            listener.stop();
        }
        if let Some(wol) = slot.wol_listener.lock().await.take() {
            wol.stop();
        }
        {
            let mut cds = self.poke_cooldowns.lock().await;
            cds.retain(|(sid, _), _| sid != session_id);
        }
        self.udp_p2p_loss_since
            .lock()
            .await
            .retain(|(sid, _), _| sid != session_id);
        if allow_handoff {
            self.failover_cooldowns.lock().await.remove(session_id);
        }
        let runner_opt = slot.runner.lock().await.take();
        if let Some(mut r) = runner_opt {
            r.stop().await;
        }

        // Remove this slot's scoped firewall rule if no other active TUN slot shares the same subnet.
        // Always hold `firewall_op_lock` and re-check subnet usage so we can NEVER delete a rule
        // belonging to a newly reconnected session.
        let fw_cidr_opt = slot.fw_subnet_cidr.write().await.take();
        if let Some(cidr) = fw_cidr_opt {
            let still_used = self.any_active_tun_uses_subnet(&cidr, None).await;
            if !still_used {
                if let Ok(_fw_guard) =
                    tokio::time::timeout(Duration::from_secs(6), self.firewall_op_lock.lock()).await
                {
                    if !self.any_active_tun_uses_subnet(&cidr, None).await {
                        cleanup_windows_virtual_lan_firewall_rule_for(Some(&cidr)).await;
                    }
                } else {
                    self.append_log(
                        "warn",
                        "firewall",
                        format!("等待防火墙操作锁超时，已跳过清理子网 {cidr} 防火墙规则"),
                    )
                    .await;
                }
            }
        }

        let is_civ6_owner = self.civ6_owner_session_id.read().await.as_deref() == Some(session_id);
        if is_civ6_owner {
            self.civ6.lock().await.disable_async().await;
            *self.civ6_owner_session_id.write().await = None;
            // Hand off Civ VI adapter cleanly to another connected room that enabled it (skip during in-place slot reload)
            let remaining = if allow_handoff {
                self.sessions.read().await.clone()
            } else {
                Vec::new()
            };
            let mut handed_off = false;
            for cand in remaining {
                let (wants_civ6, civ6_override) = {
                    let lr = cand.last_req.read().await;
                    (lr.civ6_addon, lr.civ6_host_ip_override.clone())
                };
                // Separate lock scopes: never hold `info` while awaiting `civ6_notun_tunnel_port`!
                let (is_conn, mode, role, vip, host_vip) = {
                    let s = cand.info.read().await;
                    (
                        s.status == SessionStatus::Connected,
                        s.mode,
                        s.role,
                        s.virtual_ip.clone(),
                        civ6_override
                            .filter(|o| !o.trim().is_empty())
                            .unwrap_or_else(|| s.host_virtual_ip.clone()),
                    )
                };
                let notun_port = *cand.civ6_notun_tunnel_port.read().await;
                if wants_civ6 && is_conn {
                    let ok = {
                        let mut civ6 = self.civ6.lock().await;
                        civ6.set_target_host_ip(host_vip.clone());
                        civ6.enable(
                            Some(cand.session_id.clone()),
                            Some(cand.gen),
                            mode,
                            role,
                            &vip,
                            &host_vip,
                            notun_port,
                            Some(cand.peer_vips_shared.clone()),
                        )
                        .await
                        .is_ok()
                    };
                    if ok {
                        *self.civ6_owner_session_id.write().await = Some(cand.session_id.clone());
                        cand.info.write().await.civ6_addon = true;
                        handed_off = true;
                        break;
                    }
                }
            }
            if !handed_off && allow_handoff {
                self.restore_broadcast_relay_after_civ6().await;
            }
        }

        if self
            .suspended_broadcast_owner_session_id
            .read()
            .await
            .as_deref()
            == Some(session_id)
        {
            *self.suspended_broadcast_owner_session_id.write().await = None;
        }

        if self.broadcast_owner_session_id.read().await.as_deref() == Some(session_id) {
            if let Some(mut relay) = self.broadcast_relay.lock().await.take() {
                relay.stop();
            }
            *self.broadcast_owner_session_id.write().await = None;
            // Hand off broadcast relay cleanly to another connected TUN room that explicitly enabled it,
            // preserving ONLY that room's configured broadcast ports (skip during in-place slot reload).
            if allow_handoff {
                let remaining = self.sessions.read().await.clone();
                for cand in remaining {
                    let (wants, custom_ports) = {
                        let lr = cand.last_req.read().await;
                        (lr.broadcast_relay, lr.broadcast_ports.clone())
                    };
                    let (is_conn_tun, vip_str, host_vip_str, cand_civ6) = {
                        let s = cand.info.read().await;
                        (
                            s.status == SessionStatus::Connected && s.mode == NetworkMode::Tun,
                            s.virtual_ip.clone(),
                            s.host_virtual_ip.clone(),
                            s.civ6_addon,
                        )
                    };
                    if wants && is_conn_tun {
                        let pfx = parse_subnet_prefix(if host_vip_str.is_empty() {
                            HOST_DEFAULT_VIP
                        } else {
                            &host_vip_str
                        });
                        let local_v4 = vip_str
                            .parse::<Ipv4Addr>()
                            .unwrap_or(Ipv4Addr::new(pfx.0, pfx.1, pfx.2, 1));
                        let host_civ6_active =
                            cand_civ6 || self.civ6.lock().await.is_enabled();
                        let mut handoff_ports = super::super::effective_broadcast_ports_for_room(
                            &custom_ports,
                            self.listen_port,
                            host_civ6_active,
                        );
                        if handoff_ports.is_empty() {
                            if custom_ports.is_empty() {
                                handoff_ports =
                                    crate::lan_broadcast::DEFAULT_BROADCAST_PORTS.to_vec();
                            } else {
                                self.append_log(
                                    "warn",
                                    "broadcast",
                                    format!(
                                        "房间「{}」显式配置的自定义广播端口无效或与文明 6 端口冲突，已跳过自动接管广播转发",
                                        cand.label
                                    ),
                                )
                                .await;
                                continue;
                            }
                        }
                        let mut guard = self.broadcast_relay.lock().await;
                        if let Ok(relay) = LanBroadcastRelay::start(
                            handoff_ports,
                            cand.peer_vips_shared.clone(),
                            local_v4,
                            pfx,
                            self.listen_port,
                        ) {
                            *guard = Some(relay);
                            drop(guard);
                            *self.broadcast_owner_session_id.write().await =
                                Some(cand.session_id.clone());
                            cand.info.write().await.broadcast_relay = true;
                            break;
                        }
                    }
                }
            }
        }

        slot.peers.write().await.clear();
        slot.peer_vips_shared.write().await.clear();
        slot.bound_notun_ports.write().await.clear();
        slot.traffic_tracker.write().await.reset();

        if emit_log_and_snapshot {
            self.append_log(
                "info",
                "session",
                format!("已断开房间「{}」并清理后台进程", slot.label),
            )
            .await;
            self.broadcast_snapshot().await;
        }
    }

    /// Switch network mode (`tun` <-> `no_tun`) for the focused (or specified) session.
    /// In multi-connect mode, restarts ONLY that session while keeping sibling rooms connected!
    pub async fn switch_network_mode(
        self: &Arc<Self>,
        mode: NetworkMode,
        session_id: Option<&str>,
    ) -> Result<bool, String> {
        let _op_guard = self.session_op_lock.lock().await;
        if let Some(raw_sid) = session_id {
            if raw_sid.trim().is_empty() {
                return Err("指定的会话 ID 不能为空".to_string());
            }
        }
        let target_slot = self.find_slot(session_id).await;
        if session_id.is_some() && target_slot.is_none() {
            return Err("目标联机会话已结束或不存在，已取消模式切换以防误改其他房间".to_string());
        }

        let mode_label = match mode {
            NetworkMode::Tun => "虚拟局域网 (TUN)",
            NetworkMode::NoTun => "免权限端口隧道 (No-TUN)",
        };

        if let Some(slot) = target_slot {
            self.append_log(
                "info",
                "session",
                format!(
                    "房间「{}」已切换为 {mode_label}，正在自动重启联机引擎使其生效...",
                    slot.label
                ),
            )
            .await;
            let mut req = slot.last_req.read().await.clone();
            let (nick, kcp) = {
                let cfg = self.persisted.read().await;
                (cfg.settings.nickname.clone(), cfg.settings.enable_kcp)
            };
            if !nick.trim().is_empty() {
                req.nickname = nick;
            }
            req.enable_kcp = kcp;
            req.mode = mode;
            // Restart / validate FIRST so a TUN subnet collision never mutates saved room mode or drops the live slot!
            self.start_session_locked(req, slot.is_ephemeral, false, Some(slot.session_id.clone()))
                .await?;
            let slot_room_id = slot.room_id.clone();
            if let Err(e) = self
                .mutate_persisted(|cfg| {
                    cfg.settings.preferred_mode = mode;
                    if let Some(ref rid) = slot_room_id {
                        if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                            room.mode = mode;
                            room.updated_at = Utc::now();
                        }
                    }
                    Ok(())
                })
                .await
            {
                self.append_log(
                    "warn",
                    "session",
                    format!("房间「{}」已切换网络模式，但保存配置失败: {e}", slot.label),
                )
                .await;
            }
            self.broadcast_snapshot().await;
            Ok(true)
        } else {
            if let Err(e) = self
                .mutate_persisted(|cfg| {
                    cfg.settings.preferred_mode = mode;
                    if let Some(active_id) = cfg.active_room_id.clone() {
                        if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == active_id) {
                            room.mode = mode;
                            room.updated_at = Utc::now();
                        }
                    } else if let Some(first) = cfg.rooms.first_mut() {
                        first.mode = mode;
                        first.updated_at = Utc::now();
                    }
                    Ok(())
                })
                .await
            {
                self.append_log(
                    "warn",
                    "session",
                    format!("切换联机模式为 {mode_label} 时保存配置失败: {e}"),
                )
                .await;
                return Err(e);
            }
            self.append_log("info", "session", format!("已切换联机模式为 {mode_label}"))
                .await;
            self.broadcast_snapshot().await;
            Ok(false)
        }
    }

    /// Toggle reliable TCP relay fallback (`disable_p2p` + `disable_udp_hole_punching`) on an
    /// active session slot, either automatically on sustained direct-UDP packet loss or manually.
    pub fn set_session_force_relay<'a>(
        self: &'a Arc<Self>,
        force_relay: bool,
        session_id: Option<&'a str>,
        reason: Option<String>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        self.set_session_force_relay_for_gen(force_relay, session_id, None, reason)
    }

    pub(crate) fn set_session_force_relay_for_gen<'a>(
        self: &'a Arc<Self>,
        force_relay: bool,
        session_id: Option<&'a str>,
        expected_gen: Option<u64>,
        reason: Option<String>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            let target_slot = self
                .find_slot(session_id)
                .await
                .ok_or_else(|| "当前没有正在运行的联机房间".to_string())?;
            if let Some(exp) = expected_gen {
                if target_slot.gen != exp {
                    return Ok(());
                }
            }
            let (is_connected, already_same, slot_label, sid) = {
                let info = target_slot.info.read().await;
                (
                    info.status == SessionStatus::Connected,
                    info.force_relay == force_relay,
                    target_slot.label.clone(),
                    target_slot.session_id.clone(),
                )
            };
            if !is_connected {
                return Err("当前房间尚未连接就绪".into());
            }
            if already_same {
                return Ok(());
            }

            let mut req = target_slot.last_req.read().await.clone();
            if force_relay && req.peer_uris.is_empty() {
                return Err("当前房间未配置任何中继节点，无法切换至中继模式".into());
            }
            req.force_relay = force_relay;
            // When user manually restores P2P direct mode, suppress auto-fallback for this session
            // so the 10s loss guard won't immediately yank them back to relay against their will.
            req.disable_auto_relay_fallback = !force_relay;

            let log_msg = if force_relay {
                reason.clone().unwrap_or_else(|| {
                    format!("房间「{slot_label}」已切换为稳定中继模式（禁用 UDP 直连打洞）")
                })
            } else {
                format!("房间「{slot_label}」已恢复 P2P 直连模式，正在重连...")
            };
            self.append_log(
                if force_relay { "warn" } else { "info" },
                "session",
                log_msg.clone(),
            )
            .await;

            self.start_session_locked(req, target_slot.is_ephemeral, false, Some(sid.clone()))
                .await?;

            if let Some(new_slot) = self.find_slot(Some(&sid)).await {
                let mut info = new_slot.info.write().await;
                info.force_relay = force_relay;
                info.force_relay_reason = if force_relay {
                    Some(reason.unwrap_or_else(|| "已手动切换稳定中继模式".to_string()))
                } else {
                    None
                };
            }
            self.broadcast_snapshot().await;
            Ok(())
        })
    }

    pub(super) fn auto_restart_crashed_slot<'a>(
        self: &'a Arc<Self>,
        session_id: String,
        expected_gen: u64,
        _req: StartSessionRequest,
        _is_ephemeral: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool, String>> + Send + 'a>> {
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            if self.is_shutting_down() {
                return Ok(false);
            }
            let slot = self
                .sessions
                .read()
                .await
                .iter()
                .find(|s| s.session_id == session_id && s.gen == expected_gen)
                .cloned();
            let Some(slot) = slot else {
                return Ok(false);
            };
            let latest_req = slot.last_req.read().await.clone();
            let latest_ephemeral = slot.is_ephemeral;
            self.start_session_locked(latest_req, latest_ephemeral, false, Some(session_id))
                .await?;
            Ok(true)
        })
    }

    pub(crate) fn hot_reload_session_slot<'a>(
        self: &'a Arc<Self>,
        session_id: &'a str,
        reason: &'a str,
        only_if_notun: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        self.hot_reload_session_slot_for_gen(session_id, None, reason, only_if_notun)
    }

    /// Hot-reload a specific session slot with a pre-built candidate `StartSessionRequest`
    /// while the caller ALREADY holds `self.session_op_lock`.
    /// Because `slot.last_req` is never mutated beforehand, `start_session_locked`'s automatic
    /// rollback snapshot always captures the exact previous working configuration.
    pub(crate) fn hot_reload_session_slot_with_req_locked<'a>(
        self: &'a Arc<Self>,
        session_id: &'a str,
        expected_gen: u64,
        next_req: StartSessionRequest,
        force_civ6_addon: bool,
        reason: &'a str,
        only_if_notun: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let Some(slot) = self.find_slot(Some(session_id)).await else {
                return Err("目标会话已断开，无法热重载".to_string());
            };
            if slot.gen != expected_gen {
                return Err("目标会话已变更，请重试".to_string());
            }
            let pro_mode = self.persisted.read().await.settings.pro_mode;
            let should_reload = {
                let s = slot.info.read().await;
                s.status == SessionStatus::Connected
                    && (!only_if_notun
                        || (s.mode == NetworkMode::NoTun
                            && (s.role == RoomRole::Client || pro_mode)))
            };
            if !should_reload {
                return Ok(());
            }
            self.append_log(
                "info",
                "session",
                format!("检测到{reason}，正在热重载房间「{}」使其立即生效...", slot.label),
            )
            .await;
            if let Err(e) = self
                .start_session_locked(
                    next_req,
                    slot.is_ephemeral,
                    force_civ6_addon,
                    Some(slot.session_id.clone()),
                )
                .await
            {
                self.append_log("warn", "session", format!("热重载失败: {e}"))
                    .await;
                return Err(e);
            }
            Ok(())
        })
    }

    /// Minimal delta adjustments applied by background poller tasks INSIDE `session_op_lock`
    /// onto the LATEST `slot.last_req`, preventing stale pre-lock snapshots from clobbering
    /// concurrent same-generation user toggles (e.g. enabling TUN Civ6 or broadcast relay).
    pub(crate) fn hot_reload_session_slot_with_adjustment<'a>(
        self: &'a Arc<Self>,
        session_id: &'a str,
        expected_gen: u64,
        adjustment: SessionAutoAdjustment,
        reason: &'a str,
        only_if_notun: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            let Some(slot) = self.find_slot(Some(session_id)).await else {
                return Err("目标会话已断开，无法热重载".to_string());
            };
            if slot.gen != expected_gen {
                return Err("目标会话已变更，已跳过过期的自动调整".to_string());
            }
            let mut next_req = slot.last_req.read().await.clone();
            apply_session_auto_adjustment(&mut next_req, adjustment);
            self.hot_reload_session_slot_with_req_locked(
                session_id,
                expected_gen,
                next_req,
                false,
                reason,
                only_if_notun,
            )
            .await
        })
    }

    /// Acquires `self.session_op_lock` and delegates to `hot_reload_session_slot_with_req_locked`.
    #[allow(dead_code)]
    pub(crate) fn hot_reload_session_slot_with_req<'a>(
        self: &'a Arc<Self>,
        session_id: &'a str,
        expected_gen: u64,
        next_req: StartSessionRequest,
        force_civ6_addon: bool,
        reason: &'a str,
        only_if_notun: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            self.hot_reload_session_slot_with_req_locked(
                session_id,
                expected_gen,
                next_req,
                force_civ6_addon,
                reason,
                only_if_notun,
            )
            .await
        })
    }

    pub(crate) fn hot_reload_session_slot_for_gen<'a>(
        self: &'a Arc<Self>,
        session_id: &'a str,
        expected_gen: Option<u64>,
        reason: &'a str,
        only_if_notun: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            let Some(slot) = self.find_slot(Some(session_id)).await else {
                return;
            };
            if let Some(exp) = expected_gen {
                if slot.gen != exp {
                    return;
                }
            }
            let pro_mode = self.persisted.read().await.settings.pro_mode;
            let should_reload = {
                let s = slot.info.read().await;
                s.status == SessionStatus::Connected
                    && (!only_if_notun
                        || (s.mode == NetworkMode::NoTun
                            && (s.role == RoomRole::Client || pro_mode)))
            };
            if !should_reload {
                return;
            }
            let req = slot.last_req.read().await.clone();
            self.append_log(
                "info",
                "session",
                format!("检测到{reason}，正在热重载房间「{}」使其立即生效...", slot.label),
            )
            .await;
            if let Err(e) = self
                .start_session_locked(req, slot.is_ephemeral, false, Some(slot.session_id.clone()))
                .await
            {
                self.append_log("warn", "session", format!("热重载失败: {e}"))
                    .await;
            }
        })
    }
}
