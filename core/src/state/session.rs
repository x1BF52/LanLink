use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{mpsc, Mutex, RwLock};

use crate::config::{
    generate_random_room_credentials, normalize_easytier_uri, PersistedConfig,
};
use crate::easytier::{
    assign_virtual_ip, discover_easytier_binaries, parse_subnet_prefix, pick_free_local_udp_port,
    query_peers_json_from, EasyTierRunner, HOST_DEFAULT_VIP,
};
use crate::lan_broadcast::LanBroadcastRelay;
use crate::models::{
    ActiveSessionInfo, ContinuousPingReport, ContinuousPingRequest, DiscoveredRoute, NetworkMode,
    PeerInfo, PokePeerRequest, PortForwardRule, PortProtocol, RelayNode, RoomProfile,
    RoomProfileInput, RoomRole, SessionStatus, StartSessionRequest, ToggleAcceptRouteRequest,
    WakeWolRequest, WakeWolResponse,
};
use crate::poke::{send_poke_udp, PokeListener, OUTGOING_PER_TARGET_COOLDOWN};
use crate::wol::{parse_and_normalize_mac, send_signed_wol_via_peer, WolRelayListener};
use crate::network::{
    cleanup_windows_virtual_lan_firewall_rule_for, detect_occupied_ipv4_networks,
    pick_non_conflicting_host_vip_cidr, suggest_room_host_vip, Ipv4Network,
};
#[cfg(windows)]
use crate::network::{
    fix_windows_firewall_for_lanlink_adapter, is_elevated_admin,
    set_lanlink_adapter_metric_win32_for,
};

use super::{AppState, SessionSlot, SessionTrafficTracker, MAX_CONCURRENT_SESSIONS};

