mod games;
mod relays;
mod rooms;
mod session;

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use chrono::Utc;
use tokio::sync::{broadcast, mpsc, Mutex, Notify, RwLock};
use tokio::task::JoinHandle;

use crate::adapters::civ6::Civ6AddonManager;
use crate::adapters::presets::{ensure_plugins_dir, load_all_game_presets};
use crate::config::{ConfigStore, PersistedConfig};
use crate::easytier::{
    cleanup_stale_runtime_configs, discover_easytier_binaries, EasyTierRunner,
};
use crate::lan_broadcast::{LanBroadcastRelay, DEFAULT_BROADCAST_PORTS};
use crate::models::{
    ActiveSessionInfo, AdapterActionSpec, AdapterSummary, AppSnapshot, BroadcastRelayStatus,
    DiagnosticReport, GamePreset, LogEntry, PeerInfo, SessionStatus, StartSessionRequest,
    UpdateInfo, UserSettings, WsEvent,
};
use crate::network::{fix_windows_firewall_for_lanlink, is_elevated_admin, run_diagnostics};
use crate::updater::{check_for_update, download_and_apply_update, ApplyUpdateResponse};

const MAX_RECENT_LOGS: usize = 200;
const MAX_LOG_FILE_BYTES: u64 = 1024 * 1024; // 1 MB rolling log file

pub struct AppState {
    pub store: Arc<ConfigStore>,
    pub easytier_dir: Option<PathBuf>,
    pub boot_nonce: String,
    pub auth_token: Option<String>,
    pub parent_pid: Option<u32>,
    pub launcher_exe: Option<PathBuf>,
    pub log_file_path: PathBuf,
    log_file_tx: mpsc::UnboundedSender<String>,
    pub persisted: RwLock<PersistedConfig>,
    save_mutex: Mutex<()>,
    pub(crate) session_op_lock: Mutex<()>,
    pub(crate) session_gen: AtomicU64,
    pub session: RwLock<ActiveSessionInfo>,
    pub active_room_secret: RwLock<Option<String>>,
    pub last_session_req: RwLock<Option<StartSessionRequest>>,
    pub peers: RwLock<Vec<PeerInfo>>,
    pub peer_vips_shared: Arc<RwLock<Vec<Ipv4Addr>>>,
    pub diagnostics: RwLock<DiagnosticReport>,
    pub runner: Mutex<Option<EasyTierRunner>>,
    pub poller_task: Mutex<Option<JoinHandle<()>>>,
    pub broadcast_relay: Mutex<Option<LanBroadcastRelay>>,
    pub(crate) broadcast_auto_disabled: AtomicBool,
    pub civ6: Mutex<Civ6AddonManager>,
    pub civ6_notun_tunnel_port: RwLock<Option<u16>>,
    pub update_info: RwLock<Option<UpdateInfo>>,
    pub logs: RwLock<VecDeque<LogEntry>>,
    log_seq: AtomicU64,
    pub ws_tx: broadcast::Sender<WsEvent>,
    pub shutdown_notify: Arc<Notify>,
}

impl AppState {
    #[cfg(test)]
    pub fn new(
        data_dir: PathBuf,
        easytier_dir: Option<PathBuf>,
        shutdown_notify: Arc<Notify>,
    ) -> Result<Arc<Self>, String> {
        Self::new_with_options(data_dir, easytier_dir, shutdown_notify, None, None, None)
    }

    pub fn new_with_options(
        data_dir: PathBuf,
        easytier_dir: Option<PathBuf>,
        shutdown_notify: Arc<Notify>,
        auth_token: Option<String>,
        parent_pid: Option<u32>,
        launcher_exe: Option<PathBuf>,
    ) -> Result<Arc<Self>, String> {
        let store =
            Arc::new(ConfigStore::new(data_dir).map_err(|e| format!("初始化配置存储失败: {e}"))?);
        cleanup_stale_runtime_configs(store.data_dir());
        let _ = ensure_plugins_dir(store.data_dir());
        let (persisted, load_warning) = store
            .load_with_warning()
            .unwrap_or_else(|e| (PersistedConfig::default(), Some(format!("加载配置失败: {e}"))));
        let (ws_tx, _) = broadcast::channel(128);
        let logs_dir = store.data_dir().join("logs");
        let _ = fs::create_dir_all(&logs_dir);
        let log_file_path = logs_dir.join("lanlink-core.log");
        let (log_file_tx, mut log_file_rx) = mpsc::unbounded_channel::<String>();

        // Lightweight background rolling file logger (non-blocking, auto-rotates at 1 MB)
        let writer_path = log_file_path.clone();
        std::thread::Builder::new()
            .name("lanlink-log-writer".to_string())
            .spawn(move || {
                while let Some(line) = log_file_rx.blocking_recv() {
                    if let Ok(meta) = fs::metadata(&writer_path) {
                        if meta.len() >= MAX_LOG_FILE_BYTES {
                            let prev = writer_path.with_extension("prev.log");
                            let _ = fs::remove_file(&prev);
                            let _ = fs::rename(&writer_path, &prev);
                        }
                    }
                    if let Ok(mut f) = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&writer_path)
                    {
                        let _ = writeln!(f, "{line}");
                    }
                }
            })
            .ok();

