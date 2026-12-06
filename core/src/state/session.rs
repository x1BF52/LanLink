use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::mpsc;

use crate::config::{
    generate_random_room_credentials, normalize_easytier_uri, PersistedConfig,
};
use crate::easytier::{
    assign_virtual_ip, discover_easytier_binaries, parse_subnet_prefix, pick_free_local_udp_port,
    query_peers_json_from, EasyTierRunner, HOST_DEFAULT_VIP,
};
#[cfg(not(target_os = "android"))]
use crate::lan_broadcast::LanBroadcastRelay;
use crate::models::{
    ActiveSessionInfo, NetworkMode, PeerInfo, RelayNode, RoomProfile, RoomProfileInput, RoomRole,
    SessionStatus, StartSessionRequest,
};
use crate::network::{
    cleanup_windows_virtual_lan_firewall_rule, detect_occupied_ipv4_networks,
    pick_non_conflicting_host_vip_cidr,
};
#[cfg(windows)]
use crate::network::{
    fix_windows_firewall_for_lanlink, is_elevated_admin, set_lanlink_adapter_metric_win32,
};

use super::AppState;

/// Collect enabled custom relays plus up to 4 fastest reachable/untested public relays.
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
        for r in pub_relays.into_iter().take(4) {
            if !relay_uris.contains(&r.uri) {
                relay_uris.push(r.uri.clone());
            }
        }
    }
    relay_uris
}

impl AppState {
    pub async fn start_active_room(self: &Arc<Self>, room_id: Option<&str>) -> Result<(), String> {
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
                game_presets: stored.game_presets.clone(),
                host_virtual_ip: stored.host_virtual_ip.clone(),
                updated_at: stored.updated_at,
            };

