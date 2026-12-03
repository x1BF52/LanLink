use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{broadcast, mpsc, Mutex, RwLock};
use tokio::task::JoinHandle;

use crate::adapters::civ6::Civ6AddonManager;
use crate::config::{encode_invite, normalize_easytier_uri, ConfigStore, PersistedConfig};
use crate::easytier::{
    assign_virtual_ip, discover_easytier_binaries, pick_free_local_tcp_port, EasyTierRunner,
    HOST_DEFAULT_VIP,
};
use crate::lan_broadcast::{LanBroadcastRelay, DEFAULT_BROADCAST_PORTS};
use crate::models::{
    ActiveSessionInfo, AddPortForwardRequest, AppSnapshot, BroadcastRelayStatus, DiagnosticReport,
    GenerateInviteRequest, GenerateInviteResponse, InvitePayload, LogEntry, NetworkMode, PeerInfo,
    PortForwardRule, RelayNode, RelayNodeInput, RoomRole, SessionStatus, StartSessionRequest,
    UserSettings, WsEvent,
};
use crate::network::{ping_relay_uri, run_diagnostics};

const MAX_RECENT_LOGS: usize = 200;

pub struct AppState {
    pub store: ConfigStore,
    pub easytier_dir: Option<PathBuf>,
    pub persisted: RwLock<PersistedConfig>,
    pub session: RwLock<ActiveSessionInfo>,
    pub active_room_secret: RwLock<Option<String>>,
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
}

impl AppState {
    pub fn new(data_dir: PathBuf, easytier_dir: Option<PathBuf>) -> Result<Arc<Self>, String> {
        let store = ConfigStore::new(data_dir).map_err(|e| format!("初始化配置存储失败: {e}"))?;
        let persisted = store.load().unwrap_or_default();
        let (ws_tx, _) = broadcast::channel(128);

        Ok(Arc::new(Self {
            store,
            easytier_dir,
            persisted: RwLock::new(persisted),
            session: RwLock::new(ActiveSessionInfo::default()),
            active_room_secret: RwLock::new(None),
            peers: RwLock::new(Vec::new()),
            peer_vips_shared: Arc::new(RwLock::new(Vec::new())),
            diagnostics: RwLock::new(DiagnosticReport::default()),
            runner: Mutex::new(None),
            poller_task: Mutex::new(None),
            broadcast_relay: Mutex::new(None),
            civ6: Mutex::new(Civ6AddonManager::default()),
            civ6_notun_tunnel_port: RwLock::new(None),
            logs: RwLock::new(VecDeque::with_capacity(MAX_RECENT_LOGS)),
            log_seq: AtomicU64::new(1),
            ws_tx,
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

    pub async fn start_session(self: &Arc<Self>, req: StartSessionRequest) -> Result<(), String> {
        if req.room_name.trim().is_empty() {
            return Err("房间名称不能为空".into());
        }
        if req.room_secret.trim().is_empty() {
            return Err("房间密码不能为空（EasyTier 将使用密码进行端到端加密）".into());
        }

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
                normalized_peers.push(norm);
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

        // Determine if Civ6 add-on is already toggled on for No-TUN port forwarding
        let civ6_enabled = self.civ6.lock().await.is_enabled();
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
            };
        }
        *self.active_room_secret.write().await = Some(req.room_secret.clone());

        // Persist encrypted secret & updated nickname/mode
        {
            let mut cfg = self.persisted.write().await;
            cfg.settings.nickname = nickname.clone();
            cfg.settings.preferred_mode = req.mode;
            cfg.settings.enable_kcp = req.enable_kcp;
            if let Ok(enc) = self.store.encrypt_secret(&req.room_secret) {
                cfg.encrypted_last_room_secret = Some(enc);
            }
            let _ = self.store.save(&cfg);
        }

        self.broadcast_snapshot().await;

        let bins = discover_easytier_binaries(self.easytier_dir.as_deref());
        let port_forwards = self.persisted.read().await.port_forwards.clone();
        let normalized_req = StartSessionRequest {
            nickname: nickname.clone(),
            room_name: req.room_name.trim().to_string(),
            peer_uris: normalized_peers,
            ..req
        };

        let (log_tx, mut log_rx) = mpsc::unbounded_channel::<(String, String)>();
        let state_for_logs = Arc::clone(self);
        tokio::spawn(async move {
            while let Some((level, line)) = log_rx.recv().await {
                state_for_logs.append_log(&level, "easytier", line).await;
            }
        });

        let runner = match EasyTierRunner::spawn(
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

        let rpc_port = runner.rpc_port;
        *self.runner.lock().await = Some(runner);

        {
            let mut s = self.session.write().await;
            s.status = SessionStatus::Connected;
        }
        self.append_log(
            "ok",
            "session",
            format!(
                "房间 `{}` 已启动（虚拟 IP: {}，模式: {:?}，RPC: 127.0.0.1:{}）",
                normalized_req.room_name, virtual_ip, normalized_req.mode, rpc_port
            ),
        )
        .await;

        // If Civ VI optional add-on is enabled, bind it to the new session automatically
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
                    let vips: Vec<Ipv4Addr> = peers
                        .iter()
                        .filter(|p| !p.is_self)
                        .filter_map(|p| p.virtual_ip.parse::<Ipv4Addr>().ok())
                        .collect();
                    *state_poll.peer_vips_shared.write().await = vips;
                    *state_poll.peers.write().await = peers;
                    state_poll.broadcast_snapshot().await;
                }
            }
        });
        *self.poller_task.lock().await = Some(handle);
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn stop_session(&self) {
        if let Some(handle) = self.poller_task.lock().await.take() {
            handle.abort();
        }
        if let Some(mut r) = self.runner.lock().await.take() {
            r.stop().await;
        }
        {
            let mut civ6 = self.civ6.lock().await;
            if civ6.is_enabled() {
                // Stop active bridge tasks while keeping user toggle state clear
                civ6.disable();
            }
        }
        *self.peers.write().await = Vec::new();
        *self.peer_vips_shared.write().await = Vec::new();
        *self.active_room_secret.write().await = None;
        *self.civ6_notun_tunnel_port.write().await = None;
        {
            let mut s = self.session.write().await;
            s.status = SessionStatus::Disconnected;
            s.error_message = None;
        }
        self.append_log("info", "session", "已断开当前联机房间")
            .await;
        self.broadcast_snapshot().await;
    }

