use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{broadcast, mpsc, Mutex, Notify, RwLock};
use tokio::task::JoinHandle;

use crate::adapters::civ6::Civ6AddonManager;
use crate::adapters::presets::builtin_game_presets;
use crate::config::{
    default_verified_public_relays, encode_invite, generate_random_room_credentials,
    normalize_easytier_uri, ConfigStore, PersistedConfig, DYNAMIC_PUBLIC_NODE_ENDPOINT,
};
use crate::easytier::{
    assign_virtual_ip, discover_easytier_binaries, pick_free_local_tcp_port, EasyTierRunner,
    HOST_DEFAULT_VIP,
};
use crate::lan_broadcast::{LanBroadcastRelay, DEFAULT_BROADCAST_PORTS};
use crate::models::{
    ActiveSessionInfo, AddPortForwardRequest, AppSnapshot, BroadcastRelayStatus, DiagnosticReport,
    GenerateInviteRequest, GenerateInviteResponse, InvitePayload, LogEntry, NetworkMode, PeerInfo,
    PortForwardRule, RelayNode, RelayNodeInput, RoomProfile, RoomProfileInput, RoomRole,
    SessionStatus, StartSessionRequest, StoredRoomProfile, UserSettings, WsEvent,
};
use crate::network::{is_elevated_admin, ping_relay_uri, run_diagnostics};

const MAX_RECENT_LOGS: usize = 200;

pub struct AppState {
    pub store: ConfigStore,
    pub easytier_dir: Option<PathBuf>,
    pub persisted: RwLock<PersistedConfig>,
    pub session: RwLock<ActiveSessionInfo>,
    pub active_room_secret: RwLock<Option<String>>,
    pub last_session_req: RwLock<Option<StartSessionRequest>>,
    pub peers: RwLock<Vec<PeerInfo>>,
    pub peer_vips_shared: Arc<RwLock<Vec<Ipv4Addr>>>,
    pub diagnostics: RwLock<DiagnosticReport>,
    pub runner: Mutex<Option<EasyTierRunner>>,
    pub poller_task: Mutex<Option<JoinHandle<()>>>,
    pub broadcast_relay: Mutex<Option<LanBroadcastRelay>>,
    pub civ6: Mutex<Civ6AddonManager>,
    pub civ6_notun_tunnel_port: RwLock<Option<u16>>,
    pub logs: RwLock<VecDeque<LogEntry>>,
    log_seq: AtomicU64,
    pub ws_tx: broadcast::Sender<WsEvent>,
    pub shutdown_notify: Arc<Notify>,
}

impl AppState {
    pub fn new(
        data_dir: PathBuf,
        easytier_dir: Option<PathBuf>,
        shutdown_notify: Arc<Notify>,
    ) -> Result<Arc<Self>, String> {
        let store = ConfigStore::new(data_dir).map_err(|e| format!("初始化配置存储失败: {e}"))?;
        let persisted = store.load().unwrap_or_default();
        let (ws_tx, _) = broadcast::channel(128);
        let init_bins = discover_easytier_binaries(easytier_dir.as_deref());
        let init_diag = DiagnosticReport {
            is_elevated_admin: is_elevated_admin(),
            easytier_found: init_bins.core_path.is_some(),
            easytier_path: init_bins.core_path.map(|p| p.display().to_string()),
            easytier_cli_found: init_bins.cli_path.is_some(),
            ..DiagnosticReport::default()
        };

        Ok(Arc::new(Self {
            store,
            easytier_dir,
            persisted: RwLock::new(persisted),
            session: RwLock::new(ActiveSessionInfo::default()),
            active_room_secret: RwLock::new(None),
            last_session_req: RwLock::new(None),
            peers: RwLock::new(Vec::new()),
            peer_vips_shared: Arc::new(RwLock::new(Vec::new())),
            diagnostics: RwLock::new(init_diag),
            runner: Mutex::new(None),
            poller_task: Mutex::new(None),
            broadcast_relay: Mutex::new(None),
            civ6: Mutex::new(Civ6AddonManager::default()),
            civ6_notun_tunnel_port: RwLock::new(None),
            logs: RwLock::new(VecDeque::with_capacity(MAX_RECENT_LOGS)),
            log_seq: AtomicU64::new(1),
            ws_tx,
            shutdown_notify,
        }))
    }