            // EasyTier natively connects to multiple [[peer]] nodes simultaneously for failover & best-route selection.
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
                virtual_ip_override: None,
                host_virtual_ip_override: profile.host_virtual_ip,
            },
            false,
            profile.civ6_addon,
        )
        .await
    }

    pub async fn start_session(self: &Arc<Self>, req: StartSessionRequest) -> Result<(), String> {
        let _op_guard = self.session_op_lock.lock().await;
        let has_saved = {
            let cfg = self.persisted.read().await;
            cfg.rooms.iter().any(|r| r.room_name == req.room_name.trim())
        };
        self.start_session_locked(req, !has_saved, false).await
    }

    async fn start_session_locked(
        self: &Arc<Self>,
        req: StartSessionRequest,
        is_ephemeral: bool,
        force_civ6_addon: bool,
    ) -> Result<(), String> {
        if req.room_name.trim().is_empty() {
            return Err("房间名称不能为空".into());
        }
        if req.room_secret.trim().is_empty() {
            return Err("房间密码不能为空（EasyTier 将使用密码进行端到端加密）".into());
        }
        if req.room_name.chars().any(char::is_control)
            || req.room_secret.chars().any(char::is_control)
        {
            return Err("房间名称或密码不能包含控制字符或换行符".into());
        }

        // Preserve active add-ons across restarts / mode switches / hot-reloads
        let was_civ6_enabled = self.civ6.lock().await.is_enabled() || force_civ6_addon;
        #[allow(unused_variables)]
        let was_broadcast_ports: Option<Vec<u16>> = {
            let guard = self.broadcast_relay.lock().await;
            guard.as_ref().map(|r| r.ports.clone())
        };

        // Always perform serialized teardown if any previous runner/poller/session was active
        let had_active = self.runner.lock().await.is_some()
            || self.poller_task.lock().await.is_some()
            || self.session.read().await.status != SessionStatus::Disconnected;
        if had_active {
            self.stop_session_locked().await;
        }

        let my_gen = self.session_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.session_is_ephemeral
            .store(is_ephemeral, Ordering::SeqCst);
        self.traffic_tracker.write().await.reset();

        let (nickname, machine_salt, fallback_relays) = {
            let cfg = self.persisted.read().await;
            let nick = if req.nickname.trim().is_empty() {
                cfg.settings.nickname.clone()
            } else {
                req.nickname.trim().to_string()
            };
            let rels = if req.peer_uris.is_empty() {
                collect_default_relay_uris(&cfg, true)
            } else {
                Vec::new()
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

        let seed = format!(
            "{}:{}",
            self.store.data_dir().to_string_lossy(),
            machine_salt
        );
        let (host_virtual_ip, subnet_avoided_conflict) = if req.role == RoomRole::Host {
            let occupied = detect_occupied_ipv4_networks();
            pick_non_conflicting_host_vip_cidr(req.host_virtual_ip_override.as_deref(), &occupied)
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
        if subnet_avoided_conflict {
            self.append_log(
                "ok",
                "session",
                format!(
                    "检测到默认 10.144.144.0/24 网段已被占用，已自动避让并切换为 {}.{}.{}.0/24（房主 IP: {}）",
                    subnet_prefix.0, subnet_prefix.1, subnet_prefix.2, host_virtual_ip
                ),
            )
            .await;
        }

        let civ6_enabled = was_civ6_enabled;
        let civ6_tunnel_port =
            if req.mode == NetworkMode::NoTun && req.role == RoomRole::Client && civ6_enabled {
                let p = pick_free_local_udp_port();
                *self.civ6_notun_tunnel_port.write().await = Some(p);
                Some(p)
            } else {
                *self.civ6_notun_tunnel_port.write().await = None;
                None
            };

        {
            let mut s = self.session.write().await;
            *s = ActiveSessionInfo {
                status: SessionStatus::Starting,
                role: req.role,
                mode: req.mode,
                nickname: nickname.clone(),
                room_name: req.room_name.trim().to_string(),
                virtual_ip: virtual_ip.clone(),
                host_virtual_ip: host_virtual_ip.clone(),
                peer_uris: normalized_peers.clone(),
                enable_kcp: req.enable_kcp,
                started_at: Some(Utc::now()),
                error_message: None,
                connected_relay_name: None,
                connected_relay_rtt_ms: None,
                total_rx_bytes: 0,
                total_tx_bytes: 0,
                subnet_avoided_conflict,
                config_dirty_reason: None,
                ip_conflict_warning: None,
            };
        }
        *self.active_room_secret.write().await = Some(req.room_secret.clone());

        let normalized_req = StartSessionRequest {
            nickname: nickname.clone(),
            room_name: req.room_name.trim().to_string(),
            peer_uris: normalized_peers,
            ..req
        };
        *self.last_session_req.write().await = Some(normalized_req.clone());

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
        let port_forwards = self.persisted.read().await.port_forwards.clone();

        let (log_tx, mut log_rx) = mpsc::unbounded_channel::<(String, String)>();
        let state_for_logs = Arc::clone(self);
        tokio::spawn(async move {
            while let Some((level, line)) = log_rx.recv().await {
                state_for_logs.append_log(&level, "easytier", line).await;
            }
        });

        let mut runner = match EasyTierRunner::spawn(
            &bins,
            self.store.data_dir(),
            &normalized_req,
            virtual_ip.clone(),
            &host_virtual_ip,
            &port_forwards,
            civ6_tunnel_port,
            log_tx,
        )
        .await
        {
            Ok(r) => r,
            Err(err) => {
                {
                    let mut s = self.session.write().await;
                    s.status = SessionStatus::Error;
                    s.error_message = Some(err.clone());
                }
                self.append_log("error", "session", &err).await;
                self.broadcast_snapshot().await;
                return Err(err);
            }
        };

        // Startup verification: wait up to 3.5s checking that easytier-core stays alive
        // and its RPC portal responds before flipping UI to Connected.
        let mut initial_peers: Option<Vec<PeerInfo>> = None;
        let mut rpc_ever_ready = false;
        for _ in 0..14 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if self.is_shutting_down() {
                runner.stop().await;
                return Err("核心引擎正在退出，已中止启动".to_string());
            }
            if let Some(exit_err) = runner.try_check_exited() {
                runner.stop().await;
                let friendly = if normalized_req.mode == NetworkMode::Tun
                    && !self.diagnostics.read().await.is_elevated_admin
                    && !exit_err.contains("0xc0000135")
                {
                    format!("{exit_err}（虚拟局域网 TUN 模式需要授权，可在联机页打开 TUN 开关完成授权或改用免权限模式）")
                } else {
                    exit_err
                };
                {
                    let mut s = self.session.write().await;
                    s.status = SessionStatus::Error;
                    s.error_message = Some(friendly.clone());
                }
                self.append_log("error", "easytier", &friendly).await;
                self.broadcast_snapshot().await;
                return Err(friendly);
            }
            // Fast readiness probe: TCP RPC connect on desktop, in-memory FFI state on Android.
            let rpc_ready = runner.probe_ready().await;
            if !rpc_ready {
                continue;
            }
            rpc_ever_ready = true;
            if let Some(p) = runner.query_peers_json().await {
                initial_peers = Some(p);
                break;
            }
        }

        if !rpc_ever_ready {
            runner.stop().await;
            let err_msg = if cfg!(target_os = "android") {
                "EasyTier 引擎在 3.5 秒内未就绪，请检查网络或重试。".to_string()
            } else {
                "EasyTier 内核 RPC 接口在 3.5 秒内未就绪（可能被安全软件拦截或端口异常），请重试。"
                    .to_string()
            };
            {
                let mut s = self.session.write().await;
                s.status = SessionStatus::Error;
                s.error_message = Some(err_msg.clone());
            }
            self.append_log("error", "easytier", &err_msg).await;
            self.broadcast_snapshot().await;
            return Err(err_msg);
        }

        let rpc_port = runner.rpc_port;
        *self.runner.lock().await = Some(runner);
        self.seen_expected_host.store(false, Ordering::SeqCst);

        {
            let mut s = self.session.write().await;
            s.status = SessionStatus::Connected;
        }
        if let Some(peers) = initial_peers {
            self.apply_peers_update(peers, false).await;
        }
        self.append_log(
            "ok",
            "session",
            format!(
                "房间 `{}` 已就绪（虚拟 IP: {}，模式: {:?}，节点数: {}，RPC: 127.0.0.1:{}）",
                normalized_req.room_name,
                virtual_ip,
                normalized_req.mode,
                normalized_req.peer_uris.len(),
                rpc_port
            ),
        )
        .await;

        if civ6_enabled {
            let mut civ6 = self.civ6.lock().await;
            if let Err(e) = civ6
                .enable(
                    normalized_req.mode,
                    normalized_req.role,
                    &virtual_ip,
                    &host_virtual_ip,
                    civ6_tunnel_port,
                )
                .await
            {
                self.append_log("warn", "civ6", format!("文明6插件自动启动失败: {e}"))
                    .await;
            }
        }

        #[cfg(not(target_os = "android"))]
        if normalized_req.mode == NetworkMode::Tun {
            let (broadcast_pref_enabled, preset_broadcast_ports) = {
                let cfg = self.persisted.read().await;
                let enabled_preset_ids: std::collections::HashSet<&str> = cfg
                    .port_forwards
                    .iter()
                    .filter(|r| r.enabled)
                    .filter_map(|r| r.preset_id.as_deref())
                    .collect();
                let mut extra = Vec::new();
                for p in self.all_game_presets() {
                    if enabled_preset_ids.contains(p.id.as_str()) {
                        if let Some(bp) = p.broadcast_port {
                            if bp != 0 && !extra.contains(&bp) {
                                extra.push(bp);
                            }
                        }
                    }
                }
                (cfg.settings.broadcast_relay_enabled, extra)
            };
            let desired_ports = {
                let mut ports = match was_broadcast_ports {
                    Some(prev) => prev,
                    None if broadcast_pref_enabled => {
                        crate::lan_broadcast::DEFAULT_BROADCAST_PORTS.to_vec()
                    }
                    None => Vec::new(),
                };
                for bp in preset_broadcast_ports {
                    if !ports.contains(&bp) {
                        ports.push(bp);
                    }
                }
                (!ports.is_empty()).then_some(ports)
            };
            if let Some(ports) = desired_ports {
                let local_v4 = virtual_ip
                    .parse::<Ipv4Addr>()
                    .unwrap_or(Ipv4Addr::new(subnet_prefix.0, subnet_prefix.1, subnet_prefix.2, 1));
                match LanBroadcastRelay::start(
                    ports,
                    self.peer_vips_shared.clone(),
                    local_v4,
                    subnet_prefix,
                ) {
                    Ok(relay) => {
                        *self.broadcast_relay.lock().await = Some(relay);
                    }
                    Err(e) => {
                        self.append_log("warn", "broadcast", format!("广播转发自动启动跳过: {e}"))
                            .await;
                    }
                }
            }
        }

        // Best-effort automatic Windows Firewall private-profile + virtual subnet setup for TUN mode
        #[cfg(windows)]
        if normalized_req.mode == NetworkMode::Tun && is_elevated_admin() {
            // Fast-poll Win32 native InterfaceMetric = 200 (<1ms per attempt, lock-free) as soon as
            // EasyTier creates the Wintun adapter so it never briefly holds Metric 5.
            let state_metric = Arc::clone(self);
            tokio::spawn(async move {
                for delay_ms in [0u64, 150, 250, 350, 450] {
                    if delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                    if state_metric.session_gen.load(Ordering::SeqCst) != my_gen {
                        break;
                    }
                    if set_lanlink_adapter_metric_win32(200) {
                        break;
                    }
                }
            });
            let core_bin = bins.core_path.clone();
            let subnet_cidr = format!("{}.{}.{}.0/24", subnet_prefix.0, subnet_prefix.1, subnet_prefix.2);
            let state_fw = Arc::clone(self);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1200)).await;
                let _fw_guard = state_fw.firewall_op_lock.lock().await;
                if state_fw.session_gen.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                let fw_res =
                    fix_windows_firewall_for_lanlink(core_bin.as_deref(), Some(&subnet_cidr)).await;
                if fw_res.is_ok() {
                    state_fw
                        .virtual_lan_fw_rule_added
                        .store(true, Ordering::SeqCst);
                }
                if state_fw.session_gen.load(Ordering::SeqCst) != my_gen {
                    // Session stopped while firewall setup was running: always clean up immediately.
                    cleanup_windows_virtual_lan_firewall_rule().await;
                    state_fw
                        .virtual_lan_fw_rule_added
                        .store(false, Ordering::SeqCst);
                    return;
                }
                if let Ok(msg) = fw_res {
                    state_fw.append_log("info", "firewall", msg).await;
                }
            });
        }

        // Background RPC peer poller (every 1.5s) — NEVER holds `runner` Mutex across `easytier-cli` await!
        let state_poll = Arc::clone(self);
        let handle = tokio::spawn(async move {
            let mut consecutive_cli_failures: u32 = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                if state_poll.session_gen.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let check_res = {
                    let mut guard = state_poll.runner.lock().await;
                    let Some(ref mut r) = *guard else {
                        break;
                    };
                    if let Some(exit_err) = r.try_check_exited() {
                        Err(exit_err)
                    } else {
                        Ok(r.rpc_target())
                    }
                };

                if state_poll.session_gen.load(Ordering::SeqCst) != my_gen {
                    break;
                }

                match check_res {
                    Err(err) => {
                        let dead_runner = {
                            let mut guard = state_poll.runner.lock().await;
                            // Atomically advance session_gen under runner lock so any pending
                            // background firewall task (`state_fw`) immediately aborts instead of
                            // re-adding firewall rules after a crash!
                            if state_poll
                                .session_gen
                                .compare_exchange(
                                    my_gen,
                                    my_gen.wrapping_add(1),
                                    Ordering::SeqCst,
                                    Ordering::SeqCst,
                                )
                                .is_err()
                            {
                                break;
                            }
                            guard.take()
                        };
                        let crashed_gen = my_gen.wrapping_add(1);
                        if let Some(mut r) = dead_runner {
                            r.stop().await;
                        }
                        if state_poll.session_gen.load(Ordering::SeqCst) != crashed_gen {
                            break;
                        }
                        state_poll.civ6.lock().await.disable();
                        if let Some(mut relay) = state_poll.broadcast_relay.lock().await.take() {
                            relay.stop();
                        }
                        let was_tun = state_poll.session.read().await.mode == NetworkMode::Tun;
                        if was_tun {
                            if let Ok(_fw_guard) = tokio::time::timeout(
                                Duration::from_secs(2),
                                state_poll.firewall_op_lock.lock(),
                            )
                            .await
                            {
                                if state_poll.session_gen.load(Ordering::SeqCst) == crashed_gen {
                                    cleanup_windows_virtual_lan_firewall_rule().await;
                                }
                            }
                        }
                        *state_poll.peers.write().await = Vec::new();
                        *state_poll.peer_vips_shared.write().await = Vec::new();
                        {
                            let mut s = state_poll.session.write().await;
                            s.status = SessionStatus::Error;
                            s.error_message = Some(err.clone());
                            s.ip_conflict_warning = None;
                        }
                        state_poll.append_log("error", "easytier", err).await;
                        state_poll.broadcast_snapshot().await;
                        break;
                    }
                    Ok(rpc_target) => {
                        if let Some(peers) = query_peers_json_from(&rpc_target).await {
                            if state_poll.session_gen.load(Ordering::SeqCst) != my_gen {
                                break;
                            }
                            consecutive_cli_failures = 0;
                            let changed = state_poll.apply_peers_update(peers, true).await;
                            if changed {
                                state_poll.broadcast_snapshot().await;
                            }
                        } else {
                            consecutive_cli_failures = consecutive_cli_failures.saturating_add(1);
                            if consecutive_cli_failures == 3 {
                                let mut s = state_poll.session.write().await;
                                if s.ip_conflict_warning.take().is_some() {
                                    drop(s);
                                    state_poll.broadcast_snapshot().await;
                                }
                            }
                        }
                    }
                }
            }
        });
        if let Some(old_handle) = self.poller_task.lock().await.replace(handle) {
            old_handle.abort();
        }

        self.broadcast_snapshot().await;
        Ok(())
    }

    async fn apply_peers_update(
        self: &Arc<Self>,
        peers: Vec<PeerInfo>,
        allow_auto_reload: bool,
    ) -> bool {
        let (is_tun_mode, my_vip) = {
            let s = self.session.read().await;
            (s.mode == NetworkMode::Tun, s.virtual_ip.clone())
        };

        let vips: Vec<Ipv4Addr> = if is_tun_mode {
            peers
                .iter()
                .filter(|p| !p.is_self && !p.is_public_server)
                .filter_map(|p| p.virtual_ip.parse::<Ipv4Addr>().ok())
                .collect()
        } else {
            Vec::new()
        };
        *self.peer_vips_shared.write().await = vips;

        let pub_srv = peers.iter().find(|p| p.is_public_server);
        let (total_rx, total_tx) = self.traffic_tracker.write().await.update(&peers);

        // Detect virtual IP collisions:
        // 1. A remote peer collides with our own virtual_ip (most common: dual hosts on .1)
        // 2. Any two distinct remote peers share the same non-empty virtual_ip
        let mut conflict_warning = peers
            .iter()
            .find(|p| {
                !p.is_self && !p.is_public_server && !my_vip.is_empty() && p.virtual_ip == my_vip
            })
            .map(|other| {
                format!(
                    "检测到虚拟 IP 冲突 ({my_vip})：你与队友「{}」分配了相同 IP（通常是因为双方均以「房主」身份启动了同名房）。请其中一方切换为「加入者」重连！",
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
                        "检测到房间内虚拟 IP 冲突 ({})：队友「{}」与「{}」使用了相同 IP（可能同时以房主启动），请其中一方切换为「加入者」！",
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
            let mut s = self.session.write().await;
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
                self.seen_expected_host.store(true, Ordering::SeqCst);
            }
            // If Client joined an offline-generated invite whose Host later shifted subnet (e.g. .1 on another /24),
            // auto-sync `host_virtual_ip` ONLY if the expected host has NEVER been seen in this session
            // (so a transient drop of the real Host can never hijack traffic to another `.1` peer).
            if allow_auto_reload
                && s.role == RoomRole::Client
                && !expected_host_visible
                && !self.seen_expected_host.load(Ordering::SeqCst)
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
                    s.host_virtual_ip = next_vip.clone();
                    synced_host_vip = Some(next_vip);
                    session_changed = true;
                }
            }
        }
        if let Some(next_vip) = synced_host_vip {
            if let Some(ref mut req) = *self.last_session_req.write().await {
                req.host_virtual_ip_override = Some(next_vip.clone());
            }
            {
                let mut civ6 = self.civ6.lock().await;
                if civ6.is_enabled() {
                    civ6.set_target_host_ip(next_vip.clone());
                }
            }
            let need_tun_subnet_align = is_tun_mode
                && (my_vip.is_empty()
                    || parse_subnet_prefix(&my_vip) != parse_subnet_prefix(&next_vip));
            if !is_tun_mode || need_tun_subnet_align {
                let state_reload = Arc::clone(self);
                let only_notun = !need_tun_subnet_align;
                tokio::spawn(async move {
                    state_reload
                        .hot_reload_session_internal(
                            &format!("自动同步房主避让网段 ({next_vip})"),
                            only_notun,
                        )
                        .await;
                });
            }
        }
        // Emit concise Chinese lifecycle logs ONLY when a remote player joins, leaves, or upgrades to P2P
        let (prev_players, peers_changed): (HashMap<String, (String, String, String)>, bool) = {
            let prev = self.peers.read().await;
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
                        format!("成员「{}」({}) 已进入房间（{}）", p.hostname, p.virtual_ip, route_label),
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
                peer_events.push(("info", format!("成员「{}」({}) 已离开房间", name, vip)));
            }
        }

        if peers_changed {
            *self.peers.write().await = peers;
        }
        let has_events = !peer_events.is_empty();
        for (lvl, msg) in peer_events {
            self.append_log(lvl, "room", msg).await;
        }
        session_changed || peers_changed || has_events
    }

    /// Start an ephemeral (temporary) quick Host room without cluttering Saved Rooms.
    /// Users can optionally save it later via `save_current_session_as_room`.
    pub async fn start_quick_ephemeral_host(
        self: &Arc<Self>,
        mode: Option<NetworkMode>,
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
        let _op_guard = self.session_op_lock.lock().await;
        self.start_session_locked(
            StartSessionRequest {
                role: RoomRole::Host,
                nickname,
                room_name,
                room_secret,
                mode: preferred_mode,
                peer_uris,
                enable_kcp,
                virtual_ip_override: None,
                host_virtual_ip_override: None,
            },
            true,
            false,
        )
        .await
    }

    /// Manually bookmark the currently running (temporary) session into Saved Rooms.
    pub async fn save_current_session_as_room(
        &self,
        custom_label: Option<String>,
    ) -> Result<RoomProfile, String> {
        let session = self.session.read().await.clone();
        if !matches!(
            session.status,
            SessionStatus::Connected | SessionStatus::Starting
        ) || session.room_name.trim().is_empty()
        {
            return Err("当前没有正在运行的联机房间".into());
        }
        let secret = self
            .active_room_secret
            .read()
            .await
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "无法读取当前房间密码，请重新加入后再保存".to_string())?;

        // Check if already saved with same room_name
        {
            let cfg = self.persisted.read().await;
            if let Some(existing) = cfg.rooms.iter().find(|r| r.room_name == session.room_name) {
                let decrypted = self
                    .store
                    .decrypt_secret(&existing.encrypted_secret)
                    .unwrap_or_else(|_| secret.clone());
                return Ok(RoomProfile {
                    id: existing.id.clone(),
                    label: existing.label.clone(),
                    role: existing.role,
                    mode: existing.mode,
                    room_name: existing.room_name.clone(),
                    room_secret: decrypted,
                    peer_uris: existing.peer_uris.clone(),
                    use_public_relays: existing.use_public_relays,
                    civ6_addon: existing.civ6_addon,
                    game_presets: existing.game_presets.clone(),
                    host_virtual_ip: existing.host_virtual_ip.clone(),
                    updated_at: existing.updated_at,
                });
            }
        }

        let active_presets = {
            let cfg = self.persisted.read().await;
            let mut ids = Vec::new();
            for r in &cfg.port_forwards {
                if r.enabled {
                    if let Some(pid) = &r.preset_id {
                        if !ids.contains(pid) {
                            ids.push(pid.clone());
                        }
                    }
                }
            }
            ids
        };
        let civ6_on = self.civ6.lock().await.is_enabled();
        let default_label = match session.role {
            RoomRole::Host => format!("开黑房 · {}", session.room_name),
            RoomRole::Client => format!("好友房 · {}", session.room_name),
        };
        let label = custom_label
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(default_label);

        let room = self
            .upsert_room(
                None,
                RoomProfileInput {
                    label,
                    role: session.role,
                    mode: session.mode,
                    room_name: session.room_name.clone(),
                    room_secret: secret,
                    peer_uris: session.peer_uris.clone(),
                    use_public_relays: session.peer_uris.is_empty(),
                    civ6_addon: civ6_on,
                    game_presets: active_presets,
                    host_virtual_ip: if session.host_virtual_ip.is_empty() {
                        None
                    } else {
                        Some(session.host_virtual_ip.clone())
                    },
                },
            )
            .await?;
        self.session_is_ephemeral.store(false, Ordering::SeqCst);
        self.append_log(
            "ok",
            "rooms",
            format!("已将临时房间收藏为常用房间「{}」", room.label),
        )
        .await;
        Ok(room)
    }

    /// One-click fix for dual-host IP collisions: switches active session role to Client and reconnects.
    pub async fn switch_active_role_to_client(self: &Arc<Self>) -> Result<(), String> {
        let running_room_name = self.session.read().await.room_name.clone();
        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            if let Some(active_id) = cfg.active_room_id.clone() {
                if let Some(room) = cfg.rooms.iter_mut().find(|r| {
                    r.id == active_id
                        && (running_room_name.is_empty() || r.room_name == running_room_name)
                }) {
                    room.role = RoomRole::Client;
                    room.updated_at = Utc::now();
                }
            }
            cfg.clone()
        };
        self.save_config_snapshot(cfg_clone).await?;
        self.append_log(
            "info",
            "session",
            "已将本机身份切换为「加入者」并重连以消除 IP 冲突",
        )
        .await;
        let _op_guard = self.session_op_lock.lock().await;
        // Clone & drop the RwLockReadGuard BEFORE entering `if let`, because in Rust 2021
        // a guard temporary in an `if let` scrutinee stays alive until the end of the block,
        // which would self-deadlock on `self.last_session_req.write().await` inside `stop_session_locked`.
        let existing_req = self.last_session_req.read().await.clone();
        if let Some(mut req) = existing_req {
            let was_ephemeral = self.session_is_ephemeral.load(Ordering::SeqCst);
            req.role = RoomRole::Client;
            self.start_session_locked(req, was_ephemeral, false).await
        } else {
            drop(_op_guard);
            self.start_active_room(None).await
        }
    }

    pub async fn stop_session(&self) {
        let _op_guard = self.session_op_lock.lock().await;
        self.stop_session_locked().await;
    }

    async fn stop_session_locked(&self) {
        self.session_gen.fetch_add(1, Ordering::SeqCst);
        let had_poller = self.poller_task.lock().await.take();
        if let Some(handle) = had_poller {
            handle.abort();
        }
        let had_runner = self.runner.lock().await.take();
        let (was_running, was_tun) = {
            let s = self.session.read().await;
            (
                had_runner.is_some() || s.status != SessionStatus::Disconnected,
                s.mode == NetworkMode::Tun,
            )
        };
        if let Some(mut runner) = had_runner {
            runner.stop().await;
        }
        if (was_running && was_tun) || self.virtual_lan_fw_rule_added.load(Ordering::SeqCst) {
            // Bound wait on firewall_op_lock so disconnect can NEVER deadlock even if a manual
            // firewall fix is still in progress; if we acquire it, clean up immediately.
            if let Ok(_fw_guard) = tokio::time::timeout(
                Duration::from_secs(2),
                self.firewall_op_lock.lock(),
            )
            .await
            {
                cleanup_windows_virtual_lan_firewall_rule().await;
                self.virtual_lan_fw_rule_added
                    .store(false, Ordering::SeqCst);
            }
        }
        self.civ6.lock().await.disable();
        if let Some(mut relay) = self.broadcast_relay.lock().await.take() {
            relay.stop();
        }
        *self.peers.write().await = Vec::new();
        *self.peer_vips_shared.write().await = Vec::new();
        *self.civ6_notun_tunnel_port.write().await = None;
        *self.active_room_secret.write().await = None;
        *self.last_session_req.write().await = None;
        self.session_is_ephemeral.store(false, Ordering::SeqCst);
        self.seen_expected_host.store(false, Ordering::SeqCst);
        self.traffic_tracker.write().await.reset();

        {
            let mut s = self.session.write().await;
            s.status = SessionStatus::Disconnected;
            s.error_message = None;
            s.connected_relay_name = None;
            s.connected_relay_rtt_ms = None;
            s.total_rx_bytes = 0;
            s.total_tx_bytes = 0;
            s.subnet_avoided_conflict = false;
            s.config_dirty_reason = None;
            s.ip_conflict_warning = None;
        }
        if was_running {
            self.append_log("info", "session", "已断开当前联机并清理后台进程")
                .await;
            self.broadcast_snapshot().await;
        }
    }

    /// Switch network mode (`tun` <-> `no_tun`).
    /// Preserves ephemeral (temporary) sessions instead of hijacking back to a saved room.
    pub async fn switch_network_mode(self: &Arc<Self>, mode: NetworkMode) -> Result<bool, String> {
        let _op_guard = self.session_op_lock.lock().await;
        let (is_running, running_room_name) = {
            let s = self.session.read().await;
            (
                matches!(s.status, SessionStatus::Connected | SessionStatus::Starting),
                s.room_name.clone(),
            )
        };

        let cfg_clone = {
            let mut cfg = self.persisted.write().await;
            cfg.settings.preferred_mode = mode;
            if is_running {
                if let Some(room) = cfg
                    .rooms
                    .iter_mut()
                    .find(|r| r.room_name == running_room_name)
                {
                    room.mode = mode;
                    room.updated_at = Utc::now();
                }
            } else if let Some(active_id) = cfg.active_room_id.clone() {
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

        let mode_label = match mode {
            NetworkMode::Tun => "虚拟局域网 (TUN)",
            NetworkMode::NoTun => "免权限端口隧道 (No-TUN)",
        };

        if is_running {
            self.append_log(
                "info",
                "session",
                format!("已切换为 {mode_label}，正在自动重启联机引擎使其生效..."),
            )
            .await;
            let existing_req = self.last_session_req.read().await.clone();
            if let Some(mut req) = existing_req {
                let was_ephemeral = self.session_is_ephemeral.load(Ordering::SeqCst);
                let (nick, kcp) = {
                    let cfg = self.persisted.read().await;
                    (cfg.settings.nickname.clone(), cfg.settings.enable_kcp)
                };
                if !nick.trim().is_empty() {
                    req.nickname = nick;
                }
                req.enable_kcp = kcp;
                req.mode = mode;
                self.start_session_locked(req, was_ephemeral, false).await?;
            } else {
                drop(_op_guard);
                self.start_active_room(None).await?;
            }
            Ok(true)
        } else {
            self.append_log("info", "session", format!("已切换联机模式为 {mode_label}"))
                .await;
            self.broadcast_snapshot().await;
            Ok(false)
        }
    }

    /// Seamlessly reload EasyTier when No-TUN port forwards or add-on tunnels change mid-session.
    pub(crate) fn hot_reload_if_notun<'a>(
        self: &'a Arc<Self>,
        reason: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        self.hot_reload_session_internal(reason, true)
    }

    /// Internal boxed session reload helper (also supports TUN subnet-alignment reloads).
    /// Acquires `session_op_lock` BEFORE checking session status so a concurrent `stop_session`
    /// can never be resurrected by a stale reload request.
    fn hot_reload_session_internal<'a>(
        self: &'a Arc<Self>,
        reason: &'a str,
        only_notun: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let _op_guard = self.session_op_lock.lock().await;
            let should_reload = {
                let s = self.session.read().await;
                s.status == SessionStatus::Connected
                    && (!only_notun || s.mode == NetworkMode::NoTun)
            };
            if !should_reload {
                return;
            }
            let existing_req = self.last_session_req.read().await.clone();
            let Some(mut req) = existing_req else {
                return;
            };
            // Refresh latest nickname & KCP preference so mid-session settings edits are never rolled back
            {
                let cfg = self.persisted.read().await;
                if !cfg.settings.nickname.trim().is_empty() {
                    req.nickname = cfg.settings.nickname.clone();
                }
                req.enable_kcp = cfg.settings.enable_kcp;
            }
            let is_ephemeral = self.session_is_ephemeral.load(Ordering::SeqCst);
            let mode_desc = if only_notun {
                "免权限端口隧道"
            } else {
                "联机虚拟网段"
            };
            self.append_log(
                "info",
                "session",
                format!("检测到{reason}，正在自动热重载{mode_desc}..."),
            )
            .await;
            if let Err(e) = self.start_session_locked(req, is_ephemeral, false).await {
                self.append_log("error", "session", format!("{mode_desc}热重载失败: {e}"))
                    .await;
            }
        })
    }
}