    pub async fn generate_invite(
        &self,
        req: GenerateInviteRequest,
    ) -> Result<GenerateInviteResponse, String> {
        let session = self.session.read().await.clone();
        if session.room_name.is_empty() {
            return Err("请先创建或加入一个房间再生成邀请码".into());
        }
        let secret = if req.include_secret {
            self.active_room_secret.read().await.clone()
        } else {
            None
        };
        let peer_uris = if req.include_relays {
            session.peer_uris.clone()
        } else {
            Vec::new()
        };
        let civ6_suggested = self.civ6.lock().await.is_enabled();

        let payload = InvitePayload {
            version: 1,
            room_name: session.room_name,
            room_secret: secret,
            peer_uris,
            recommended_mode: session.mode,
            host_virtual_ip: session.host_virtual_ip,
            civ6_addon_suggested: civ6_suggested,
        };
        let invite_code = encode_invite(&payload).map_err(|e| e.to_string())?;
        Ok(GenerateInviteResponse {
            invite_code,
            payload,
        })
    }

    pub async fn add_relay(&self, input: RelayNodeInput) -> Result<RelayNode, String> {
        let uri = normalize_easytier_uri(&input.uri).map_err(|e| e.to_string())?;
        let name = if input.name.trim().is_empty() {
            uri.clone()
        } else {
            input.name.trim().to_string()
        };
        let node = RelayNode {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            uri,
            notes: input.notes.trim().to_string(),
            last_rtt_ms: None,
            reachable: None,
            created_at: Utc::now(),
        };
        {
            let mut cfg = self.persisted.write().await;
            cfg.relays.push(node.clone());
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.append_log("ok", "relay", format!("已添加自建中继节点: {}", node.name))
            .await;
        self.broadcast_snapshot().await;
        Ok(node)
    }

    pub async fn remove_relay(&self, id: &str) -> Result<(), String> {
        {
            let mut cfg = self.persisted.write().await;
            cfg.relays.retain(|r| r.id != id);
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
                .ok_or_else(|| "未找到指定的中继节点".to_string())?
        };
        let (reachable, rtt) = ping_relay_uri(&uri).await;
        let updated = {
            let mut cfg = self.persisted.write().await;
            let node = cfg
                .relays
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or_else(|| "未找到指定的中继节点".to_string())?;
            node.reachable = Some(reachable);
            node.last_rtt_ms = rtt;
            let cloned = node.clone();
            let _ = self.store.save(&cfg);
            cloned
        };
        self.append_log(
            if reachable { "ok" } else { "warn" },
            "relay",
            format!(
                "节点 {} 探测结果: {}",
                updated.name,
                if reachable {
                    format!("在线 ({:.1} ms)", rtt.unwrap_or(0.0))
                } else {
                    "连接超时/不可达".to_string()
                }
            ),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(updated)
    }

    pub async fn add_port_forward(
        &self,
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
        self.append_log(
            "info",
            "games",
            format!(
                "已添加端口映射规则: {} (本地 {} -> 房主 {})",
                rule.name, rule.local_port, rule.remote_port
            ),
        )
        .await;
        self.broadcast_snapshot().await;
        Ok(rule)
    }

    pub async fn remove_port_forward(&self, id: &str) -> Result<(), String> {
        {
            let mut cfg = self.persisted.write().await;
            cfg.port_forwards.retain(|r| r.id != id);
            self.store.save(&cfg).map_err(|e| e.to_string())?;
        }
        self.broadcast_snapshot().await;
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
        &self,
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

        let mut civ6 = self.civ6.lock().await;
        civ6.set_target_host_ip(host_ip.clone());
        if session.status == SessionStatus::Connected {
            civ6.enable(session.mode, session.role, &local_ip, &host_ip, notun_port)
                .await?;
        } else {
            // Allow pre-enabling before room connection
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
                let msg = format!("探测成功！收到房主文明6房间响应 {pkts} 包（共 {bytes} 字节），现在可切回游戏刷新局域网。");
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
}