    pub async fn append_log(&self, level: &str, source: &str, message: impl Into<String>) {
        let entry = LogEntry {
            id: self.log_seq.fetch_add(1, Ordering::Relaxed),
            timestamp: Utc::now(),
            level: level.to_string(),
            source: source.to_string(),
            message: message.into(),
        };
        {
            let mut q = self.logs.write().await;
            if q.len() >= MAX_RECENT_LOGS {
                q.pop_front();
            }
            q.push_back(entry.clone());
        }
        let _ = self.ws_tx.send(WsEvent::Log { entry });
    }

    pub async fn snapshot(&self) -> AppSnapshot {
        let persisted = self.persisted.read().await.clone();
        let rooms = self.store.decrypt_rooms(&persisted.rooms);
        let session = self.session.read().await.clone();
        let peers = self.peers.read().await.clone();
        let diagnostics = self.diagnostics.read().await.clone();
        let recent_logs = self.logs.read().await.iter().cloned().collect();
        let civ6 = self.civ6.lock().await.snapshot().await;
        let broadcast_relay = {
            let guard = self.broadcast_relay.lock().await;
            if let Some(ref relay) = *guard {
                let count = relay.forwarded_packets.load(Ordering::Relaxed);
                BroadcastRelayStatus {
                    enabled: true,
                    ports: relay.ports.clone(),
                    forwarded_packets: count,
                    last_activity: format!("正在转发局域网广播（已转发 {count} 包）"),
                }
            } else {
                BroadcastRelayStatus {
                    enabled: false,
                    ports: DEFAULT_BROADCAST_PORTS.to_vec(),
                    forwarded_packets: 0,
                    last_activity: "未启用".to_string(),
                }
            }
        };

        AppSnapshot {
            core_version: env!("CARGO_PKG_VERSION").to_string(),
            session,
            peers,
            relays: persisted.relays,
            rooms,
            active_room_id: persisted.active_room_id,
            port_forwards: persisted.port_forwards,
            broadcast_relay,
            civ6,
            diagnostics,
            settings: persisted.settings,
            recent_logs,
        }
    }

    pub async fn broadcast_snapshot(&self) {
        let snap = self.snapshot().await;
        let _ = self.ws_tx.send(WsEvent::Snapshot {
            data: Box::new(snap),
        });
    }

    pub async fn refresh_diagnostics(&self) -> DiagnosticReport {
        let report = run_diagnostics(self.easytier_dir.as_deref()).await;
        *self.diagnostics.write().await = report.clone();
        self.append_log("info", "diagnostics", "已完成网络与运行环境体检")
            .await;
        self.broadcast_snapshot().await;
        report
    }

    // ==================== Room Profiles (FlClash-style) ====================

    pub async fn create_random_room(
        &self,
        label: Option<String>,
        mode: Option<NetworkMode>,
    ) -> Result<RoomProfile, String> {
        let (room_name, room_secret) = generate_random_room_credentials();
        let preferred_mode = mode.unwrap_or(NetworkMode::NoTun);
        let label = label
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("开黑房 · {}", &room_name[4..]));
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
        if room_name.is_empty() {
            return Err("房间名称不能为空".into());
        }
        if room_secret.is_empty() {
            return Err("房间密码不能为空".into());
        }
        let label = if input.label.trim().is_empty() {
            room_name.clone()
        } else {
            input.label.trim().to_string()
        };

        let mut normalized_peers = Vec::new();
        for raw in &input.peer_uris {
            if !raw.trim().is_empty() {
                normalized_peers.push(normalize_easytier_uri(raw).map_err(|e| e.to_string())?);
            }
        }