        let init_bins = discover_easytier_binaries(easytier_dir.as_deref());
        let init_diag = DiagnosticReport {
            is_elevated_admin: is_elevated_admin(),
            easytier_found: init_bins.core_path.is_some(),
            easytier_path: init_bins.core_path.map(|p| p.display().to_string()),
            easytier_cli_found: init_bins.cli_path.is_some(),
            log_file_path: Some(log_file_path.display().to_string()),
            ..DiagnosticReport::default()
        };

        let mut initial_logs = VecDeque::with_capacity(MAX_RECENT_LOGS);
        let mut next_log_seq = 1u64;
        if let Some(warn_msg) = load_warning {
            let now = Utc::now();
            let _ = log_file_tx.send(format!(
                "{} [WARN][config] {}",
                now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                warn_msg
            ));
            initial_logs.push_back(LogEntry {
                id: next_log_seq,
                timestamp: now,
                level: "warn".to_string(),
                source: "config".to_string(),
                message: warn_msg,
            });
            next_log_seq += 1;
        }

        let normalized_token = auth_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        Ok(Arc::new(Self {
            store,
            easytier_dir,
            boot_nonce: uuid::Uuid::new_v4().to_string(),
            auth_token: normalized_token,
            parent_pid,
            launcher_exe,
            log_file_path,
            log_file_tx,
            persisted: RwLock::new(persisted),
            save_mutex: Mutex::new(()),
            session_op_lock: Mutex::new(()),
            session_gen: AtomicU64::new(0),
            session: RwLock::new(ActiveSessionInfo::default()),
            active_room_secret: RwLock::new(None),
            last_session_req: RwLock::new(None),
            peers: RwLock::new(Vec::new()),
            peer_vips_shared: Arc::new(RwLock::new(Vec::new())),
            diagnostics: RwLock::new(init_diag),
            runner: Mutex::new(None),
            poller_task: Mutex::new(None),
            broadcast_relay: Mutex::new(None),
            broadcast_auto_disabled: AtomicBool::new(false),
            civ6: Mutex::new(Civ6AddonManager::default()),
            civ6_notun_tunnel_port: RwLock::new(None),
            update_info: RwLock::new(None),
            logs: RwLock::new(initial_logs),
            log_seq: AtomicU64::new(next_log_seq),
            ws_tx,
            shutdown_notify,
        }))
    }

    /// Persist the latest config snapshot off the async worker thread while strictly serializing
    /// writes so concurrent callers can never race or overwrite newer changes with stale snapshots.
    pub(crate) async fn save_config_snapshot(&self, _cfg: PersistedConfig) -> Result<(), String> {
        let _write_guard = self.save_mutex.lock().await;
        let latest = self.persisted.read().await.clone();
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || store.save(&latest))
            .await
            .map_err(|e| format!("后台写盘任务异常: {e}"))?
            .map_err(|e| e.to_string())
    }

    pub async fn append_log(&self, level: &str, source: &str, message: impl Into<String>) {
        let msg = message.into();
        let now = Utc::now();
        let _ = self.log_file_tx.send(format!(
            "{} [{}][{}] {}",
            now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            level.to_ascii_uppercase(),
            source,
            msg
        ));
        let entry = LogEntry {
            id: self.log_seq.fetch_add(1, Ordering::Relaxed),
            timestamp: now,
            level: level.to_string(),
            source: source.to_string(),
            message: msg,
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
        let update_info = self.update_info.read().await.clone();
        let broadcast_relay = {
            let guard = self.broadcast_relay.lock().await;
            if let Some(ref relay) = *guard {
                let count = relay.forwarded_packets.load(Ordering::Relaxed);
                let detected_games = relay.snapshot_detected_games().await;
                let activity = if !detected_games.is_empty() {
                    let names: Vec<String> = detected_games
                        .iter()
                        .map(|g| format!("{} (:{}){}", g.motd, g.remote_port, if g.local_proxy_port.is_some() { " 已自动代理" } else { "" }))
                        .collect();
                    format!("已发现局域网世界：{}", names.join("、"))
                } else if relay.failed_ports.is_empty() {
                    format!(
                        "正在转发局域网广播（端口 {:?}，已转发 {count} 包）",
                        relay.bound_ports
                    )
                } else {
                    format!(
                        "部分端口转发中（正常 {:?}，占用跳过 {:?}，已转发 {count} 包）",
                        relay.bound_ports, relay.failed_ports
                    )
                };
                BroadcastRelayStatus {
                    enabled: true,
                    ports: relay.ports.clone(),
                    bound_ports: relay.bound_ports.clone(),
                    failed_ports: relay.failed_ports.clone(),
                    forwarded_packets: count,
                    last_activity: activity,
                    detected_games,
                }
            } else {
                BroadcastRelayStatus {
                    enabled: false,
                    ports: DEFAULT_BROADCAST_PORTS.to_vec(),
                    bound_ports: Vec::new(),
                    failed_ports: Vec::new(),
                    forwarded_packets: 0,
                    last_activity: "未启用".to_string(),
                    detected_games: Vec::new(),
                }
            }
        };

        let adapters = vec![AdapterSummary {
            id: "civ6".to_string(),
            name_zh: "文明 6 (Civilization VI) 局域网适配".to_string(),
            name_en: "Civilization VI LAN Adapter".to_string(),
            description_zh: "托管 UDP 62900/62056 探房与桥接，解决跨网段搜不到房间。".to_string(),
            description_en: "Bridges UDP 62900/62056 LAN discovery across virtual LAN.".to_string(),
            enabled: civ6.enabled,
            active_mode: civ6.active_mode.clone(),
            status_text: civ6.last_activity.clone(),
            actions: vec![AdapterActionSpec {
                id: "probe".to_string(),
                label_zh: "探测房间".to_string(),
                label_en: "Probe".to_string(),
            }],
        }];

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
            adapters,
            diagnostics,
            settings: persisted.settings,
            update_info,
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
        let mut report = run_diagnostics(self.easytier_dir.as_deref()).await;
        report.log_file_path = Some(self.log_file_path.display().to_string());
        *self.diagnostics.write().await = report.clone();
        self.append_log("info", "diagnostics", "已完成网络与运行环境体检")
            .await;
        self.broadcast_snapshot().await;
        report
    }

    pub fn ensure_plugins_dir(&self) -> PathBuf {
        ensure_plugins_dir(self.store.data_dir())
    }

    pub fn all_game_presets(&self) -> Vec<GamePreset> {
        load_all_game_presets(self.store.data_dir())
    }

    pub(crate) async fn mark_config_dirty_if_connected(&self, reason: &str) {
        let mut s = self.session.write().await;
        if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting) {
            s.config_dirty_reason = Some(reason.to_string());
        }
    }

    pub async fn fix_firewall(&self) -> Result<String, String> {
        let bins = discover_easytier_binaries(self.easytier_dir.as_deref());
        let subnet_cidr = {
            let s = self.session.read().await;
            let ip_str = if !s.host_virtual_ip.is_empty() {
                s.host_virtual_ip.as_str()
            } else {
                crate::easytier::HOST_DEFAULT_VIP
            };
            let (a, b, c) = crate::easytier::parse_subnet_prefix(ip_str);
            format!("{a}.{b}.{c}.0/24")
        };
        let msg =
            fix_windows_firewall_for_lanlink(bins.core_path.as_deref(), Some(&subnet_cidr)).await?;
        self.append_log("ok", "firewall", &msg).await;
        self.broadcast_snapshot().await;
        Ok(msg)
    }

    pub async fn update_settings(&self, mut new_settings: UserSettings) -> Result<(), String> {
        if !new_settings.ui_scale.is_finite() {
            new_settings.ui_scale = 1.0;
        }
        new_settings.ui_scale = new_settings.ui_scale.clamp(0.85, 1.25);
        let (dirty_reason, cfg_clone) = {
            let mut cfg = self.persisted.write().await;
            let mut reason: Option<&str> = None;
            if cfg.settings.nickname != new_settings.nickname {
                reason = Some("联机昵称已修改");
            } else if cfg.settings.enable_kcp != new_settings.enable_kcp {
                reason = Some("KCP 弱网加速设置已变更");
            }
            cfg.settings = new_settings;
            (reason, cfg.clone())
        };
        self.save_config_snapshot(cfg_clone).await?;
        if let Some(r) = dirty_reason {
            self.mark_config_dirty_if_connected(r).await;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    pub async fn check_update(&self) -> Result<UpdateInfo, String> {
        let info = check_for_update(None).await?;
        *self.update_info.write().await = Some(info.clone());
        if info.has_update {
            self.append_log(
                "info",
                "update",
                format!(
                    "检测到新版本 v{}（当前 v{}，检测源: {}）",
                    info.latest_version, info.current_version, info.checked_via
                ),
            )
            .await;
        }
        self.broadcast_snapshot().await;
        Ok(info)
    }

    pub async fn apply_update(&self) -> Result<ApplyUpdateResponse, String> {
        let cached = self.update_info.read().await.clone();
        let info = match cached {
            Some(i) if i.has_update => i,
            _ => self.check_update().await?,
        };
        if !info.has_update {
            return Err(format!("当前已是最新版本 v{}", info.current_version));
        }
        self.append_log(
            "info",
            "update",
            format!("开始通过国内加速镜像下载 LanLink v{}...", info.latest_version),
        )
        .await;
        let res = download_and_apply_update(
            self.store.data_dir().to_path_buf(),
            info,
            None,
            self.launcher_exe.clone(),
        )
        .await?;
        self.append_log("ok", "update", &res.message).await;
        self.broadcast_snapshot().await;
        Ok(res)
    }

    pub fn request_shutdown(&self) {
        self.shutdown_notify.notify_one();
    }
}