/// Returns true if an EasyTier URI host is already a raw IPv4 address (immune to router Fake-IP DNS).
fn uri_uses_raw_ipv4(uri: &str) -> bool {
    let Some((_, rest)) = uri.split_once("://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or(rest);
    let host = host_port
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(host_port);
    host.parse::<Ipv4Addr>().is_ok()
}

/// Collect enabled custom relays plus up to 4 fastest reachable/untested public relays.
/// Never starves EasyTier down to 0~1 nodes when a transient router-proxy DNS hiccup marks public
/// relays temporarily unreachable during background ping: pads up to 4 nodes (raw IPv4 first).
fn collect_default_relay_uris(cfg: &PersistedConfig, use_public: bool) -> Vec<String> {
    let mut relay_uris: Vec<String> = Vec::new();
    for r in cfg.relays.iter().filter(|r| !r.is_public && r.enabled) {
        if !relay_uris.contains(&r.uri) {
            relay_uris.push(r.uri.clone());
        }
    }
    if use_public {
        let mut pub_relays: Vec<&RelayNode> = cfg
            .relays
            .iter()
            .filter(|r| r.is_public && r.enabled && r.reachable != Some(false))
            .collect();
        pub_relays.sort_by(|a, b| {
            a.last_rtt_ms
                .unwrap_or(500.0)
                .partial_cmp(&b.last_rtt_ms.unwrap_or(500.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut added_pub = 0usize;
        for r in pub_relays {
            if added_pub >= 4 {
                break;
            }
            if !relay_uris.contains(&r.uri) {
                relay_uris.push(r.uri.clone());
                added_pub += 1;
            }
        }
        // Fallback padding: if fewer than 4 public relays survived ping (e.g. router Fake-IP timed
        // out domain probes), pad from remaining enabled public relays (preferring raw IPv4 first)
        // so EasyTier always has multiple failover relays instead of looping on a single peer.
        if added_pub < 4 {
            let mut fallback: Vec<&RelayNode> = cfg
                .relays
                .iter()
                .filter(|r| r.is_public && r.enabled && r.reachable == Some(false))
                .collect();
            fallback.sort_by_key(|r| if uri_uses_raw_ipv4(&r.uri) { 0u8 } else { 1u8 });
            for r in fallback {
                if added_pub >= 4 {
                    break;
                }
                if !relay_uris.contains(&r.uri) {
                    relay_uris.push(r.uri.clone());
                    added_pub += 1;
                }
            }
        }
    }
    relay_uris
}

fn expand_protocols(p: PortProtocol) -> &'static [PortProtocol] {
    match p {
        PortProtocol::Tcp => &[PortProtocol::Tcp],
        PortProtocol::Udp => &[PortProtocol::Udp],
        PortProtocol::Both => &[PortProtocol::Tcp, PortProtocol::Udp],
    }
}

/// Allocate the first unused Wintun device name (`LanLink`, `LanLink-2`, `LanLink-3`, `LanLink-4`, ...).
fn pick_free_dev_name(used: &[String]) -> String {
    if cfg!(target_os = "android") {
        return "LanLink".to_string();
    }
    const CANDIDATES: &[&str] = &["LanLink", "LanLink-2", "LanLink-3", "LanLink-4"];
    for cand in CANDIDATES {
        if !used.iter().any(|u| u.eq_ignore_ascii_case(cand)) {
            return (*cand).to_string();
        }
    }
    for idx in 5u32..=64u32 {
        let cand = format!("LanLink-{idx}");
        if !used.iter().any(|u| u.eq_ignore_ascii_case(&cand)) {
            return cand;
        }
    }
    format!("LanLink-{}", &uuid::Uuid::new_v4().simple().to_string()[..6])
}

impl AppState {
    pub async fn start_active_room(
        self: &Arc<Self>,
        room_id: Option<&str>,
        concurrent: bool,
    ) -> Result<(), String> {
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

        let _op_guard = self.session_op_lock.lock().await;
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
            },
            false,
            profile.civ6_addon,
            None,
        )
        .await
    }

    pub async fn start_session(self: &Arc<Self>, req: StartSessionRequest) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        let (
            matched_room_id,
            matched_label,
            matched_civ6,
            matched_broadcast,
            matched_broadcast_ports,
            matched_presets,
        ) = {
            let cfg = self.persisted.read().await;
            if let Some(r) = cfg.rooms.iter().find(|r| r.room_name == req.room_name.trim()) {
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
        };
        let is_ephemeral = req.room_id.is_none() && matched_room_id.is_none();
        let effective_civ6 = req.civ6_addon || matched_civ6;
        let req = StartSessionRequest {
            room_id: req.room_id.or(matched_room_id),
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
            ..req
        };
        self.start_session_locked(req, is_ephemeral, effective_civ6, None)
            .await
    }

    /// Switch the UI focus to a specific active session slot in multi-connect mode.
    pub async fn focus_session(&self, session_id: &str) -> Result<(), String> {
        let trimmed = session_id.trim();
        let exists = {
            let slots = self.sessions.read().await;
            slots.iter().any(|s| s.session_id == trimmed)
        };
        if !exists {
            return Err("指定的联机会话不存在或已断开".into());
        }
        *self.focused_session_id.write().await = Some(trimmed.to_string());
        self.broadcast_snapshot().await;
        Ok(())
    }

    /// Internal locked entry point for starting or replacing a session slot.
    /// - When `replace_slot_id` is `Some(id)`: replaces ONLY that slot (used by mode switch / hot-reload).
    /// - When `req.concurrent` is `true` (Desktop only): keeps existing active slots running and adds a new slot.
    /// - Otherwise: tears down existing active slots first (single-room behavior).
    async fn start_session_locked(
        self: &Arc<Self>,
        mut req: StartSessionRequest,
        is_ephemeral: bool,
        force_civ6_addon: bool,
        replace_slot_id: Option<String>,
    ) -> Result<(), String> {
        // Strict Simple <-> Pro mode runtime isolation:
        // In Simple Mode (`pro_mode == false`), all Pro overrides are ignored at runtime without
        // deleting saved room config, so switching back to Simple Mode guarantees clean defaults!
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
        if replace_slot_id.is_some() {
            req.enable_quic_proxy = cfg_quic;
            req.enable_kcp = cfg_kcp && !cfg_quic;
            req.latency_first = cfg_latency_first;
        } else {
            req.enable_quic_proxy = req.enable_quic_proxy || cfg_quic;
            if req.enable_quic_proxy {
                req.enable_kcp = false;
            }
            req.latency_first = req.latency_first || cfg_latency_first;
        }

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
            // Re-hydrate saved room Pro fields on reload/reconnect (e.g. after switching Simple -> Pro)
            if replace_slot_id.is_some() {
                if let Some(ref rid) = req.room_id {
                    let cfg = self.persisted.read().await;
                    if let Some(room) = cfg.rooms.iter().find(|r| &r.id == rid) {
                        if req.virtual_ip_override.is_none() {
                            req.virtual_ip_override = room.local_virtual_ip.clone();
                        }
                        if req.proxy_networks.is_empty() && !room.proxy_networks.is_empty() {
                            req.proxy_networks = room.proxy_networks.clone();
                        }
                        if req.accept_routes.is_empty() && !room.accept_routes.is_empty() {
                            req.accept_routes = room.accept_routes.clone();
                        }
                        if !req.allow_wol_relay && room.allow_wol_relay {
                            req.allow_wol_relay = true;
                        }
                        if req.allow_wol_relay && room.wol_whitelist_only && req.wol_allowed_macs.is_none() {
                            req.wol_allowed_macs = Some(
                                room.wol_devices.iter().map(|d| d.mac.clone()).collect(),
                            );
                        }
                    }
                }
            }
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

        let trimmed_room_name = req.room_name.trim().to_string();
        if trimmed_room_name.is_empty() {
            return Err("房间名称不能为空".into());
        }
        if req.room_secret.trim().is_empty() {
            return Err("房间密码不能为空（EasyTier 将使用密码进行端到端加密）".into());
        }
        if trimmed_room_name.chars().any(char::is_control)
            || req.room_secret.chars().any(char::is_control)
        {
            return Err("房间名称或密码不能包含控制字符或换行符".into());
        }

        // Android strictly allows 1 active session (single VpnService).
        let effective_concurrent =
            cfg!(not(target_os = "android")) && req.concurrent && replace_slot_id.is_none();

        if !effective_concurrent && replace_slot_id.is_none() {
            *self.last_error_session.write().await = None;
        }

        // Preserve Civ6, broadcast ports, and ephemeral port forwards when replacing an existing slot (inspected BEFORE teardown!)
        let mut was_civ6_enabled = force_civ6_addon;
        #[allow(unused_variables)]
        let mut was_broadcast_ports: Option<Vec<u16>> = None;
        let mut was_ephemeral_port_forwards: Option<Vec<PortForwardRule>> = None;
        let mut preserve_session_id: Option<String> = None;

        if let Some(ref repl_id) = replace_slot_id {
            if self.civ6_owner_session_id.read().await.as_deref() == Some(repl_id.as_str()) {
                was_civ6_enabled = was_civ6_enabled || self.civ6.lock().await.is_enabled();
            }
            if self.broadcast_owner_session_id.read().await.as_deref() == Some(repl_id.as_str()) {
                was_broadcast_ports = self
                    .broadcast_relay
                    .lock()
                    .await
                    .as_ref()
                    .map(|r| r.ports.clone());
            }
            if let Some(old_slot) = self.find_slot(Some(repl_id.as_str())).await {
                if old_slot.room_id.is_none() {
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
            let info = s.info.read().await;
            if info.mode == NetworkMode::Tun {
                used_dev_names.push(s.dev_name.clone());
                let (a, b, c) = parse_subnet_prefix(if !info.host_virtual_ip.is_empty() {
                    &info.host_virtual_ip
                } else {
                    &info.virtual_ip
                });
                other_tun_subnets.push((
                    Ipv4Network::from_prefix(Ipv4Addr::new(a, b, c, 1), 24),
                    s.label.clone(),
                ));
            } else if info.mode == NetworkMode::NoTun {
                for &(proto, port) in s.bound_notun_ports.read().await.iter() {
                    other_notun_binds.insert((proto, port), s.label.clone());
                }
            }
        }

        let dev_name = if req.mode == NetworkMode::Tun {
            pick_free_dev_name(&used_dev_names)
        } else {
            "LanLink".to_string()
        };

        let my_gen = self.session_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let session_id = preserve_session_id
            .unwrap_or_else(|| format!("sess-{}-{}", my_gen, &uuid::Uuid::new_v4().to_string()[..8]));
        let display_label = req
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| trimmed_room_name.clone());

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

        // Subnet allocation + strict multi-session TUN collision check
        let seed = format!(
            "{}:{}",
            self.store.data_dir().to_string_lossy(),
            machine_salt
        );
        let (host_virtual_ip, subnet_avoided_conflict) = if req.role == RoomRole::Host {
            let mut occupied = detect_occupied_ipv4_networks();
            for (net, _) in &other_tun_subnets {
                occupied.push(*net);
            }
            if req.host_virtual_ip_override.is_some() {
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
            }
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
            }
            (h, false)
        };

        let subnet_prefix = parse_subnet_prefix(&host_virtual_ip);
        let virtual_ip = assign_virtual_ip(
            req.role,
            &nickname,
            &seed,
            subnet_prefix,
            req.virtual_ip_override.as_deref(),
        );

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
                    super::build_preset_port_forwards(&req.game_presets, &all_presets, None);
                for cf in &req.custom_port_forwards {
                    if cf.local_port == 0
                        || cf.remote_port == 0
                        || cf.local_port == self.listen_port
                        || cf.local_port == crate::poke::POKE_UDP_PORT
                        || cf.local_port == crate::wol::WOL_UDP_PORT
                        || cf.local_port == 1900
                        || cf.local_port == 5353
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
                let mut rules: Vec<PortForwardRule> = self
                    .persisted
                    .read()
                    .await
                    .port_forwards
                    .iter()
                    .filter(|r| r.enabled && r.room_id.as_deref() == Some(rid.as_str()))
                    .cloned()
                    .collect();
                // Ensure any presets requested on the room are materialized even if not yet stored
                for extra in super::build_preset_port_forwards(
                    &req.game_presets,
                    &all_presets,
                    Some(rid.clone()),
                ) {
                    let exists = rules.iter().any(|r| {
                        r.preset_id == extra.preset_id
                            && r.remote_port == extra.remote_port
                            && r.protocol == extra.protocol
                    });
                    if !exists {
                        rules.push(extra);
                    }
                }
                rules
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
                let mut picked = pick_free_local_udp_port();
                for _ in 0..8 {
                    let collides = other_notun_binds.contains_key(&(PortProtocol::Udp, picked))
                        || bound_notun_pairs.contains(&(PortProtocol::Udp, picked));
                    if !collides {
                        break;
                    }
                    picked = pick_free_local_udp_port();
                }
                bound_notun_pairs.push((PortProtocol::Udp, picked));
                Some(picked)
            } else {
                None
            };

        let normalized_req = StartSessionRequest {
            nickname: nickname.clone(),
            room_name: trimmed_room_name.clone(),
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
            bound_notun_ports: RwLock::new(bound_notun_pairs),
            ephemeral_port_forwards: RwLock::new(ephemeral_rules),
        });

        *self.last_error_session.write().await = None;
        {
            let mut slots = self.sessions.write().await;
            slots.push(Arc::clone(&slot));
        }
        *self.focused_session_id.write().await = Some(session_id.clone());

        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            cfg.settings.nickname = nickname.clone();
            cfg.settings.preferred_mode = normalized_req.mode;
            cfg.settings.enable_kcp = normalized_req.enable_kcp;
            cfg.clone()
        };
        if let Err(e) = self.save_config_snapshot(cfg_clone).await {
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

        for spawn_attempt in 0..2u8 {
            let (log_tx, mut log_rx) = mpsc::unbounded_channel::<(String, String)>();
            let state_for_logs = Arc::clone(self);
            tokio::spawn(async move {
                while let Some((level, line)) = log_rx.recv().await {
                    state_for_logs.append_log(&level, "easytier", line).await;
                }
            });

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

            // Startup verification: wait up to 3.5s checking that easytier-core stays alive
            // and its RPC portal responds before flipping UI to Connected.
            let mut exited_early: Option<(usize, String)> = None;
            for step in 0..14usize {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if self.is_shutting_down() {
                    candidate.stop().await;
                    self.remove_slot_from_list(&slot.session_id).await;
                    return Err("核心引擎正在退出，已中止启动".to_string());
                }
                if let Some(exit_err) = candidate.try_check_exited() {
                    exited_early = Some((step, exit_err));
                    break;
                }
                let rpc_ready = candidate.probe_ready().await;
                if !rpc_ready {
                    continue;
                }
                rpc_ever_ready = true;
                if let Some(p) = candidate.query_peers_json().await {
                    initial_peers = Some(p);
                    break;
                }
            }

            if let Some((step, exit_err)) = exited_early {
                candidate.stop().await;
                let is_elevated = self.diagnostics.read().await.is_elevated_admin;
                let can_retry_rpc_race = spawn_attempt == 0
                    && !cfg!(target_os = "android")
                    && step < 4
                    && !exit_err.contains("0xc0000135")
                    && (normalized_req.mode != NetworkMode::Tun || is_elevated);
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
                    && !self.diagnostics.read().await.is_elevated_admin
                    && !exit_err.contains("0xc0000135")
                {
                    format!("{exit_err}（虚拟局域网 TUN 模式需要授权，可在联机页打开 TUN 开关完成授权或改用免权限模式）")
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
            runner.stop().await;
            let err_msg = if cfg!(target_os = "android") {
                "EasyTier 引擎在 3.5 秒内未就绪，请检查网络或重试。".to_string()
            } else {
                "EasyTier 内核 RPC 接口在 3.5 秒内未就绪（可能被安全软件拦截或端口异常），请重试。"
                    .to_string()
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
        self.append_log(
            "ok",
            "session",
            format!(
                "房间「{}」({}) 已就绪（虚拟 IP: {}，网卡: {}，模式: {:?}，节点数: {}，RPC: 127.0.0.1:{}）",
                display_label,
                normalized_req.room_name,
                virtual_ip,
                dev_name,
                normalized_req.mode,
                normalized_req.peer_uris.len(),
                rpc_port
            ),
        )
        .await;

        if civ6_enabled {
            let prev_civ6_owner = self.civ6_owner_session_id.read().await.clone();
            let enable_res = {
                let mut civ6 = self.civ6.lock().await;
                civ6.enable(
                    normalized_req.mode,
                    normalized_req.role,
                    &virtual_ip,
                    &host_virtual_ip,
                    civ6_tunnel_port,
                )
                .await
            };
            match enable_res {
                Ok(()) => {
                    if let Some(prev_owner) = prev_civ6_owner {
                        if prev_owner != slot.session_id {
                            if let Some(prev_slot) = self.find_slot(Some(&prev_owner)).await {
                                prev_slot.info.write().await.civ6_addon = false;
                            }
                        }
                    }
                    *self.civ6_owner_session_id.write().await = Some(slot.session_id.clone());
                    slot.info.write().await.civ6_addon = true;
                }
                Err(e) => {
                    self.append_log("warn", "civ6", format!("文明6插件自动启动失败: {e}"))
                        .await;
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
                if normalized_req.allow_wol_relay {
                    let (wol_log_tx, mut wol_log_rx) = mpsc::unbounded_channel::<(String, String)>();
                    let state_wol = Arc::clone(self);
                    tokio::spawn(async move {
                        while let Some((lvl, msg)) = wol_log_rx.recv().await {
                            state_wol.append_log(&lvl, "wol", msg).await;
                        }
                    });
                    let allowed_set = normalized_req.wol_allowed_macs.as_ref().map(|list| {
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
            // and ONLY forward THIS room's explicitly configured ports (falling back to 4445 if empty).
            let desired_ports = if let Some(prev) = was_broadcast_ports {
                let clean = crate::config::sanitize_broadcast_ports(&prev, self.listen_port);
                (!clean.is_empty()).then_some(clean)
            } else if normalized_req.broadcast_relay {
                let custom = crate::config::sanitize_broadcast_ports(
                    &normalized_req.broadcast_ports,
                    self.listen_port,
                );
                if !custom.is_empty() {
                    Some(custom)
                } else {
                    Some(crate::lan_broadcast::DEFAULT_BROADCAST_PORTS.to_vec())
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
                            if let Ok(restored) =
                                LanBroadcastRelay::start(old_ports, old_peers, old_vip, old_pfx)
                            {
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
                        *slot_fw.fw_subnet_cidr.write().await = Some(subnet_cidr.clone());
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
        let state_poll = Arc::clone(self);
        let slot_poll = Arc::clone(&slot);
        let poller = tokio::spawn(async move {
            let mut ticks: u64 = 0;
            let poller_started_at = std::time::Instant::now();
            let mut last_wall = std::time::SystemTime::now();
            let mut last_outbound_ip = if !cfg!(target_os = "android") {
                crate::network::detect_default_outbound_ipv4()
            } else {
                None
            };
            let mut net_change_grace_until: Option<std::time::Instant> = None;
            let mut zero_connectivity_since: Option<std::time::Instant> = None;
            let mut last_failover_at: Option<std::time::Instant> = None;
            let mut last_outbound_probe_at = std::time::Instant::now();
            loop {
                let is_live = state_poll
                    .sessions
                    .read()
                    .await
                    .iter()
                    .any(|s| s.session_id == slot_poll.session_id && s.gen == my_gen);
                if !is_live || state_poll.is_shutting_down() {
                    break;
                }

                let (exited_msg, rpc_target) = {
                    let mut guard = slot_poll.runner.lock().await;
                    match guard.as_mut() {
                        Some(r) => (r.try_check_exited(), Some(r.rpc_target())),
                        None => (None, None),
                    }
                };

                if let Some(msg) = exited_msg {
                    let can_auto_restart = !cfg!(target_os = "android")
                        && !state_poll.is_shutting_down()
                        && !msg.contains("0xc0000135");
                    let next_attempt = if can_auto_restart {
                        let mut tracker = state_poll.crash_restarts.lock().await;
                        let now = std::time::Instant::now();
                        tracker.retain(|_, (_, ts)| now.duration_since(*ts) < Duration::from_secs(180));
                        let entry = tracker
                            .entry(slot_poll.session_id.clone())
                            .or_insert((0, now));
                        if now.duration_since(entry.1) > Duration::from_secs(120) {
                            entry.0 = 0;
                        }
                        entry.1 = now;
                        if entry.0 < 3 {
                            entry.0 += 1;
                            Some(entry.0)
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    if let Some(attempt) = next_attempt {
                        let backoff_secs = 3u64 * (1u64 << (attempt - 1));
                        state_poll
                            .append_log(
                                "warn",
                                "easytier",
                                format!(
                                    "房间「{}」引擎异常退出（{msg}），{backoff_secs} 秒后自动重连（第 {attempt}/3 次）...",
                                    slot_poll.label
                                ),
                            )
                            .await;
                        {
                            let mut info = slot_poll.info.write().await;
                            info.status = SessionStatus::Starting;
                            info.error_message = Some(format!(
                                "引擎意外中断，正在自动重连（第 {attempt}/3 次）..."
                            ));
                        }
                        state_poll.broadcast_snapshot().await;

                        let deadline =
                            std::time::Instant::now() + Duration::from_secs(backoff_secs);
                        let mut aborted = false;
                        while std::time::Instant::now() < deadline {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            let still_same = !state_poll.is_shutting_down()
                                && state_poll.sessions.read().await.iter().any(|s| {
                                    s.session_id == slot_poll.session_id && s.gen == my_gen
                                });
                            if !still_same {
                                aborted = true;
                                break;
                            }
                        }
                        if aborted {
                            break;
                        }

                        let req = slot_poll.last_req.read().await.clone();
                        let session_id = slot_poll.session_id.clone();
                        let is_ephemeral = slot_poll.is_ephemeral;
                        match state_poll
                            .auto_restart_crashed_slot(session_id, my_gen, req, is_ephemeral)
                            .await
                        {
                            Ok(true) => {
                                state_poll
                                    .append_log(
                                        "ok",
                                        "easytier",
                                        format!("房间「{}」自动重连成功", slot_poll.label),
                                    )
                                    .await;
                                break;
                            }
                            Ok(false) => {
                                // Slot was replaced or manually stopped while acquiring lock
                                break;
                            }
                            Err(restart_err) => {
                                state_poll
                                    .append_log(
                                        "error",
                                        "easytier",
                                        format!(
                                            "房间「{}」自动重连失败: {restart_err}",
                                            slot_poll.label
                                        ),
                                    )
                                    .await;
                                let _op2 = state_poll.session_op_lock.lock().await;
                                let mut err_info = slot_poll.info.read().await.clone();
                                err_info.status = SessionStatus::Error;
                                err_info.error_message = Some(restart_err);
                                state_poll
                                    .stop_single_slot_locked(
                                        &slot_poll.session_id,
                                        false,
                                        true,
                                        false,
                                    )
                                    .await;
                                if state_poll.sessions.read().await.is_empty() {
                                    *state_poll.last_error_session.write().await = Some(err_info);
                                }
                                state_poll.broadcast_snapshot().await;
                                break;
                            }
                        }
                    }

                    state_poll
                        .append_log(
                            "error",
                            "easytier",
                            format!("房间「{}」引擎异常退出: {msg}", slot_poll.label),
                        )
                        .await;
                    let _op = state_poll.session_op_lock.lock().await;
                    let mut err_info = slot_poll.info.read().await.clone();
                    err_info.status = SessionStatus::Error;
                    err_info.error_message = Some(msg);
                    state_poll
                        .stop_single_slot_locked(&slot_poll.session_id, false, true, false)
                        .await;
                    if state_poll.sessions.read().await.is_empty() {
                        *state_poll.last_error_session.write().await = Some(err_info);
                    }
                    state_poll.broadcast_snapshot().await;
                    break;
                }

                let mut changed = false;
                if let Some(target) = rpc_target {
                    if let Some(peers) = query_peers_json_from(&target).await {
                        changed = state_poll
                            .apply_peers_update_for(&slot_poll, peers, true)
                            .await;
                    }
                }

                let is_still_live = state_poll
                    .sessions
                    .read()
                    .await
                    .iter()
                    .any(|s| s.session_id == slot_poll.session_id && s.gen == my_gen);
                if !is_still_live {
                    break;
                }

                // Periodically push snapshot if broadcast/civ6 counters changed or peers changed
                let addons_active = ticks.is_multiple_of(3)
                    && (state_poll.broadcast_owner_session_id.read().await.as_deref()
                        == Some(slot_poll.session_id.as_str())
                        || state_poll.civ6_owner_session_id.read().await.as_deref()
                            == Some(slot_poll.session_id.as_str()));
                if changed || addons_active {
                    state_poll.broadcast_snapshot().await;
                }

                // Runtime self-healing watchdog (desktop/Linux):
                // 1) Detect OS sleep/hibernation wake-up via wall-clock jump (>25s per 2s tick)
                // 2) Detect outbound IPv4 change (Wi-Fi <-> Ethernet / DHCP renewal) every ~10s
                // 3) Detect dead-relay stall (0 public relays & 0 remote peers for >= 24s) and auto-failover
                if !cfg!(target_os = "android") {
                    let now_wall = std::time::SystemTime::now();
                    if now_wall
                        .duration_since(last_wall)
                        .unwrap_or_default()
                        > Duration::from_secs(25)
                    {
                        crate::network::invalidate_bypass_dns_cache();
                        net_change_grace_until =
                            Some(std::time::Instant::now() + Duration::from_secs(8));
                        state_poll
                            .append_log(
                                "info",
                                "session",
                                format!("检测到系统休眠唤醒，正在核验房间「{}」隧道连通性...", slot_poll.label),
                            )
                            .await;
                    }
                    last_wall = now_wall;

                    if last_outbound_probe_at.elapsed() >= Duration::from_secs(10) {
                        last_outbound_probe_at = std::time::Instant::now();
                        if let Ok(Ok(Some(cur_ip))) = tokio::time::timeout(
                            Duration::from_secs(2),
                            tokio::task::spawn_blocking(crate::network::detect_default_outbound_ipv4),
                        )
                        .await
                        {
                            if last_outbound_ip.is_some_and(|prev| prev != cur_ip) {
                                crate::network::invalidate_bypass_dns_cache();
                                net_change_grace_until =
                                    Some(std::time::Instant::now() + Duration::from_secs(8));
                                state_poll
                                    .append_log(
                                        "info",
                                        "session",
                                        format!(
                                            "检测到本机网络切换 ({cur_ip})，正在核验房间「{}」连通性...",
                                            slot_poll.label
                                        ),
                                    )
                                    .await;
                            }
                            last_outbound_ip = Some(cur_ip);
                        }
                    }

                    let (has_relay, has_remote_peer) = {
                        let ps = slot_poll.peers.read().await;
                        (
                            ps.iter().any(|p| p.is_public_server),
                            ps.iter().any(|p| !p.is_self && !p.is_public_server),
                        )
                    };
                    if has_relay || has_remote_peer {
                        zero_connectivity_since = None;
                        net_change_grace_until = None;
                    } else {
                        let now_inst = std::time::Instant::now();
                        let zero_since = *zero_connectivity_since.get_or_insert(now_inst);
                        let should_net_recover = match net_change_grace_until {
                            Some(deadline) if now_inst >= deadline => {
                                net_change_grace_until = None;
                                true
                            }
                            _ => false,
                        };
                        let use_pub = slot_poll.last_req.read().await.use_public_relays != Some(false);
                        let failover_ready = last_failover_at
                            .is_none_or(|t| t.elapsed() >= Duration::from_secs(90));
                        let should_relay_failover = !should_net_recover
                            && use_pub
                            && zero_since.elapsed() >= Duration::from_secs(24)
                            && failover_ready;

                        if should_net_recover || should_relay_failover {
                            zero_connectivity_since = None;
                            if should_relay_failover {
                                last_failover_at = Some(std::time::Instant::now());
                                state_poll
                                    .append_log(
                                        "warn",
                                        "session",
                                        format!(
                                            "房间「{}」连续 24 秒未连上任何中继或成员，正在自动测速并切换可用节点...",
                                            slot_poll.label
                                        ),
                                    )
                                    .await;
                                let _ = state_poll.ping_all_relays().await;
                            } else {
                                state_poll
                                    .append_log(
                                        "info",
                                        "session",
                                        format!(
                                            "网络切换/唤醒后房间「{}」隧道失联，正在自动重建连接...",
                                            slot_poll.label
                                        ),
                                    )
                                    .await;
                            }
                            let req = slot_poll.last_req.read().await.clone();
                            let sid = slot_poll.session_id.clone();
                            let eph = slot_poll.is_ephemeral;
                            if let Ok(true) = state_poll
                                .auto_restart_crashed_slot(sid, my_gen, req, eph)
                                .await
                            {
                                break;
                            }
                        }
                    }
                }

                ticks = ticks.wrapping_add(1);
                // Fast-poll (800ms) during initial peer discovery (first 16s while no remote peer is visible)
                // so newly joined rooms surface members quickly, then settle to power-saving 2s polling.
                let fast_discovery = poller_started_at.elapsed() < Duration::from_secs(16)
                    && !slot_poll
                        .peers
                        .read()
                        .await
                        .iter()
                        .any(|p| !p.is_self && !p.is_public_server);
                let poll_delay = if fast_discovery {
                    Duration::from_millis(800)
                } else {
                    Duration::from_secs(2)
                };
                tokio::time::sleep(poll_delay).await;
            }
        });
        *slot.poller_task.lock().await = Some(poller);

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

    /// Apply fresh EasyTier peer list to a specific session slot.
    async fn apply_peers_update_for(
        self: &Arc<Self>,
        slot: &Arc<SessionSlot>,
        peers: Vec<PeerInfo>,
        allow_auto_reload: bool,
    ) -> bool {
        let (total_rx, total_tx) = slot.traffic_tracker.write().await.update(&peers);

        let remote_vips: Vec<Ipv4Addr> = peers
            .iter()
            .filter(|p| !p.is_self && !p.is_public_server)
            .filter_map(|p| p.virtual_ip.parse::<Ipv4Addr>().ok())
            .collect();
        *slot.peer_vips_shared.write().await = remote_vips;

        let pub_srv = peers
            .iter()
            .filter(|p| p.is_public_server)
            .min_by(|a, b| {
                a.latency_ms
                    .unwrap_or(9999.0)
                    .partial_cmp(&b.latency_ms.unwrap_or(9999.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

        let (my_vip, is_tun_mode) = {
            let s = slot.info.read().await;
            (s.virtual_ip.clone(), s.mode == NetworkMode::Tun)
        };

        let mut conflict_warning: Option<String> = peers
            .iter()
            .find(|p| {
                !p.is_self && !p.is_public_server && !my_vip.is_empty() && p.virtual_ip == my_vip
            })
            .map(|other| {
                format!(
                    "检测到虚拟 IP 冲突 ({my_vip})：你与成员「{}」分配了相同 IP（通常是因为双方均以「房主」身份启动了同名房）。请其中一方切换为「加入者」重连！",
                    other.hostname
                )
            });

        if conflict_warning.is_none() {
            let mut seen_remote: HashMap<&str, &str> = HashMap::new();
            for p in peers.iter().filter(|p| {
                !p.is_self && !p.is_public_server && !p.virtual_ip.is_empty()
            }) {
                if let Some(&first_name) = seen_remote.get(p.virtual_ip.as_str()) {
                    conflict_warning = Some(format!(
                        "检测到房间内虚拟 IP 冲突 ({})：成员「{}」与「{}」使用了相同 IP（可能同时以房主启动），请其中一方切换为「加入者」！",
                        p.virtual_ip, first_name, p.hostname
                    ));
                    break;
                }
                seen_remote.insert(p.virtual_ip.as_str(), p.hostname.as_str());
            }
        }

        let mut synced_host_vip: Option<String> = None;
        let mut session_changed = false;
        {
            let mut s = slot.info.write().await;
            let next_relay_name = pub_srv.map(|p| p.hostname.clone());
            let next_relay_rtt = pub_srv.and_then(|p| p.latency_ms);
            if s.connected_relay_name != next_relay_name
                || s.connected_relay_rtt_ms != next_relay_rtt
                || s.total_rx_bytes != total_rx
                || s.total_tx_bytes != total_tx
                || s.ip_conflict_warning != conflict_warning
            {
                session_changed = true;
            }
            s.connected_relay_name = next_relay_name;
            s.connected_relay_rtt_ms = next_relay_rtt;
            s.total_rx_bytes = total_rx;
            s.total_tx_bytes = total_tx;
            s.ip_conflict_warning = conflict_warning;
            let expected_host_visible = peers
                .iter()
                .any(|p| !p.is_self && !p.is_public_server && p.virtual_ip == s.host_virtual_ip);
            if expected_host_visible {
                slot.seen_expected_host.store(true, Ordering::SeqCst);
            }
            if allow_auto_reload
                && s.role == RoomRole::Client
                && !expected_host_visible
                && !slot.seen_expected_host.load(Ordering::SeqCst)
            {
                let dot1_remotes: Vec<&PeerInfo> = peers
                    .iter()
                    .filter(|p| {
                        !p.is_self
                            && !p.is_public_server
                            && p.virtual_ip.ends_with(".1")
                            && p.virtual_ip
                                .parse::<Ipv4Addr>()
                                .is_ok_and(|ip| ip.is_private())
                    })
                    .collect();
                if dot1_remotes.len() == 1 {
                    let next_vip = dot1_remotes[0].virtual_ip.clone();
                    if next_vip != s.host_virtual_ip {
                        s.host_virtual_ip = next_vip.clone();
                        synced_host_vip = Some(next_vip);
                        session_changed = true;
                    }
                }
            }
        }

        if let Some(ref next_vip) = synced_host_vip {
            slot.last_req.write().await.host_virtual_ip_override = Some(next_vip.clone());
            let is_civ6_owner =
                self.civ6_owner_session_id.read().await.as_deref() == Some(slot.session_id.as_str());
            if is_civ6_owner {
                let mut civ6 = self.civ6.lock().await;
                if civ6.is_enabled() {
                    civ6.set_target_host_ip(next_vip.clone());
                }
            }
            let need_tun_subnet_align = is_tun_mode
                && (my_vip.is_empty()
                    || parse_subnet_prefix(&my_vip) != parse_subnet_prefix(next_vip));
            if !is_tun_mode || need_tun_subnet_align {
                let state_reload = Arc::clone(self);
                let sid = slot.session_id.clone();
                let next_vip_owned = next_vip.clone();
                let only_notun = !need_tun_subnet_align;
                tokio::spawn(async move {
                    state_reload
                        .hot_reload_session_slot(
                            &sid,
                            &format!("自动同步房主避让网段 ({next_vip_owned})"),
                            only_notun,
                        )
                        .await;
                });
            }
        }

        // Automatic Client Virtual IP Collision Avoidance:
        // If an unpinned Client happens to hash to the same `.2..=249` IP as another member,
        // pick a free octet in the same `/24` and smoothly hot-reload instead of stranding the user.
        if allow_auto_reload
            && synced_host_vip.is_none()
            && !my_vip.is_empty()
            && !my_vip.ends_with(".1")
            && peers.iter().any(|p| !p.is_self && !p.is_public_server && p.virtual_ip == my_vip)
        {
            let (is_client, has_override) = {
                let info = slot.info.read().await;
                let lr = slot.last_req.read().await;
                (info.role == RoomRole::Client, lr.virtual_ip_override.is_some())
            };
            if is_client && !has_override {
                let (a, b, c) = parse_subnet_prefix(&my_vip);
                let used: std::collections::HashSet<String> = peers
                    .iter()
                    .filter(|p| !p.is_public_server && !p.virtual_ip.is_empty())
                    .map(|p| p.virtual_ip.clone())
                    .collect();
                let start_octet = 2 + (rand::random::<u8>() % 248);
                let picked = (0..248u16).find_map(|offset| {
                    let oct = 2 + (((start_octet as u16 - 2) + offset) % 248) as u8;
                    let cand = format!("{a}.{b}.{c}.{oct}");
                    (cand != my_vip && !used.contains(&cand)).then_some(cand)
                });
                if let Some(new_vip) = picked {
                    slot.last_req.write().await.virtual_ip_override = Some(new_vip.clone());
                    let state_reload = Arc::clone(self);
                    let sid = slot.session_id.clone();
                    tokio::spawn(async move {
                        state_reload
                            .hot_reload_session_slot(
                                &sid,
                                &format!("客户端虚拟 IP 冲突，自动避让至 {new_vip}"),
                                false,
                            )
                            .await;
                    });
                }
            }
        }

        // Automatic Direct-UDP Packet Loss Guard:
        // EasyTier defaults to hop-count routing (`cost = 1` P2P always beats `cost = 2` relay),
        // so when ISP QoS throttles direct UDP P2P (sustained >= 8% loss for ~10s) while a relay
        // node is online, automatically switch this session to reliable TCP relay (`disable_p2p` +
        // `disable_udp_hole_punching`). Triggered at most once per session; user can restore P2P anytime.
        if allow_auto_reload
            && !slot.auto_relay_fallback_triggered.load(Ordering::SeqCst)
        {
            let has_connected_relay = peers.iter().any(|p| p.is_public_server)
                || slot.info.read().await.connected_relay_name.is_some();
            let worst_lossy_udp_peer = peers
                .iter()
                .filter(|p| {
                    if p.is_self || p.is_public_server || !p.route_type.eq_ignore_ascii_case("p2p") {
                        return false;
                    }
                    let proto = p.tunnel_proto.to_ascii_lowercase();
                    let is_udp_family =
                        proto.contains("udp") || proto.contains("wg") || proto.contains("quic");
                    is_udp_family && p.loss_rate.is_some_and(|lr| lr >= 8.0)
                })
                .max_by(|a, b| {
                    a.loss_rate
                        .unwrap_or(0.0)
                        .partial_cmp(&b.loss_rate.unwrap_or(0.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            if has_connected_relay {
                if let Some(bad_peer) = worst_lossy_udp_peer {
                    let streak = slot
                        .udp_p2p_loss_streak
                        .fetch_add(1, Ordering::SeqCst)
                        .saturating_add(1);
                    if streak >= 5
                        && !slot
                            .auto_relay_fallback_triggered
                            .swap(true, Ordering::SeqCst)
                    {
                        let loss_pct = bad_peer.loss_rate.unwrap_or(8.0).round() as u32;
                        let peer_name = bad_peer.hostname.clone();
                        let reason = format!(
                            "检测到与「{peer_name}」UDP 直连持续高丢包 ({loss_pct}%)，已自动回退至稳定中继"
                        );
                        let state_fb = Arc::clone(self);
                        let sid = slot.session_id.clone();
                        tokio::spawn(async move {
                            if let Err(err) = state_fb
                                .set_session_force_relay(true, Some(&sid), Some(reason))
                                .await
                            {
                                state_fb
                                    .append_log(
                                        "warn",
                                        "session",
                                        format!("UDP 丢包自动切换稳定中继失败：{err}"),
                                    )
                                    .await;
                            }
                        });
                    }
                } else {
                    slot.udp_p2p_loss_streak.store(0, Ordering::SeqCst);
                }
            } else {
                slot.udp_p2p_loss_streak.store(0, Ordering::SeqCst);
            }
        }

        // Emit concise Chinese lifecycle logs ONLY when a remote player joins, leaves, or upgrades to P2P
        let (prev_players, peers_changed): (HashMap<String, (String, String, String)>, bool) = {
            let prev = slot.peers.read().await;
            let same_peers = prev.len() == peers.len()
                && prev.iter().zip(peers.iter()).all(|(a, b)| {
                    a.id == b.id
                        && a.hostname == b.hostname
                        && a.virtual_ip == b.virtual_ip
                        && a.route_type == b.route_type
                        && a.tunnel_proto == b.tunnel_proto
                        && a.latency_ms == b.latency_ms
                        && a.loss_rate == b.loss_rate
                        && a.rx_bytes == b.rx_bytes
                        && a.tx_bytes == b.tx_bytes
                        && a.nat_type == b.nat_type
                        && a.is_self == b.is_self
                        && a.is_public_server == b.is_public_server
                        && a.proxy_cidrs == b.proxy_cidrs
                });
            let map = prev
                .iter()
                .filter(|p| !p.is_self && !p.is_public_server && !p.virtual_ip.is_empty())
                .map(|p| {
                    (
                        format!("{}|{}", p.hostname.to_ascii_lowercase(), p.virtual_ip),
                        (p.hostname.clone(), p.virtual_ip.clone(), p.route_type.clone()),
                    )
                })
                .collect();
            (map, !same_peers)
        };
        let next_players: HashMap<String, &PeerInfo> = peers
            .iter()
            .filter(|p| !p.is_self && !p.is_public_server && !p.virtual_ip.is_empty())
            .map(|p| (format!("{}|{}", p.hostname.to_ascii_lowercase(), p.virtual_ip), p))
            .collect();

        let mut peer_events: Vec<(&'static str, String)> = Vec::new();
        for (key, p) in &next_players {
            let lat_desc = p
                .latency_ms
                .map(|ms| format!(" {:.0}ms", ms))
                .unwrap_or_default();
            match prev_players.get(key) {
                None => {
                    let route_label = if p.route_type == "p2p" {
                        format!("P2P 直连{lat_desc}")
                    } else {
                        format!("中继转发{lat_desc}")
                    };
                    peer_events.push((
                        "ok",
                        format!(
                            "成员「{}」({}) 已进入「{}」（{}）",
                            p.hostname, p.virtual_ip, slot.label, route_label
                        ),
                    ));
                }
                Some((_, _, prev_route)) if prev_route != "p2p" && p.route_type == "p2p" => {
                    peer_events.push((
                        "ok",
                        format!("与「{}」已升级为 P2P 直连{}", p.hostname, lat_desc),
                    ));
                }
                _ => {}
            }
        }
        for (key, (name, vip, _)) in &prev_players {
            if !next_players.contains_key(key) {
                peer_events.push((
                    "info",
                    format!("成员「{}」({}) 已离开「{}」", name, vip, slot.label),
                ));
            }
        }

        if peers_changed {
            // Recompute remote advertised private subnets / `/32` single devices for 1-click acceptance in Pro mode.
            let pro_mode = self.persisted.read().await.settings.pro_mode;
            let next_discovered = if pro_mode {
                let (accepted_list, local_vip) = {
                    let s = slot.info.read().await;
                    (s.accept_routes.clone(), s.virtual_ip.parse::<Ipv4Addr>().ok())
                };
                let mut seen_cidrs: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut found: Vec<DiscoveredRoute> = Vec::new();
                for p in peers.iter().filter(|p| !p.is_self && !p.is_public_server) {
                    for cidr in &p.proxy_cidrs {
                        if let Ok((net, prefix, norm)) =
                            crate::network::validate_private_cidr_or_host_ip(cidr, 12, 32)
                        {
                            if local_vip.is_some_and(|vip| {
                                crate::network::cidr_contains_ipv4(net, prefix, vip)
                            }) {
                                continue;
                            }
                            if seen_cidrs.insert(norm.clone()) {
                                let conflicts_local =
                                    crate::network::cidr_overlaps_local_physical_lan(&norm);
                                let accepted = accepted_list.contains(&norm);
                                found.push(DiscoveredRoute {
                                    cidr: norm,
                                    peer_hostname: p.hostname.clone(),
                                    peer_ip: p.virtual_ip.clone(),
                                    conflicts_local,
                                    accepted,
                                });
                            }
                        }
                    }
                }
                found
            } else {
                Vec::new()
            };
            {
                let mut info = slot.info.write().await;
                if info.discovered_routes != next_discovered {
                    info.discovered_routes = next_discovered;
                    session_changed = true;
                }
            }
            *slot.peers.write().await = peers;
        }
        let has_events = !peer_events.is_empty();
        for (lvl, msg) in peer_events {
            self.append_log(lvl, "room", msg).await;
        }
        session_changed || peers_changed || has_events
    }

    /// Start an ephemeral (temporary) quick Host room without cluttering Saved Rooms.
    pub async fn start_quick_ephemeral_host(
        self: &Arc<Self>,
        mode: Option<NetworkMode>,
        concurrent: bool,
    ) -> Result<(), String> {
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

        let _op_guard = self.session_op_lock.lock().await;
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
            },
            true,
            false,
            None,
        )
        .await
    }

    /// Manually bookmark the currently running (temporary) session into Saved Rooms.
    pub async fn save_current_session_as_room(
        &self,
        custom_label: Option<String>,
        session_id: Option<&str>,
    ) -> Result<RoomProfile, String> {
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
        let existing = {
            let cfg = self.persisted.read().await;
            cfg.rooms
                .iter()
                .find(|r| r.room_name == session.room_name)
                .map(|r| r.id.clone())
        };
        if let Some(existing_id) = existing {
            let cfg = self.persisted.read().await;
            let decrypted = self.store.decrypt_rooms(&cfg.rooms);
            if let Some(found) = decrypted.into_iter().find(|r| r.id == existing_id) {
                return Ok(found);
            }
        }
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
        let (saved_presets, saved_peers, saved_bports, saved_use_public) = {
            let lr = slot.last_req.read().await;
            (
                lr.game_presets.clone(),
                lr.peer_uris.clone(),
                lr.broadcast_ports.clone(),
                lr.use_public_relays.unwrap_or(true),
            )
        };
        let is_civ6_owner =
            self.civ6_owner_session_id.read().await.as_deref() == Some(slot.session_id.as_str());
        let civ6_addon_active = is_civ6_owner && self.civ6.lock().await.is_enabled();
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
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await?;
        // Migrate any custom ephemeral port forwards onto the newly saved room.
        let custom_ephemeral: Vec<PortForwardRule> = slot
            .ephemeral_port_forwards
            .read()
            .await
            .iter()
            .filter(|r| r.preset_id.is_none())
            .cloned()
            .collect();
        if !custom_ephemeral.is_empty() {
            let cfg_clone = {
                let mut cfg = self.persisted.write().await;
                for mut rule in custom_ephemeral {
                    rule.room_id = Some(saved.id.clone());
                    cfg.port_forwards.push(rule);
                }
                cfg.clone()
            };
            let _ = self.save_config_snapshot(cfg_clone).await;
            self.broadcast_snapshot().await;
        }
        self.append_log(
            "ok",
            "room",
            format!("已将当前临时房间保存为常用房间「{}」", saved.label),
        )
        .await;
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

        if let Some(ref rid) = slot.room_id {
            let cfg_clone = {
                let mut cfg = self.persisted.write().await;
                if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                    room.role = RoomRole::Client;
                    room.updated_at = Utc::now();
                }
                cfg.clone()
            };
            let _ = self.save_config_snapshot(cfg_clone).await;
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
        self.start_session_locked(req, slot.is_ephemeral, false, Some(slot.session_id.clone()))
            .await
    }

    /// Stop the focused session (single-session backwards-compatible entry point).
    pub async fn stop_session(&self) {
        self.stop_session_by_id(None, false).await;
    }

    /// Stop all active sessions cleanly (used on daemon shutdown, tray disconnect-all, Android stop).
    pub async fn stop_all_sessions(&self) {
        self.stop_session_by_id(None, true).await;
    }

    /// Stop either a specific session (`session_id`), the focused session (`None, false`), or all sessions (`stop_all = true`).
    pub async fn stop_session_by_id(&self, session_id: Option<&str>, stop_all: bool) {
        let _op_guard = self.session_op_lock.lock().await;
        *self.last_error_session.write().await = None;
        if stop_all {
            self.stop_all_sessions_locked(true).await;
        } else if let Some(slot) = self.find_slot(session_id).await {
            self.stop_single_slot_locked(&slot.session_id, true, true, true)
                .await;
        } else {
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
        // Clean up legacy unscoped rule as well when 0 sessions remain
        if let Ok(_fw_guard) =
            tokio::time::timeout(Duration::from_secs(2), self.firewall_op_lock.lock()).await
        {
            cleanup_windows_virtual_lan_firewall_rule_for(None).await;
        }
        if emit_log_and_snapshot && had_any {
            self.append_log("info", "session", "已断开所有联机并清理后台进程")
                .await;
            self.broadcast_snapshot().await;
        }
    }

    async fn stop_single_slot_locked(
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
        if let Some(mut r) = slot.runner.lock().await.take() {
            r.stop().await;
        }

        // Remove this slot's scoped firewall rule if no other active TUN slot shares the same subnet
        if let Some(cidr) = slot.fw_subnet_cidr.write().await.take() {
            let still_used = self.any_active_tun_uses_subnet(&cidr, None).await;
            if !still_used {
                if let Ok(_fw_guard) =
                    tokio::time::timeout(Duration::from_secs(2), self.firewall_op_lock.lock()).await
                {
                    if !self.any_active_tun_uses_subnet(&cidr, None).await {
                        cleanup_windows_virtual_lan_firewall_rule_for(Some(&cidr)).await;
                    }
                } else {
                    // Fallback: another firewall op is currently running; schedule deferred cleanup so no rule leaks
                    let cidr_bg = cidr.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        cleanup_windows_virtual_lan_firewall_rule_for(Some(&cidr_bg)).await;
                    });
                }
            }
        }

        let is_civ6_owner = self.civ6_owner_session_id.read().await.as_deref() == Some(session_id);
        if is_civ6_owner {
            self.civ6.lock().await.disable();
            *self.civ6_owner_session_id.write().await = None;
            // Hand off Civ VI adapter cleanly to another connected room that enabled it (skip during in-place slot reload)
            let remaining = if allow_handoff {
                self.sessions.read().await.clone()
            } else {
                Vec::new()
            };
            for cand in remaining {
                let wants_civ6 = cand.last_req.read().await.civ6_addon;
                let (is_conn, mode, role, vip, host_vip, notun_port) = {
                    let s = cand.info.read().await;
                    (
                        s.status == SessionStatus::Connected,
                        s.mode,
                        s.role,
                        s.virtual_ip.clone(),
                        s.host_virtual_ip.clone(),
                        *cand.civ6_notun_tunnel_port.read().await,
                    )
                };
                if wants_civ6 && is_conn {
                    let ok = {
                        let mut civ6 = self.civ6.lock().await;
                        civ6.set_target_host_ip(host_vip.clone());
                        civ6.enable(mode, role, &vip, &host_vip, notun_port)
                            .await
                            .is_ok()
                    };
                    if ok {
                        *self.civ6_owner_session_id.write().await = Some(cand.session_id.clone());
                        cand.info.write().await.civ6_addon = true;
                        break;
                    }
                }
            }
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
                    let (is_conn_tun, vip_str, host_vip_str) = {
                        let s = cand.info.read().await;
                        (
                            s.status == SessionStatus::Connected && s.mode == NetworkMode::Tun,
                            s.virtual_ip.clone(),
                            s.host_virtual_ip.clone(),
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
                        let mut handoff_ports = crate::config::sanitize_broadcast_ports(
                            &custom_ports,
                            self.listen_port,
                        );
                        if handoff_ports.is_empty() {
                            handoff_ports = crate::lan_broadcast::DEFAULT_BROADCAST_PORTS.to_vec();
                        }
                        let mut guard = self.broadcast_relay.lock().await;
                        if let Ok(relay) = LanBroadcastRelay::start(
                            handoff_ports,
                            cand.peer_vips_shared.clone(),
                            local_v4,
                            pfx,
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
        let target_slot = self.find_slot(session_id).await;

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
            let cfg_clone = {
                let mut cfg = self.persisted.write().await;
                cfg.settings.preferred_mode = mode;
                if let Some(ref rid) = slot.room_id {
                    if let Some(room) = cfg.rooms.iter_mut().find(|r| &r.id == rid) {
                        room.mode = mode;
                        room.updated_at = Utc::now();
                    }
                }
                cfg.clone()
            };
            let _ = self.save_config_snapshot(cfg_clone).await;
            self.broadcast_snapshot().await;
            Ok(true)
        } else {
            let cfg_clone = {
                let mut cfg = self.persisted.write().await;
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
                cfg.clone()
            };
            self.save_config_snapshot(cfg_clone).await?;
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
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            let target_slot = self
                .find_slot(session_id)
                .await
                .ok_or_else(|| "当前没有正在运行的联机房间".to_string())?;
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

    fn auto_restart_crashed_slot<'a>(
        self: &'a Arc<Self>,
        session_id: String,
        expected_gen: u64,
        req: StartSessionRequest,
        is_ephemeral: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool, String>> + Send + 'a>> {
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            let still_same = !self.is_shutting_down()
                && self
                    .sessions
                    .read()
                    .await
                    .iter()
                    .any(|s| s.session_id == session_id && s.gen == expected_gen);
            if !still_same {
                return Ok(false);
            }
            self.start_session_locked(req, is_ephemeral, false, Some(session_id))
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
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            let Some(slot) = self.find_slot(Some(session_id)).await else {
                return;
            };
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
            return Err("该房间当前为免权限端口隧道模式，无法使用虚拟局域网通知".into());
        }
        let local_vip: Ipv4Addr = local_vip_str
            .parse()
            .map_err(|_| "本机虚拟 IP 尚未就绪".to_string())?;
        if target_ip == local_vip {
            return Err("不能戳自己".into());
        }

        // Verify target IP is currently a live non-self peer in this room
        let target_name = {
            let peers = slot.peers.read().await;
            peers
                .iter()
                .find(|p| !p.is_self && p.virtual_ip == target_ip.to_string())
                .map(|p| {
                    if p.hostname.trim().is_empty() {
                        p.virtual_ip.clone()
                    } else {
                        p.hostname.clone()
                    }
                })
        }
        .ok_or_else(|| "对方当前不在此房间在线列表中".to_string())?;

        // Enforce per-target outgoing cooldown to prevent spam
        {
            let now = std::time::Instant::now();
            let mut cds = self.poke_cooldowns.lock().await;
            let key = (slot.session_id.clone(), target_ip);
            if let Some(&prev) = cds.get(&key) {
                if now.duration_since(prev) < OUTGOING_PER_TARGET_COOLDOWN {
                    let remain = (OUTGOING_PER_TARGET_COOLDOWN - now.duration_since(prev))
                        .as_secs()
                        .max(1);
                    return Err(format!("操作太频繁，请 {remain} 秒后再试"));
                }
            }
            if cds.len() >= 128 {
                cds.retain(|_, t| now.duration_since(*t) < std::time::Duration::from_secs(60));
            }
            cds.insert(key, now);
        }

        let secret = slot
            .room_secret
            .read()
            .await
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "当前房间凭证不可用".to_string())?;

        send_poke_udp(local_vip, target_ip, &room_name, &secret, &my_nick).await?;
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

        if relay_ip != local_vip {
            if mode != NetworkMode::Tun {
                return Err("远程代发 WoL 需要本机使用虚拟局域网 (TUN) 模式".into());
            }
            let peer_online = {
                let peers = slot.peers.read().await;
                peers
                    .iter()
                    .any(|p| !p.is_self && p.virtual_ip == relay_ip.to_string())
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
        let (local_vip, room_id, is_connected, session_mode) = {
            let info = slot.info.read().await;
            (
                info.virtual_ip.parse::<Ipv4Addr>().ok(),
                slot.room_id.clone(),
                info.status == SessionStatus::Connected,
                info.mode,
            )
        };
        if req.accept {
            if session_mode == NetworkMode::NoTun {
                return Err(
                    "免权限/免 VPN 模式没有虚拟网卡，无法放行远端网段，请先切换到 TUN 模式".into(),
                );
            }
            let advertised = {
                let peers = slot.peers.read().await;
                peers
                    .iter()
                    .filter(|p| !p.is_self && !p.is_public_server)
                    .any(|p| p.proxy_cidrs.iter().any(|c| c == &norm_cidr))
            };
            if !advertised {
                return Err(format!(
                    "远端在线成员当前未广播网段 `{norm_cidr}`，请在房间编辑中手动配置或等待分享端上线"
                ));
            }
            if local_vip.is_some_and(|vip| crate::network::cidr_contains_ipv4(net, prefix, vip)) {
                return Err(format!(
                    "远端网段 `{norm_cidr}` 与本房间虚拟网段冲突，无法放行"
                ));
            }
            if crate::network::cidr_overlaps_local_physical_lan(&norm_cidr) {
                return Err(format!(
                    "远端网段 `{norm_cidr}` 与你本机物理局域网冲突，为防止本地断网已拒绝放行（请让分享端配置防冲突映射网段）"
                ));
            }
        }

        let (updated_routes, reload_req) = {
            let mut lr = slot.last_req.write().await;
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
            (lr.accept_routes.clone(), lr.clone())
        };

        if let Some(rid) = room_id {
            let cfg_clone = {
                let mut cfg = self.persisted.write().await;
                if let Some(room) = cfg.rooms.iter_mut().find(|r| r.id == rid) {
                    room.accept_routes = updated_routes.clone();
                    room.updated_at = Utc::now();
                }
                cfg.clone()
            };
            let _ = self.save_config_snapshot(cfg_clone).await;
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
                self.append_log("warn", "session", format!("热重载失败: {e}"))
                    .await;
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