        let encrypted_secret = self
            .store
            .encrypt_secret(&room_secret)
            .map_err(|e| e.to_string())?;
        let now = Utc::now();
        let id = existing_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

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
            updated_at: now,
        };

        {
            let mut cfg = self.persisted.write().await;
            if let Some(slot) = cfg.rooms.iter_mut().find(|r| r.id == id) {
                *slot = stored;
            } else {
                cfg.rooms.push(stored);
            }
            cfg.active_room_id = Some(id.clone());
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }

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
            updated_at: now,
        })
    }

    pub async fn select_room(&self, id: &str) -> Result<(), String> {
        {
            let mut cfg = self.persisted.write().await;
            if !cfg.rooms.iter().any(|r| r.id == id) {
                return Err("未找到对应的房间配置".into());
            }
            cfg.active_room_id = Some(id.to_string());
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn delete_room(&self, id: &str) -> Result<(), String> {
        {
            let mut cfg = self.persisted.write().await;
            cfg.rooms.retain(|r| r.id != id);
            if cfg.active_room_id.as_deref() == Some(id) {
                cfg.active_room_id = cfg.rooms.first().map(|r| r.id.clone());
            }
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn start_active_room(self: &Arc<Self>, room_id: Option<&str>) -> Result<(), String> {
        let (profile, nickname, enable_kcp, public_uris) = {
            let cfg = self.persisted.read().await;
            let target_id = room_id
                .map(|s| s.to_string())
                .or_else(|| cfg.active_room_id.clone())
                .ok_or_else(|| "请先在「房间」页创建或选择一个房间配置".to_string())?;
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
                updated_at: stored.updated_at,
            };
            // Collect verified reachable (or untested) public relays sorted by latency
            let mut pub_relays: Vec<&RelayNode> = cfg
                .relays
                .iter()
                .filter(|r| r.is_public && r.reachable != Some(false))
                .collect();
            pub_relays.sort_by(|a, b| {
                a.last_rtt_ms
                    .unwrap_or(500.0)
                    .partial_cmp(&b.last_rtt_ms.unwrap_or(500.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let pub_uris: Vec<String> = pub_relays
                .into_iter()
                .take(3)
                .map(|r| r.uri.clone())
                .collect();
            (
                profile,
                cfg.settings.nickname.clone(),
                cfg.settings.enable_kcp,
                pub_uris,
            )
        };

        let mut peer_uris = profile.peer_uris.clone();
        if profile.use_public_relays {
            for u in public_uris {
                if !peer_uris.contains(&u) {
                    peer_uris.push(u);
                }
            }
        }

        // Sync room's Civ6 preference before spawning so No-TUN maps 38669 cleanly
        if profile.civ6_addon {
            let mut civ6 = self.civ6.lock().await;
            if !civ6.is_enabled() {
                let _ = civ6
                    .enable(
                        NetworkMode::Tun,
                        RoomRole::Host,
                        "10.144.144.1",
                        HOST_DEFAULT_VIP,
                        None,
                    )
                    .await;
            }
        }

        self.start_session(StartSessionRequest {
            role: profile.role,
            nickname,
            room_name: profile.room_name,
            room_secret: profile.room_secret,
            mode: profile.mode,
            peer_uris,
            enable_kcp,
            virtual_ip_override: None,
        })
        .await
    }

    // ==================== Session Lifecycle ====================

    pub async fn start_session(self: &Arc<Self>, req: StartSessionRequest) -> Result<(), String> {
        if req.room_name.trim().is_empty() {
            return Err("房间名称不能为空".into());
        }
        if req.room_secret.trim().is_empty() {
            return Err("房间密码不能为空（EasyTier 将使用密码进行端到端加密）".into());
        }

        // Preserve active add-ons across session restarts / mode switches / hot-reloads
        let was_civ6_enabled = self.civ6.lock().await.is_enabled();
        let was_broadcast_ports: Option<Vec<u16>> = {
            let guard = self.broadcast_relay.lock().await;
            guard.as_ref().map(|r| r.ports.clone())
        };

        // Stop any previous session first
        self.stop_session().await;

        let nickname = if req.nickname.trim().is_empty() {
            self.persisted.read().await.settings.nickname.clone()
        } else {
            req.nickname.trim().to_string()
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

        let seed = self.store.data_dir().to_string_lossy().to_string();
        let virtual_ip = assign_virtual_ip(
            req.role,
            &nickname,
            &seed,
            req.virtual_ip_override.as_deref(),
        );
        let host_virtual_ip = if req.role == RoomRole::Host {
            virtual_ip.clone()
        } else {
            HOST_DEFAULT_VIP.to_string()
        };

        let civ6_enabled = was_civ6_enabled;
        let civ6_tunnel_port =
            if req.mode == NetworkMode::NoTun && req.role == RoomRole::Client && civ6_enabled {
                let p = pick_free_local_tcp_port();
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

        {
            let mut cfg = self.persisted.write().await;
            cfg.settings.nickname = nickname.clone();
            cfg.settings.preferred_mode = normalized_req.mode;
            cfg.settings.enable_kcp = normalized_req.enable_kcp;
            if let Ok(enc) = self.store.encrypt_secret(&normalized_req.room_secret) {
                cfg.encrypted_last_room_secret = Some(enc);
            }
            let _ = self.store.save(&cfg);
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

        // Real startup verification: wait up to 2.2s checking that easytier-core stays alive
        // and its RPC portal responds before flipping UI to Connected (avoids "fake green").
        let mut initial_peers: Option<Vec<PeerInfo>> = None;
        for _ in 0..9 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Some(exit_err) = runner.try_check_exited() {
                runner.stop().await;
                let friendly = if normalized_req.mode == NetworkMode::Tun
                    && !self.diagnostics.read().await.is_elevated_admin
                    && !exit_err.contains("0xc0000135")
                {
                    format!("{exit_err}（虚拟局域网 TUN 模式需要管理员权限，可点击顶部「管理员重启」或改用免权限模式）")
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
            if let Some(p) = runner.query_peers_json().await {
                initial_peers = Some(p);
                break;
            }
        }

        let rpc_port = runner.rpc_port;
        *self.runner.lock().await = Some(runner);

        {
            let mut s = self.session.write().await;
            s.status = SessionStatus::Connected;
        }
        if let Some(peers) = initial_peers {
            self.apply_peers_update(peers).await;
        }
        self.append_log(
            "ok",
            "session",
            format!(
                "房间 `{}` 已就绪（虚拟 IP: {}，模式: {:?}，RPC: 127.0.0.1:{}）",
                normalized_req.room_name, virtual_ip, normalized_req.mode, rpc_port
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
                self.append_log("warn", "civ6", format!("文明6增强自动启动失败: {e}"))
                    .await;
            }
        }

        if let Some(ports) = was_broadcast_ports {
            let relay = LanBroadcastRelay::start(ports, self.peer_vips_shared.clone());
            *self.broadcast_relay.lock().await = Some(relay);
        }

        // Spawn background RPC peer poller (every 1.5s)
        let state_poll = Arc::clone(self);
        let handle = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let (exited_msg, queried_peers) = {
                    let mut guard = state_poll.runner.lock().await;
                    let Some(ref mut r) = *guard else {
                        break;
                    };
                    if let Some(exit_err) = r.try_check_exited() {
                        (Some(exit_err), None)
                    } else {
                        let peers = r.query_peers_json().await;
                        (None, peers)
                    }
                };

                if let Some(err) = exited_msg {
                    {
                        let mut s = state_poll.session.write().await;
                        s.status = SessionStatus::Error;
                        s.error_message = Some(err.clone());
                    }
                    state_poll.append_log("error", "easytier", err).await;
                    state_poll.broadcast_snapshot().await;
                    break;
                }

                if let Some(peers) = queried_peers {
                    state_poll.apply_peers_update(peers).await;
                    state_poll.broadcast_snapshot().await;
                }
            }
        });
        *self.poller_task.lock().await = Some(handle);

        self.broadcast_snapshot().await;
        Ok(())
    }

    async fn apply_peers_update(&self, peers: Vec<PeerInfo>) {
        let vips: Vec<Ipv4Addr> = peers
            .iter()
            .filter(|p| !p.is_self && !p.is_public_server)
            .filter_map(|p| p.virtual_ip.parse::<Ipv4Addr>().ok())
            .collect();
        *self.peer_vips_shared.write().await = vips;

        let pub_srv = peers.iter().find(|p| p.is_public_server);
        let total_rx: u64 = peers
            .iter()
            .filter(|p| !p.is_self)
            .map(|p| p.rx_bytes)
            .sum();
        let total_tx: u64 = peers
            .iter()
            .filter(|p| !p.is_self)
            .map(|p| p.tx_bytes)
            .sum();

        {
            let mut s = self.session.write().await;
            s.connected_relay_name = pub_srv.map(|p| p.hostname.clone());
            s.connected_relay_rtt_ms = pub_srv.and_then(|p| p.latency_ms);
            s.total_rx_bytes = total_rx;
            s.total_tx_bytes = total_tx;
        }
        *self.peers.write().await = peers;
    }

    pub async fn stop_session(&self) {
        if let Some(handle) = self.poller_task.lock().await.take() {
            handle.abort();
        }
        if let Some(mut runner) = self.runner.lock().await.take() {
            runner.stop().await;
        }
        self.civ6.lock().await.disable();
        if let Some(mut relay) = self.broadcast_relay.lock().await.take() {
            relay.stop();
        }
        *self.peers.write().await = Vec::new();
        *self.peer_vips_shared.write().await = Vec::new();
        *self.civ6_notun_tunnel_port.write().await = None;

        {
            let mut s = self.session.write().await;
            s.status = SessionStatus::Disconnected;
            s.error_message = None;
            s.connected_relay_name = None;
            s.connected_relay_rtt_ms = None;
            s.total_rx_bytes = 0;
            s.total_tx_bytes = 0;
        }
        self.append_log("info", "session", "已断开当前联机房间并清理后台进程")
            .await;
        self.broadcast_snapshot().await;
    }

    /// Seamlessly reload EasyTier when No-TUN port forwards or Civ VI tunnel change mid-session.
    async fn hot_reload_if_notun(self: &Arc<Self>, reason: &str) {
        let should_reload = {
            let s = self.session.read().await;
            s.status == SessionStatus::Connected && s.mode == NetworkMode::NoTun
        };
        if !should_reload {
            return;
        }
        let Some(req) = self.last_session_req.read().await.clone() else {
            return;
        };
        self.append_log(
            "info",
            "session",
            format!("检测到{reason}，正在自动热重载免权限端口隧道..."),
        )
        .await;
        let _ = self.start_session(req).await;
    }

    // ==================== Invites ====================

    pub async fn generate_invite(
        &self,
        req: GenerateInviteRequest,
    ) -> Result<GenerateInviteResponse, String> {
        let session = self.session.read().await.clone();
        let (room_name, room_secret, mode, host_vip, peer_uris, civ6_suggested) =
            if !session.room_name.is_empty() && session.status == SessionStatus::Connected {
                let secret = self.active_room_secret.read().await.clone();
                let civ6 = self.civ6.lock().await.is_enabled();
                (
                    session.room_name,
                    secret,
                    session.mode,
                    session.host_virtual_ip,
                    session.peer_uris,
                    civ6,
                )
            } else {
                // Allow generating invite directly from active room profile even before connecting!
                let cfg = self.persisted.read().await;
                let active_id = cfg
                    .active_room_id
                    .as_deref()
                    .ok_or_else(|| "请先创建或选择一个房间配置".to_string())?;
                let stored = cfg
                    .rooms
                    .iter()
                    .find(|r| r.id == active_id)
                    .ok_or_else(|| "未找到当前房间配置".to_string())?;
                let sec = self.store.decrypt_secret(&stored.encrypted_secret).ok();
                let mut uris = stored.peer_uris.clone();
                if stored.use_public_relays {
                    for r in cfg
                        .relays
                        .iter()
                        .filter(|r| r.is_public && r.reachable != Some(false))
                        .take(2)
                    {
                        if !uris.contains(&r.uri) {
                            uris.push(r.uri.clone());
                        }
                    }
                }
                (
                    stored.room_name.clone(),
                    sec,
                    stored.mode,
                    HOST_DEFAULT_VIP.to_string(),
                    uris,
                    stored.civ6_addon,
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
            civ6_addon_suggested: civ6_suggested,
        };
        let invite_code = encode_invite(&payload).map_err(|e| e.to_string())?;
        Ok(GenerateInviteResponse {
            invite_code,
            payload,
        })
    }

    // ==================== Relays (Public + Custom VPS) ====================

    pub async fn add_relay(&self, input: RelayNodeInput) -> Result<RelayNode, String> {
        let normalized_uri = normalize_easytier_uri(&input.uri).map_err(|e| e.to_string())?;
        let name = if input.name.trim().is_empty() {
            normalized_uri.clone()
        } else {
            input.name.trim().to_string()
        };
        let node = RelayNode {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            uri: normalized_uri,
            notes: input.notes.trim().to_string(),
            is_public: false,
            is_builtin: false,
            last_rtt_ms: None,
            reachable: None,
            created_at: Utc::now(),
        };
        {
            let mut cfg = self.persisted.write().await;
            cfg.relays.push(node.clone());
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.append_log(
            "ok",
            "relays",
            format!("已保存自建 VPS 中继节点: {} ({})", node.name, node.uri),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(node)
    }

    pub async fn remove_relay(&self, id: &str) -> Result<(), String> {
        {
            let mut cfg = self.persisted.write().await;
            let before = cfg.relays.len();
            cfg.relays.retain(|r| r.id != id);
            if cfg.relays.len() == before {
                return Err("未找到对应的节点".into());
            }
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.broadcast_snapshot().await;
        Ok(())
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
        let updated = {
            let mut cfg = self.persisted.write().await;
            let node = cfg
                .relays
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or_else(|| "未找到对应的节点".to_string())?;
            node.reachable = Some(reachable);
            node.last_rtt_ms = rtt_ms;
            let cloned = node.clone();
            let _ = self.store.save(&cfg);
            cloned
        };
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

        let mut handles = Vec::with_capacity(targets.len());
        for (id, uri) in targets {
            handles.push(tokio::spawn(async move {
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

        let updated_list = {
            let mut cfg = self.persisted.write().await;
            for (id, reachable, rtt) in results {
                if let Some(node) = cfg.relays.iter_mut().find(|r| r.id == id) {
                    node.reachable = Some(reachable);
                    node.last_rtt_ms = rtt;
                }
            }
            let _ = self.store.save(&cfg);
            cfg.relays.clone()
        };

        self.append_log("info", "relays", "已完成所有中继节点的连通性与延迟测速")
            .await;
        self.broadcast_snapshot().await;
        updated_list
    }

    pub async fn sync_public_relays(&self) -> Result<Vec<RelayNode>, String> {
        // Fetch live dynamic community endpoint (best-effort, 5s timeout)
        let dynamic_uri: Option<String> = tokio::task::spawn_blocking(|| {
            let agent = ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(5))
                .build();
            let resp = agent
                .get(DYNAMIC_PUBLIC_NODE_ENDPOINT)
                .set("User-Agent", "LanLink/0.2")
                .call()
                .ok()?;
            let text = resp.into_string().ok()?;
            let line = text.lines().next()?.trim();
            normalize_easytier_uri(line).ok()
        })
        .await
        .ok()
        .flatten();

        {
            let mut cfg = self.persisted.write().await;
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
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }

        self.append_log(
            "ok",
            "relays",
            match dynamic_uri {
                Some(u) => format!("已同步社区最新动态公益节点 ({u}) 并测速"),
                None => "已恢复内置公益节点列表并测速".to_string(),
            },
        )
        .await;

        Ok(self.ping_all_relays().await)
    }

    /// Switch the active room's network mode (`tun` <-> `no_tun`).
    /// If a session is currently running, automatically restarts EasyTier so the mode takes effect immediately.
    pub async fn switch_network_mode(self: &Arc<Self>, mode: NetworkMode) -> Result<bool, String> {
        {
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
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }

        let is_running = {
            let s = self.session.read().await;
            matches!(s.status, SessionStatus::Connected | SessionStatus::Starting)
        };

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
            self.start_active_room(None).await?;
            Ok(true)
        } else {
            self.append_log("info", "session", format!("已切换联机模式为 {mode_label}"))
                .await;
            self.broadcast_snapshot().await;
            Ok(false)
        }
    }

    // ==================== Games & Add-ons ====================

    /// Atomically enable or disable a built-in game preset:
    /// - Adds/removes all linked port forwards for No-TUN mode in one step
    /// - Optionally enables LAN broadcast relay when the game uses LAN discovery
    /// - Performs a single seamless hot-reload if currently connected in No-TUN mode.
    pub async fn toggle_game_preset(
        self: &Arc<Self>,
        preset_id: &str,
        enable: bool,
    ) -> Result<bool, String> {
        let presets = builtin_game_presets();
        let preset = presets
            .into_iter()
            .find(|p| p.id == preset_id)
            .ok_or_else(|| format!("未找到游戏预设: {preset_id}"))?;

        let changed = {
            let mut cfg = self.persisted.write().await;
            if enable {
                let mut added = false;
                for port in &preset.ports {
                    let exists = cfg
                        .port_forwards
                        .iter()
                        .any(|r| r.remote_port == port.port && r.protocol == port.protocol);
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
                if added {
                    self.store.save(&cfg).map_err(|e| e.to_string())?;
                }
                added
            } else {
                let before = cfg.port_forwards.len();
                cfg.port_forwards.retain(|r| {
                    if r.preset_id.as_deref() == Some(preset_id) {
                        return false;
                    }
                    // Also clean up legacy rules matching the exact preset ports
                    !preset.ports.iter().any(|p| {
                        r.remote_port == p.port
                            && r.protocol == p.protocol
                            && r.name.starts_with(&preset.name_zh)
                    })
                });
                let removed = cfg.port_forwards.len() != before;
                if removed {
                    self.store.save(&cfg).map_err(|e| e.to_string())?;
                }
                removed
            }
        };

        if enable {
            if let Some(bport) = preset.broadcast_port {
                let already_has = {
                    let guard = self.broadcast_relay.lock().await;
                    guard.as_ref().is_some_and(|r| r.ports.contains(&bport))
                };
                if !already_has {
                    let mut ports = {
                        let guard = self.broadcast_relay.lock().await;
                        guard
                            .as_ref()
                            .map(|r| r.ports.clone())
                            .unwrap_or_else(|| DEFAULT_BROADCAST_PORTS.to_vec())
                    };
                    if !ports.contains(&bport) {
                        ports.push(bport);
                    }
                    self.toggle_broadcast_relay(true, Some(ports)).await;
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
        let rule = PortForwardRule {
            id: uuid::Uuid::new_v4().to_string(),
            name: if req.name.trim().is_empty() {
                format!("Port {}", req.remote_port)
            } else {
                req.name.trim().to_string()
            },
            protocol: req.protocol,
            local_port: req.local_port,
            remote_port: req.remote_port,
            enabled: true,
            preset_id: req.preset_id,
        };
        {
            let mut cfg = self.persisted.write().await;
            cfg.port_forwards.push(rule.clone());
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.broadcast_snapshot().await;
        self.hot_reload_if_notun("新增端口映射规则").await;
        Ok(rule)
    }

    pub async fn remove_port_forward(self: &Arc<Self>, id: &str) -> Result<(), String> {
        {
            let mut cfg = self.persisted.write().await;
            cfg.port_forwards.retain(|r| r.id != id);
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.broadcast_snapshot().await;
        self.hot_reload_if_notun("删除端口映射规则").await;
        Ok(())
    }

    pub async fn toggle_broadcast_relay(&self, enable: bool, custom_ports: Option<Vec<u16>>) {
        let mut guard = self.broadcast_relay.lock().await;
        if let Some(mut existing) = guard.take() {
            existing.stop();
        }
        if enable {
            let ports = custom_ports
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| DEFAULT_BROADCAST_PORTS.to_vec());
            let relay = LanBroadcastRelay::start(ports.clone(), self.peer_vips_shared.clone());
            *guard = Some(relay);
            drop(guard);
            self.append_log(
                "ok",
                "broadcast",
                format!("已开启通用局域网广播转发 (端口: {:?})", ports),
            )
            .await;
        } else {
            drop(guard);
            self.append_log("info", "broadcast", "已关闭通用局域网广播转发")
                .await;
        }
        self.broadcast_snapshot().await;
    }

    pub async fn toggle_civ6_addon(
        self: &Arc<Self>,
        enable: bool,
        target_host_ip: Option<String>,
    ) -> Result<(), String> {
        if !enable {
            self.civ6.lock().await.disable();
            self.append_log("info", "civ6", "已关闭文明 6 专属增强模块")
                .await;
            self.broadcast_snapshot().await;
            return Ok(());
        }

        let session = self.session.read().await.clone();
        let notun_port = *self.civ6_notun_tunnel_port.read().await;
        let host_ip = target_host_ip
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if session.host_virtual_ip.is_empty() {
                    HOST_DEFAULT_VIP.to_string()
                } else {
                    session.host_virtual_ip.clone()
                }
            });

        let local_ip = if session.virtual_ip.is_empty() {
            "10.144.144.2".to_string()
        } else {
            session.virtual_ip.clone()
        };

        // If already connected in No-TUN Client mode without 38669 mapped yet, hot-reload seamlessly!
        if session.status == SessionStatus::Connected
            && session.mode == NetworkMode::NoTun
            && session.role == RoomRole::Client
            && notun_port.is_none()
        {
            {
                let mut civ6 = self.civ6.lock().await;
                civ6.set_target_host_ip(host_ip.clone());
                let _ = civ6
                    .enable(NetworkMode::Tun, RoomRole::Host, &local_ip, &host_ip, None)
                    .await;
            }
            self.hot_reload_if_notun("启用文明 6 专属增强").await;
            return Ok(());
        }

        let mut civ6 = self.civ6.lock().await;
        civ6.set_target_host_ip(host_ip.clone());
        if session.status == SessionStatus::Connected {
            civ6.enable(session.mode, session.role, &local_ip, &host_ip, notun_port)
                .await?;
        } else {
            civ6.enable(NetworkMode::Tun, RoomRole::Host, &local_ip, &host_ip, None)
                .await?;
        }
        drop(civ6);

        self.append_log(
            "ok",
            "civ6",
            format!("已启用文明 6 专属增强模块（目标房主 IP: {host_ip}）"),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn probe_civ6(&self, target_ip: Option<String>) -> Result<String, String> {
        let res = self
            .civ6
            .lock()
            .await
            .probe_room(target_ip.as_deref())
            .await;
        match res {
            Ok((pkts, bytes)) => {
                let msg = format!(
                    "探测成功！收到房主文明6房间响应 {pkts} 包（共 {bytes} 字节），现在可切回游戏刷新局域网。"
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

    pub async fn update_settings(&self, new_settings: UserSettings) -> Result<(), String> {
        {
            let mut cfg = self.persisted.write().await;
            cfg.settings = new_settings;
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub fn request_shutdown(&self) {
        self.shutdown_notify.notify_one();
    }
}
