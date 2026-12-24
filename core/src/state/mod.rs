mod games;
mod relays;
mod rooms;
pub(crate) mod session;

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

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
    ActiveSessionEntry, ActiveSessionInfo, AdapterActionSpec, AdapterSummary, AppSnapshot,
    AutoStartStatus, BroadcastRelayStatus, DiagnosticReport, GamePreset, InstallServiceRequest,
    LogEntry, PeerInfo, PortForwardRule, PortProtocol, SessionStatus, StartSessionRequest,
    UpdateAutoStartRequest, UpdateInfo, UserSettings, WindowsServiceStatus, WsEvent,
};
use crate::network::{
    fix_windows_firewall_for_lanlink_adapter, has_linux_tun_capability, is_elevated_admin,
    run_diagnostics,
};
use crate::poke::PokeListener;
use crate::updater::{check_for_update, download_and_apply_update, ApplyUpdateResponse};
use crate::wol::WolRelayListener;

const MAX_RECENT_LOGS: usize = 200;
const MAX_LOG_FILE_BYTES: u64 = 1024 * 1024; // 1 MB rolling log file
pub const MAX_CONCURRENT_SESSIONS: usize = if cfg!(target_os = "android") { 1 } else { 4 };
pub(crate) const MAX_GAME_PRESETS: usize = 64;

/// Returns true when two port-forward protocol selectors can contend for the same local port.
pub(crate) fn protocols_overlap(a: PortProtocol, b: PortProtocol) -> bool {
    a == PortProtocol::Both || b == PortProtocol::Both || a == b
}

/// Runtime state for a single live room session (Desktop supports up to 4 concurrent slots;
/// Android is strictly single-session due to OS single-VpnService constraint).
pub(crate) struct SessionSlot {
    pub session_id: String,
    pub room_id: Option<String>,
    pub label: String,
    pub dev_name: String,
    pub gen: u64,
    pub is_ephemeral: bool,
    pub seen_expected_host: AtomicBool,
    /// Consecutive 2s polls where a direct UDP P2P peer suffered >= 15% packet loss while a relay is online.
    pub udp_p2p_loss_streak: AtomicU8,
    /// Prevents automatic UDP-loss relay fallback from re-triggering more than once per session slot.
    pub auto_relay_fallback_triggered: AtomicBool,
    pub fw_subnet_cidr: RwLock<Option<String>>,
    pub traffic_tracker: RwLock<SessionTrafficTracker>,
    pub info: RwLock<ActiveSessionInfo>,
    pub room_secret: RwLock<Option<String>>,
    pub last_req: RwLock<StartSessionRequest>,
    pub peers: RwLock<Vec<PeerInfo>>,
    pub peer_vips_shared: Arc<RwLock<Vec<Ipv4Addr>>>,
    pub runner: Mutex<Option<EasyTierRunner>>,
    pub poller_task: Mutex<Option<JoinHandle<()>>>,
    pub poke_listener: Mutex<Option<PokeListener>>,
    pub wol_listener: Mutex<Option<WolRelayListener>>,
    pub civ6_notun_tunnel_port: RwLock<Option<u16>>,
    /// Actual EasyTier No-TUN Civ6 tunnel target IP currently mapped on `civ6_notun_tunnel_port`.
    pub civ6_notun_applied_target: RwLock<Option<String>>,
    pub bound_notun_ports: RwLock<Vec<(PortProtocol, u16)>>,
    /// Per-session port forwarding rules when running an ephemeral (unsaved) room.
    pub ephemeral_port_forwards: RwLock<Vec<PortForwardRule>>,
}

/// Single source of truth for effective UDP broadcast relay ports for a room.
/// Automatically excludes Civ VI service ports (`62900..=62903`, `62056`) when Civ VI add-on is active.
pub(crate) fn effective_broadcast_ports_for_room(
    raw_ports: &[u16],
    listen_port: u16,
    civ6_active: bool,
) -> Vec<u16> {
    let mut ports = crate::config::sanitize_broadcast_ports(raw_ports, listen_port);
    if civ6_active {
        ports.retain(|&p| !crate::adapters::civ6::detector::is_civ6_service_port(p));
    }
    ports
}

/// Build preset-managed `PortForwardRule` entries for a list of preset IDs.
pub(crate) fn build_preset_port_forwards(
    game_presets: &[String],
    all_presets: &[GamePreset],
    room_id: Option<String>,
) -> Vec<PortForwardRule> {
    let mut rules = Vec::new();
    for pid in game_presets {
        if let Some(preset) = all_presets.iter().find(|p| &p.id == pid) {
            if preset.requires_special_adapter {
                continue;
            }
            for port in &preset.ports {
                let exists = rules.iter().any(|r: &PortForwardRule| {
                    r.preset_id.as_deref() == Some(pid.as_str())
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
                        room_id: room_id.clone(),
                        remote_ip: None,
                    });
                }
            }
        }
    }
    rules
}

/// Synchronize preset-managed port forwards for ONE specific room (`room_id`),
/// preserving all custom rules (`preset_id.is_none()`) and NEVER touching other rooms' rules.
pub(crate) fn sync_preset_port_forwards_for_room(
    port_forwards: &mut Vec<PortForwardRule>,
    room_id: Option<&str>,
    game_presets: &[String],
    all_presets: &[GamePreset],
) -> bool {
    let desired_set: std::collections::HashSet<&str> =
        game_presets.iter().map(|s| s.as_str()).collect();
    let before = port_forwards.len();
    port_forwards.retain(|r| {
        if r.room_id.as_deref() != room_id {
            return true;
        }
        match r.preset_id.as_deref() {
            Some(pid) => desired_set.contains(pid),
            None => true,
        }
    });
    let mut changed = port_forwards.len() != before;

    for pid in game_presets {
        if let Some(preset) = all_presets.iter().find(|p| &p.id == pid) {
            if preset.requires_special_adapter {
                continue;
            }
            for port in &preset.ports {
                let exists = port_forwards.iter().any(|r| {
                    r.room_id.as_deref() == room_id
                        && r.preset_id.as_deref() == Some(pid.as_str())
                        && r.remote_port == port.port
                        && r.protocol == port.protocol
                });
                if !exists {
                    port_forwards.push(PortForwardRule {
                        id: uuid::Uuid::new_v4().to_string(),
                        name: format!("{} ({})", preset.name_zh, port.label),
                        protocol: port.protocol,
                        local_port: port.port,
                        remote_port: port.port,
                        enabled: true,
                        preset_id: Some(preset.id.clone()),
                        room_id: room_id.map(str::to_string),
                        remote_ip: None,
                    });
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Monotonic per-session traffic accumulator: keeps session totals monotonically increasing
/// even when transient route changes (e.g. toggling FlClash/VPN) cause EasyTier to reconnect
/// a tunnel and reset per-peer counters back to 0.
#[derive(Default)]
pub(crate) struct SessionTrafficTracker {
    peer_last: HashMap<String, (u64, u64)>,
    accum_rx: u64,
    accum_tx: u64,
}

impl SessionTrafficTracker {
    pub fn reset(&mut self) {
        self.peer_last.clear();
        self.accum_rx = 0;
        self.accum_tx = 0;
    }

    pub fn update(&mut self, peers: &[PeerInfo]) -> (u64, u64) {
        let active_keys: std::collections::HashSet<String> = peers
            .iter()
            .filter(|p| !p.is_self)
            .map(|p| {
                if !p.id.is_empty() {
                    p.id.clone()
                } else {
                    format!("{}@{}", p.hostname, p.virtual_ip)
                }
            })
            .collect();

        for p in peers.iter().filter(|p| !p.is_self) {
            let key = if !p.id.is_empty() {
                p.id.clone()
            } else {
                format!("{}@{}", p.hostname, p.virtual_ip)
            };
            let (prev_rx, prev_tx) = self.peer_last.get(&key).copied().unwrap_or((0, 0));
            let delta_rx = if p.rx_bytes >= prev_rx {
                p.rx_bytes - prev_rx
            } else {
                // Underlying EasyTier tunnel reconnected and reset from 0
                p.rx_bytes
            };
            let delta_tx = if p.tx_bytes >= prev_tx {
                p.tx_bytes - prev_tx
            } else {
                p.tx_bytes
            };
            self.accum_rx = self.accum_rx.saturating_add(delta_rx);
            self.accum_tx = self.accum_tx.saturating_add(delta_tx);
            if !self.peer_last.contains_key(&key) && self.peer_last.len() >= 512 {
                // Evict departed peers first so currently-online peers are NEVER evicted & double-counted.
                self.peer_last.retain(|k, _| active_keys.contains(k));
                // Hard upper bound only against pathological >4096 simultaneous peers.
                if self.peer_last.len() >= 4096 {
                    if let Some(evict_key) = self
                        .peer_last
                        .keys()
                        .find(|k| !active_keys.contains(*k) && *k != &key)
                        .or_else(|| self.peer_last.keys().find(|k| *k != &key))
                        .cloned()
                    {
                        self.peer_last.remove(&evict_key);
                    }
                }
            }
            self.peer_last.insert(key, (p.rx_bytes, p.tx_bytes));
        }
        (self.accum_rx, self.accum_tx)
    }
}

static GLOBAL_SESSION_GEN: AtomicU64 = AtomicU64::new(0);

type DecryptedRoomsCache = Arc<RwLock<Option<(u64, Vec<crate::models::RoomProfile>)>>>;

pub struct AppState {
    pub store: Arc<ConfigStore>,
    pub easytier_dir: Option<PathBuf>,
    pub listen_port: u16,
    pub boot_nonce: String,
    pub auth_token: std::sync::RwLock<Option<String>>,
    pub parent_pid: Option<u32>,
    pub launcher_exe: Option<PathBuf>,
    pub run_mode: String,
    pub log_file_path: PathBuf,
    log_file_tx: mpsc::Sender<String>,
    pub persisted: Arc<RwLock<PersistedConfig>>,
    persisted_rev: Arc<AtomicU64>,
    decrypted_rooms_cache: DecryptedRoomsCache,
    save_mutex: Arc<Mutex<()>>,
    pub(crate) session_op_lock: Mutex<()>,
    pub(crate) firewall_op_lock: Mutex<()>,
    pub(crate) update_op_lock: Mutex<()>,
    pub(crate) relay_sync_lock: Mutex<()>,
    pub(crate) autostart_op_lock: Mutex<()>,
    pub(crate) autostart_triggered: AtomicBool,
    pub(crate) ws_connections: AtomicUsize,
    pub(crate) session_gen: AtomicU64,
    pub(crate) shutting_down: AtomicBool,
    /// Ordered list of active live session slots (up to `MAX_CONCURRENT_SESSIONS`).
    pub(crate) sessions: RwLock<Vec<Arc<SessionSlot>>>,
    /// Currently focused session ID shown in `snapshot.session` / `snapshot.peers`.
    pub(crate) focused_session_id: RwLock<Option<String>>,
    /// Preserves last error state when 0 sessions are active so the error banner stays visible.
    pub(crate) last_error_session: RwLock<Option<ActiveSessionInfo>>,
    /// Session ID currently owning the host-wide UDP broadcast relay (at most 1 room at a time).
    pub(crate) broadcast_owner_session_id: RwLock<Option<String>>,
    /// Session ID whose broadcast relay was automatically paused due to Civ VI service port overlap.
    pub(crate) suspended_broadcast_owner_session_id: RwLock<Option<String>>,
    /// Session ID currently owning the optional Civ VI adapter (at most 1 room at a time).
    pub(crate) civ6_owner_session_id: RwLock<Option<String>>,
    pub diagnostics: RwLock<DiagnosticReport>,
    pub auto_start: RwLock<AutoStartStatus>,
    pub service_status: RwLock<WindowsServiceStatus>,
    pub broadcast_relay: Mutex<Option<LanBroadcastRelay>>,
    pub civ6: Mutex<Civ6AddonManager>,
    pub(crate) poke_cooldowns: Mutex<HashMap<(String, Ipv4Addr), Instant>>,
    pub(crate) failover_cooldowns: Mutex<HashMap<String, Instant>>,
    pub(crate) crash_restarts: Mutex<HashMap<String, (u32, Instant)>>,
    /// First instant a session slot observed sustained direct-UDP packet loss above threshold.
    pub(crate) udp_p2p_loss_since: Mutex<HashMap<(String, u64), Instant>>,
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
        Self::new_with_options(
            data_dir,
            easytier_dir,
            shutdown_notify,
            None,
            None,
            None,
            17890,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_options(
        data_dir: PathBuf,
        easytier_dir: Option<PathBuf>,
        shutdown_notify: Arc<Notify>,
        auth_token: Option<String>,
        parent_pid: Option<u32>,
        launcher_exe: Option<PathBuf>,
        listen_port: u16,
    ) -> Result<Arc<Self>, String> {
        Self::new_with_mode(
            data_dir,
            easytier_dir,
            shutdown_notify,
            auth_token,
            parent_pid,
            launcher_exe,
            listen_port,
            "managed".to_string(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_mode(
        data_dir: PathBuf,
        easytier_dir: Option<PathBuf>,
        shutdown_notify: Arc<Notify>,
        auth_token: Option<String>,
        parent_pid: Option<u32>,
        launcher_exe: Option<PathBuf>,
        listen_port: u16,
        run_mode: String,
    ) -> Result<Arc<Self>, String> {
        let store =
            Arc::new(ConfigStore::new(data_dir).map_err(|e| format!("初始化配置存储失败: {e}"))?);
        cleanup_stale_runtime_configs(store.data_dir());
        let cur_installer = format!("LanLink-v{}.exe", env!("CARGO_PKG_VERSION"));
        crate::updater::cleanup_old_updates(store.data_dir(), &[cur_installer.as_str()]);
        let _ = ensure_plugins_dir(store.data_dir());
        let (persisted, load_warning) = store
            .load_with_warning()
            .map_err(|e| format!("加载配置失败: {e}"))?;
        let (ws_tx, _) = broadcast::channel(128);
        let logs_dir = store.data_dir().join("logs");
        let _ = fs::create_dir_all(&logs_dir);
        let log_file_path = logs_dir.join("lanlink-core.log");
        let (log_file_tx, mut log_file_rx) = mpsc::channel::<String>(4096);

        // Lightweight background rolling file logger (bounded queue, batched flush, auto-rotates at 1 MB)
        let writer_path = log_file_path.clone();
        std::thread::Builder::new()
            .name("lanlink-log-writer".to_string())
            .spawn(move || {
                let open_writer = || -> Option<(BufWriter<File>, u64)> {
                    let file = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&writer_path)
                        .ok()?;
                    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                    Some((BufWriter::new(file), len))
                };
                let mut active = open_writer();
                let mut batch: Vec<String> = Vec::with_capacity(64);
                while let Some(first_line) = log_file_rx.blocking_recv() {
                    batch.clear();
                    batch.push(first_line);
                    while batch.len() < 64 {
                        match log_file_rx.try_recv() {
                            Ok(next_line) => batch.push(next_line),
                            Err(_) => break,
                        }
                    }

                    for line in &batch {
                        if let Some((_, len)) = &active {
                            if *len >= MAX_LOG_FILE_BYTES {
                                active = None;
                                let prev = writer_path.with_extension("prev.log");
                                let _ = fs::remove_file(&prev);
                                let _ = fs::rename(&writer_path, &prev);
                            }
                        }
                        if active.is_none() {
                            active = open_writer();
                        }
                        if let Some((ref mut w, ref mut len)) = active {
                            if writeln!(w, "{line}").is_ok() {
                                *len = len.saturating_add(line.len() as u64 + 1);
                            } else {
                                active = None;
                            }
                        }
                    }
                    if let Some((ref mut w, _)) = active {
                        if w.flush().is_err() {
                            active = None;
                        }
                    }
                }
            })
            .ok();

        let init_bins = discover_easytier_binaries(easytier_dir.as_deref());
        let init_tun_ready = is_elevated_admin()
            || init_bins
                .core_path
                .as_deref()
                .is_some_and(has_linux_tun_capability);
        let init_diag = DiagnosticReport {
            is_elevated_admin: init_tun_ready,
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
            let _ = log_file_tx.try_send(format!(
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
                repeat_count: 1,
            });
            next_log_seq += 1;
        }

        let normalized_token = auth_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        Ok(Arc::new(Self {
            store,
            easytier_dir,
            listen_port,
            boot_nonce: uuid::Uuid::new_v4().to_string(),
            auth_token: std::sync::RwLock::new(normalized_token),
            parent_pid,
            launcher_exe,
            run_mode: run_mode.clone(),
            log_file_path,
            log_file_tx,
            persisted: Arc::new(RwLock::new(persisted)),
            persisted_rev: Arc::new(AtomicU64::new(0)),
            decrypted_rooms_cache: Arc::new(RwLock::new(None)),
            save_mutex: Arc::new(Mutex::new(())),
            session_op_lock: Mutex::new(()),
            firewall_op_lock: Mutex::new(()),
            update_op_lock: Mutex::new(()),
            relay_sync_lock: Mutex::new(()),
            autostart_op_lock: Mutex::new(()),
            autostart_triggered: AtomicBool::new(false),
            ws_connections: AtomicUsize::new(0),
            session_gen: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            sessions: RwLock::new(Vec::new()),
            focused_session_id: RwLock::new(None),
            last_error_session: RwLock::new(None),
            broadcast_owner_session_id: RwLock::new(None),
            suspended_broadcast_owner_session_id: RwLock::new(None),
            civ6_owner_session_id: RwLock::new(None),
            diagnostics: RwLock::new(init_diag),
            auto_start: RwLock::new(AutoStartStatus {
                supported: cfg!(windows),
                mode: "none".to_string(),
                ..Default::default()
            }),
            service_status: RwLock::new(WindowsServiceStatus {
                supported: cfg!(windows),
                active_in_this_core: run_mode == "service",
                run_mode,
                ..Default::default()
            }),
            broadcast_relay: Mutex::new(None),
            civ6: Mutex::new(Civ6AddonManager::default()),
            poke_cooldowns: Mutex::new(HashMap::new()),
            failover_cooldowns: Mutex::new(HashMap::new()),
            crash_restarts: Mutex::new(HashMap::new()),
            udp_p2p_loss_since: Mutex::new(HashMap::new()),
            update_info: RwLock::new(None),
            logs: RwLock::new(initial_logs),
            log_seq: AtomicU64::new(next_log_seq),
            ws_tx,
            shutdown_notify,
        }))
    }

    pub(crate) fn next_session_gen() -> u64 {
        GLOBAL_SESSION_GEN.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Returns the currently focused active session slot (falling back to the first active slot).
    pub(crate) async fn focused_slot(&self) -> Option<Arc<SessionSlot>> {
        let slots = self.sessions.read().await;
        if slots.is_empty() {
            return None;
        }
        let focused_id = self.focused_session_id.read().await.clone();
        if let Some(ref fid) = focused_id {
            if let Some(slot) = slots.iter().find(|s| &s.session_id == fid) {
                return Some(Arc::clone(slot));
            }
        }
        slots.first().cloned()
    }

    /// Find an active session slot by `session_id` (or fall back to the focused slot when `None`).
    pub(crate) async fn find_slot(&self, session_id: Option<&str>) -> Option<Arc<SessionSlot>> {
        match session_id.filter(|s| !s.trim().is_empty()) {
            Some(id) => {
                let slots = self.sessions.read().await;
                slots.iter().find(|s| s.session_id == id).cloned()
            }
            None => self.focused_slot().await,
        }
    }

    /// Persist the latest config snapshot off the async worker thread while strictly serializing
    /// writes so concurrent callers can never race or overwrite newer changes with stale snapshots.
    /// Mutate persisted config atomically and persist it off the async worker thread.
    ///
    /// The closure operates on a draft clone of the current config; if `f` returns `Err`,
    /// no in-memory change is committed and nothing is written to disk. Disk writes are
    /// serialized via `save_mutex` without holding `persisted` across `.await`.
    pub(crate) async fn mutate_persisted<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&mut PersistedConfig) -> Result<T, String>,
    {
        self.mutate_persisted_opt(|cfg| f(cfg).map(|v| (v, true)))
            .await
    }

    /// Like `mutate_persisted`, but skips disk persistence when the closure reports `changed == false`.
    /// Persists the draft to disk BEFORE publishing into in-memory `self.persisted` so readers and
    /// snapshots can never observe uncommitted state if disk persistence fails.
    pub(crate) async fn mutate_persisted_opt<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&mut PersistedConfig) -> Result<(T, bool), String>,
    {
        let write_guard = Arc::clone(&self.save_mutex).lock_owned().await;
        let mut draft = self.persisted.read().await.clone();
        let (value, changed) = f(&mut draft)?;
        if !changed {
            return Ok(value);
        }
        // Run the disk save + in-memory publish inside a spawned task that owns `write_guard` so
        // cancelling the outer HTTP request future can NEVER release `save_mutex` early or leave
        // disk and in-memory state diverged while `store.save()` finishes.
        let store = Arc::clone(&self.store);
        let persisted = Arc::clone(&self.persisted);
        let persisted_rev = Arc::clone(&self.persisted_rev);
        let decrypted_rooms_cache = Arc::clone(&self.decrypted_rooms_cache);
        let to_save = draft.clone();
        let commit_res = tokio::spawn(async move {
            let _guard = write_guard;
            tokio::task::spawn_blocking(move || store.save(&to_save))
                .await
                .map_err(|e| format!("后台写盘任务异常: {e}"))
                .and_then(|res| res.map_err(|e| e.to_string()))?;
            {
                let mut cfg = persisted.write().await;
                *cfg = draft;
                persisted_rev.fetch_add(1, Ordering::AcqRel);
                *decrypted_rooms_cache.write().await = None;
            }
            Ok::<(), String>(())
        })
        .await
        .map_err(|e| format!("持久化提交任务异常: {e}"))?;
        commit_res?;
        Ok(value)
    }

    fn should_broadcast_repeat_count(count: u32) -> bool {
        matches!(count, 1 | 2 | 5 | 10 | 20 | 50) || (count > 50 && count.is_multiple_of(50))
    }

    pub async fn append_log(&self, level: &str, source: &str, message: impl Into<String>) {
        // Bound single log line length so malformed/oversized input can never bloat WS snapshots
        let raw_msg = message.into();
        let msg = crate::models::truncate_chars(&raw_msg, 1024);
        let now = Utc::now();

        let (entry, should_broadcast_ws, should_write_disk) = {
            let mut q = self.logs.write().await;

            // Fold consecutive identical entries (and for noisy `easytier` engine logs, also fold
            // identical messages that appeared in the last 6 entries within 30 seconds).
            let fold_idx = if q
                .back()
                .is_some_and(|last| last.level == level && last.source == source && last.message == msg)
            {
                Some(q.len() - 1)
            } else if source == "easytier" {
                let start = q.len().saturating_sub(6);
                (start..q.len()).rev().find(|&idx| {
                    let e = &q[idx];
                    e.source == source
                        && e.level == level
                        && e.message == msg
                        && (now - e.timestamp).num_seconds().abs() <= 30
                })
            } else {
                None
            };

            if let Some(idx) = fold_idx {
                let e = &mut q[idx];
                e.repeat_count = e.repeat_count.saturating_add(1);
                e.timestamp = now;
                let count = e.repeat_count;
                let cloned = e.clone();
                let emit = Self::should_broadcast_repeat_count(count);
                (cloned, emit, emit)
            } else {
                if q.len() >= MAX_RECENT_LOGS {
                    // Prefer evicting the oldest routine info/ok entry so warn/error diagnostics
                    // survive long idle waits instead of being flushed out by routine chatter.
                    let evict_idx = q
                        .iter()
                        .position(|e| !matches!(e.level.as_str(), "error" | "warn"))
                        .unwrap_or(0);
                    q.remove(evict_idx);
                }
                let entry = LogEntry {
                    id: self.log_seq.fetch_add(1, Ordering::Relaxed),
                    timestamp: now,
                    level: level.to_string(),
                    source: source.to_string(),
                    message: msg.clone(),
                    repeat_count: 1,
                };
                q.push_back(entry.clone());
                (entry, true, true)
            }
        };

        if should_write_disk {
            let suffix = if entry.repeat_count > 1 {
                format!(" (×{})", entry.repeat_count)
            } else {
                String::new()
            };
            let _ = self.log_file_tx.try_send(format!(
                "{} [{}][{}] {}{}",
                now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                level.to_ascii_uppercase(),
                source,
                msg,
                suffix
            ));
        }

        if should_broadcast_ws {
            let _ = self.ws_tx.send(WsEvent::Log { entry });
        }
    }

    pub async fn clear_logs(&self) {
        self.logs.write().await.clear();
        self.broadcast_snapshot().await;
    }

    pub async fn snapshot(&self) -> AppSnapshot {
        let (persisted, rev) = {
            let cfg = self.persisted.read().await;
            let rev = self.persisted_rev.load(Ordering::Acquire);
            (cfg.clone(), rev)
        };
        let cached_rooms = {
            let guard = self.decrypted_rooms_cache.read().await;
            guard
                .as_ref()
                .filter(|(cached_rev, _)| *cached_rev == rev)
                .map(|(_, rooms)| rooms.clone())
        };
        let rooms = match cached_rooms {
            Some(rooms) => rooms,
            None => {
                let decrypted = self.store.decrypt_rooms(&persisted.rooms);
                let mut guard = self.decrypted_rooms_cache.write().await;
                if self.persisted_rev.load(Ordering::Acquire) == rev {
                    *guard = Some((rev, decrypted.clone()));
                }
                decrypted
            }
        };

        let slots = self.sessions.read().await.clone();
        let mut session_entries: Vec<ActiveSessionEntry> = Vec::with_capacity(slots.len());
        for slot in &slots {
            let info = slot.info.read().await.clone();
            let peers = slot.peers.read().await.clone();
            session_entries.push(ActiveSessionEntry {
                session_id: slot.session_id.clone(),
                room_id: slot.room_id.clone(),
                label: slot.label.clone(),
                is_ephemeral: slot.is_ephemeral,
                session: info,
                peers,
            });
        }

        let focused_id = {
            let stored_fid = self.focused_session_id.read().await.clone();
            if let Some(ref fid) = stored_fid {
                if session_entries.iter().any(|e| &e.session_id == fid) {
                    Some(fid.clone())
                } else {
                    session_entries.first().map(|e| e.session_id.clone())
                }
            } else {
                session_entries.first().map(|e| e.session_id.clone())
            }
        };

        let (session, peers) = if let Some(ref fid) = focused_id {
            if let Some(entry) = session_entries.iter().find(|e| &e.session_id == fid) {
                (entry.session.clone(), entry.peers.clone())
            } else {
                (ActiveSessionInfo::default(), Vec::new())
            }
        } else if let Some(err_sess) = self.last_error_session.read().await.clone() {
            (err_sess, Vec::new())
        } else {
            (ActiveSessionInfo::default(), Vec::new())
        };

        let diagnostics = self.diagnostics.read().await.clone();
        let recent_logs = self.logs.read().await.iter().cloned().collect();
        // Read Civ6 state + owner atomically under the single `civ6` lock to prevent torn snapshots.
        let civ6 = self.civ6.lock().await.snapshot().await;
        let civ6_owner_id = civ6.owner_session_id.clone();
        let update_info = self.update_info.read().await.clone();
        let broadcast_owner_id = self.broadcast_owner_session_id.read().await.clone();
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
                    let ports_str = relay
                        .bound_ports
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join("、");
                    format!("正在转发局域网广播（端口 {ports_str}，已转发 {count} 包）")
                } else {
                    let ok_str = relay
                        .bound_ports
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join("、");
                    let skip_str = relay
                        .failed_ports
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join("、");
                    format!("部分端口转发中（正常 {ok_str}，跳过 {skip_str}，已转发 {count} 包）")
                };
                BroadcastRelayStatus {
                    enabled: true,
                    ports: relay.ports.clone(),
                    bound_ports: relay.bound_ports.clone(),
                    failed_ports: relay.failed_ports.clone(),
                    forwarded_packets: count,
                    last_activity: activity,
                    detected_games,
                    owner_session_id: broadcast_owner_id,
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
                    owner_session_id: None,
                }
            }
        };

        let adapters = vec![AdapterSummary {
            id: "civ6".to_string(),
            name_zh: "文明 6 局域网适配".to_string(),
            name_en: "Civilization VI LAN Adapter".to_string(),
            description_zh: "自动转发文明 6 房间发现流量，解决跨网段搜不到房间。".to_string(),
            description_en: "Bridges Civ VI LAN discovery across virtual LAN.".to_string(),
            enabled: civ6.enabled,
            active_mode: civ6.active_mode.clone(),
            status_text: civ6.last_activity.clone(),
            actions: vec![AdapterActionSpec {
                id: "probe".to_string(),
                label_zh: "探测房间".to_string(),
                label_en: "Probe".to_string(),
            }],
            owner_session_id: civ6_owner_id,
        }];

        let focused_slot_ref = focused_id
            .as_deref()
            .and_then(|fid| slots.iter().find(|s| s.session_id == fid));
        let scoped_port_forwards = if let Some(slot) = focused_slot_ref {
            if let Some(ref rid) = slot.room_id {
                persisted
                    .port_forwards
                    .iter()
                    .filter(|r| r.room_id.as_deref() == Some(rid.as_str()))
                    .cloned()
                    .collect()
            } else {
                slot.ephemeral_port_forwards.read().await.clone()
            }
        } else if let Some(ref active_rid) = persisted.active_room_id {
            persisted
                .port_forwards
                .iter()
                .filter(|r| r.room_id.as_deref() == Some(active_rid.as_str()))
                .cloned()
                .collect()
        } else {
            persisted
                .port_forwards
                .iter()
                .filter(|r| r.room_id.is_none())
                .cloned()
                .collect()
        };

        AppSnapshot {
            core_version: env!("CARGO_PKG_VERSION").to_string(),
            session,
            peers,
            sessions: session_entries,
            focused_session_id: focused_id,
            supports_multi_session: cfg!(not(target_os = "android")),
            relays: persisted.relays,
            rooms,
            active_room_id: persisted.active_room_id,
            port_forwards: scoped_port_forwards,
            broadcast_relay,
            civ6,
            adapters,
            diagnostics,
            auto_start: self.auto_start.read().await.clone(),
            service_status: self.service_status.read().await.clone(),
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

    async fn any_autostart_room_is_tun(&self) -> bool {
        let cfg = self.persisted.read().await;
        cfg.settings.auto_start_room_ids.iter().any(|rid| {
            cfg.rooms
                .iter()
                .find(|r| &r.id == rid)
                .is_some_and(|r| r.mode == crate::models::NetworkMode::Tun)
        })
    }

    pub async fn refresh_autostart_status(&self) -> AutoStartStatus {
        let launcher_exe = self.launcher_exe.clone();
        let any_tun = self.any_autostart_room_is_tun().await;
        let status = tokio::task::spawn_blocking(move || {
            crate::autostart::query_autostart_status(launcher_exe.as_deref(), any_tun)
        })
        .await
        .unwrap_or_default();
        *self.auto_start.write().await = status.clone();
        status
    }

    pub async fn refresh_service_status(&self) -> WindowsServiceStatus {
        let mode = self.run_mode.clone();
        let status = tokio::task::spawn_blocking(move || {
            crate::win_service::query_windows_service_status(&mode)
        })
        .await
        .unwrap_or_default();
        *self.service_status.write().await = status.clone();
        status
    }

    pub async fn install_windows_service(
        &self,
        req: InstallServiceRequest,
    ) -> Result<(bool, String), String> {
        let _guard = self.autostart_op_lock.lock().await;
        let prev_autostart_ids = self.persisted.read().await.settings.auto_start_room_ids.clone();
        let mut updated_autostart_ids = false;
        // Persist updated auto_start_room_ids before syncing config.json into ProgramData\LanLink\data,
        // and roll back if the subsequent service installation fails.
        if let Some(raw_ids) = req.auto_start_room_ids {
            self.mutate_persisted(|cfg| {
                let mut clean = Vec::new();
                for rid in raw_ids {
                    let t = rid.trim();
                    if !t.is_empty()
                        && !clean.iter().any(|x| x == t)
                        && cfg.rooms.iter().any(|r| r.id == t)
                    {
                        clean.push(t.to_string());
                        if clean.len() >= MAX_CONCURRENT_SESSIONS {
                            break;
                        }
                    }
                }
                cfg.settings.auto_start_room_ids = clean;
                Ok(())
            })
            .await?;
            updated_autostart_ids = true;
        }

        let data_dir = self.store.data_dir().to_path_buf();
        let easytier_dir = self.easytier_dir.clone();
        let elevated = is_elevated_admin();
        let run_mode = self.run_mode.clone();
        let install_res = tokio::task::spawn_blocking(move || {
            crate::win_service::install_or_upgrade_windows_service(
                &data_dir,
                easytier_dir.as_deref(),
                elevated,
                &run_mode,
            )
        })
        .await
        .map_err(|e| format!("安装 Windows 系统服务任务异常: {e}"))
        .and_then(|r| r);

        let (needs_handoff, msg) = match install_res {
            Ok(v) => v,
            Err(err) => {
                if updated_autostart_ids {
                    let _ = self
                        .mutate_persisted(|cfg| {
                            cfg.settings.auto_start_room_ids = prev_autostart_ids.clone();
                            Ok(())
                        })
                        .await;
                }
                return Err(err);
            }
        };

        if !needs_handoff {
            let _ = self.refresh_autostart_status().await;
            let _ = self.refresh_service_status().await;
        }
        self.append_log("ok", "service", &msg).await;
        self.broadcast_snapshot().await;
        Ok((needs_handoff, msg))
    }

    pub async fn uninstall_windows_service(&self) -> Result<(bool, String), String> {
        let _guard = self.autostart_op_lock.lock().await;
        let data_dir = self.store.data_dir().to_path_buf();
        let elevated = is_elevated_admin();
        let run_mode = self.run_mode.clone();
        let (needs_handoff, msg) = tokio::task::spawn_blocking(move || {
            crate::win_service::uninstall_windows_service(&data_dir, elevated, &run_mode)
        })
        .await
        .map_err(|e| format!("卸载 Windows 系统服务任务异常: {e}"))??;

        let _ = self.refresh_service_status().await;
        self.append_log("info", "service", &msg).await;
        self.broadcast_snapshot().await;
        Ok((needs_handoff, msg))
    }

    pub async fn configure_autostart(
        &self,
        req: UpdateAutoStartRequest,
    ) -> Result<AutoStartStatus, String> {
        let _guard = self.autostart_op_lock.lock().await;
        let (clean_room_ids, any_tun) = {
            let cfg = self.persisted.read().await;
            let mut ids: Vec<String> = Vec::new();
            for rid in req.room_ids {
                let trimmed = rid.trim();
                if trimmed.is_empty() || ids.iter().any(|x| x == trimmed) {
                    continue;
                }
                if cfg.rooms.iter().any(|r| r.id == trimmed) {
                    ids.push(trimmed.to_string());
                    if ids.len() >= MAX_CONCURRENT_SESSIONS {
                        break;
                    }
                }
            }
            let any_tun = ids.iter().any(|rid| {
                cfg.rooms
                    .iter()
                    .find(|r| &r.id == rid)
                    .is_some_and(|r| r.mode == crate::models::NetworkMode::Tun)
            });
            (ids, any_tun)
        };

        // In Windows Service mode, updating room selection updates persisted config directly
        // without creating a duplicate Registry / Task Scheduler logon entry!
        if self.run_mode == "service" {
            let clean_ids_save = clean_room_ids.clone();
            self.mutate_persisted(|cfg| {
                cfg.settings.auto_start_room_ids = clean_ids_save;
                Ok(())
            })
            .await?;
            let status = self.refresh_autostart_status().await;
            self.append_log(
                "ok",
                "service",
                format!(
                    "已更新 Windows 系统服务开机自连房间（共 {} 个）",
                    clean_room_ids.len()
                ),
            )
            .await;
            self.broadcast_snapshot().await;
            return Ok(status);
        }

        let launcher_exe = self.launcher_exe.clone();
        let data_dir = self.store.data_dir().to_path_buf();
        let elevated = is_elevated_admin();
        let prefer_elevated = req.prefer_elevated || (any_tun && elevated);
        let enable = req.enabled;
        let silent = req.silent;
        let headless = req.headless;

        let status = tokio::task::spawn_blocking(move || {
            crate::autostart::apply_autostart_os(
                enable,
                silent,
                headless,
                prefer_elevated,
                elevated,
                launcher_exe.as_deref(),
                &data_dir,
                any_tun,
            )
        })
        .await
        .map_err(|e| format!("配置开机自启任务异常: {e}"))??;

        let status_enabled = status.enabled;
        let clean_ids_save = clean_room_ids.clone();
        self.mutate_persisted(|cfg| {
            cfg.settings.auto_start_on_boot = status_enabled;
            cfg.settings.auto_start_silent = silent;
            cfg.settings.auto_start_headless = headless;
            cfg.settings.auto_start_room_ids = clean_ids_save;
            Ok(())
        })
        .await?;
        *self.auto_start.write().await = status.clone();

        let msg = if status.enabled {
            let mode_label = if status.mode == "task_scheduler" {
                "管理员计划任务（免 UAC 弹窗）"
            } else {
                "系统登录启动项"
            };
            let style_label = if headless {
                "纯无头后台"
            } else if silent {
                "静默托盘"
            } else {
                "显示窗口"
            };
            format!(
                "已开启开机自启（{}，{}，自连 {} 个房间）",
                mode_label,
                style_label,
                clean_room_ids.len()
            )
        } else {
            "已关闭开机自启".to_string()
        };
        self.append_log("ok", "autostart", msg).await;
        self.broadcast_snapshot().await;
        Ok(status)
    }

    /// Triggered once by desktop GUI when launched with `--autostart`.
    /// Connects configured saved rooms in background with a brief network-settle delay & 1 retry.
    pub async fn run_autostart_rooms(self: &Arc<Self>) -> Result<usize, String> {
        if self.autostart_triggered.swap(true, Ordering::SeqCst) {
            return Ok(0);
        }
        let targets: Vec<(String, String, crate::models::NetworkMode)> = {
            let cfg = self.persisted.read().await;
            let mut out = Vec::new();
            for rid in &cfg.settings.auto_start_room_ids {
                if let Some(room) = cfg.rooms.iter().find(|r| &r.id == rid) {
                    out.push((room.id.clone(), room.label.clone(), room.mode));
                    if out.len() >= MAX_CONCURRENT_SESSIONS {
                        break;
                    }
                }
            }
            out
        };
        if targets.is_empty() {
            return Ok(0);
        }
        let count = targets.len();
        self.append_log(
            "info",
            "autostart",
            format!("检测到开机自启启动，即将自动连接 {count} 个预设房间..."),
        )
        .await;
        let state = Arc::clone(self);
        tokio::spawn(async move {
            // Brief settle delay so Windows Wi-Fi / DHCP settles right after logon
            tokio::time::sleep(std::time::Duration::from_millis(1800)).await;
            let is_elevated =
                is_elevated_admin() || state.diagnostics.read().await.is_elevated_admin;
            let mut connected = 0usize;
            for (rid, label, mode) in targets {
                if state.is_shutting_down() {
                    break;
                }
                if mode == crate::models::NetworkMode::Tun && !is_elevated {
                    state
                        .append_log(
                            "warn",
                            "autostart",
                            format!(
                                "开机自连跳过房间「{label}」：该房间为 TUN 模式，请在设置中升级为「计划任务」开机自启以实现无感自连"
                            ),
                        )
                        .await;
                    state.broadcast_snapshot().await;
                    continue;
                }
                let concurrent = connected > 0;
                match state.start_active_room(Some(&rid), concurrent).await {
                    Ok(_) => {
                        connected += 1;
                        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                    }
                    Err(first_err) => {
                        let retry_delays_secs = [5u64, 10, 20];
                        let mut last_err = first_err;
                        let mut ok_connected = false;
                        for (idx, delay_s) in retry_delays_secs.iter().enumerate() {
                            state
                                .append_log(
                                    "warn",
                                    "autostart",
                                    format!(
                                        "开机自连房间「{label}」失败（{last_err}），{delay_s} 秒后重试（第 {}/{} 次）...",
                                        idx + 1,
                                        retry_delays_secs.len()
                                    ),
                                )
                                .await;
                            tokio::time::sleep(std::time::Duration::from_secs(*delay_s)).await;
                            if state.is_shutting_down() {
                                break;
                            }
                            match state.start_active_room(Some(&rid), connected > 0).await {
                                Ok(_) => {
                                    connected += 1;
                                    ok_connected = true;
                                    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                                    break;
                                }
                                Err(e) => {
                                    last_err = e;
                                }
                            }
                        }
                        if !ok_connected && !state.is_shutting_down() {
                            state
                                .append_log(
                                    "error",
                                    "autostart",
                                    format!("开机自连房间「{label}」多次重试后仍失败：{last_err}"),
                                )
                                .await;
                            state.broadcast_snapshot().await;
                        }
                    }
                }
            }
        });
        Ok(count)
    }

    pub async fn refresh_diagnostics(&self) -> DiagnosticReport {
        let mut report = run_diagnostics(self.easytier_dir.as_deref()).await;
        report.log_file_path = Some(self.log_file_path.display().to_string());
        *self.diagnostics.write().await = report.clone();
        let _ = self.refresh_autostart_status().await;
        let _ = self.refresh_service_status().await;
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
        let slots = self.sessions.read().await.clone();
        for slot in slots {
            let mut s = slot.info.write().await;
            if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting) {
                s.config_dirty_reason = Some(reason.to_string());
            }
        }
    }

    pub async fn fix_firewall(&self) -> Result<String, String> {
        let _fw_guard = self.firewall_op_lock.lock().await;
        let bins = discover_easytier_binaries(self.easytier_dir.as_deref());
        let active_tun_targets: Vec<(String, String, Arc<SessionSlot>)> = {
            let slots = self.sessions.read().await.clone();
            let mut out = Vec::new();
            for slot in slots {
                let s = slot.info.read().await;
                if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting)
                    && s.mode == crate::models::NetworkMode::Tun
                {
                    let ip_str = if !s.host_virtual_ip.is_empty() {
                        s.host_virtual_ip.as_str()
                    } else {
                        crate::easytier::HOST_DEFAULT_VIP
                    };
                    let (a, b, c) = crate::easytier::parse_subnet_prefix(ip_str);
                    out.push((format!("{a}.{b}.{c}.0/24"), slot.dev_name.clone(), Arc::clone(&slot)));
                }
            }
            out
        };

        let mut msgs = Vec::new();
        if active_tun_targets.is_empty() {
            let msg = fix_windows_firewall_for_lanlink_adapter(
                bins.core_path.as_deref(),
                None,
                "LanLink",
            )
            .await?;
            // No active TUN session: apply EasyTier binary rule & LanLink adapter metric only (no orphan default subnet rule).
            msgs.push(msg);
        } else {
            for (cidr, dev, slot) in active_tun_targets {
                let msg = fix_windows_firewall_for_lanlink_adapter(
                    bins.core_path.as_deref(),
                    Some(&cidr),
                    &dev,
                )
                .await?;
                // Re-check the live slot by (session_id, gen) and confirm it is still the same
                // active TUN subnet before publishing `fw_subnet_cidr`; otherwise clean up the
                // orphan rule immediately when no other active TUN session uses this subnet.
                let current_slot = self
                    .sessions
                    .read()
                    .await
                    .iter()
                    .find(|x| x.session_id == slot.session_id && x.gen == slot.gen)
                    .cloned();
                let still_current = if let Some(cur) = current_slot {
                    let s = cur.info.read().await;
                    if matches!(s.status, SessionStatus::Connected | SessionStatus::Starting)
                        && s.mode == crate::models::NetworkMode::Tun
                    {
                        let ip_str = if !s.host_virtual_ip.is_empty() {
                            s.host_virtual_ip.as_str()
                        } else {
                            crate::easytier::HOST_DEFAULT_VIP
                        };
                        let (a, b, c) = crate::easytier::parse_subnet_prefix(ip_str);
                        format!("{a}.{b}.{c}.0/24") == cidr
                    } else {
                        false
                    }
                } else {
                    false
                };
                if still_current {
                    *slot.fw_subnet_cidr.write().await = Some(cidr.clone());
                } else {
                    let used_elsewhere = self
                        .any_active_tun_uses_subnet(&cidr, Some(&slot.session_id))
                        .await;
                    if !used_elsewhere {
                        crate::network::cleanup_windows_virtual_lan_firewall_rule_for(Some(&cidr))
                            .await;
                    }
                }
                msgs.push(msg);
            }
        }
        drop(_fw_guard);

        let joined = msgs.join("；");
        self.append_log("ok", "firewall", &joined).await;
        self.broadcast_snapshot().await;
        Ok(joined)
    }

    pub fn current_auth_token(&self) -> Option<String> {
        self.auth_token
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    #[allow(dead_code)]
    pub fn update_auth_token(&self, token: Option<String>) {
        let normalized = token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        let mut guard = self.auth_token.write().unwrap_or_else(|e| e.into_inner());
        // Never silently downgrade an authenticated core instance back to unauthenticated.
        if normalized.is_none() && guard.is_some() {
            return;
        }
        *guard = normalized;
    }

    pub async fn update_settings(&self, mut new_settings: UserSettings) -> Result<(), String> {
        let nick = new_settings.nickname.trim().to_string();
        if nick.is_empty() || nick.chars().count() > 32 {
            return Err("联机昵称长度需在 1~32 个字符之间".into());
        }
        if crate::models::has_forbidden_control_or_format_chars(&nick) {
            return Err("联机昵称不能包含控制字符或隐藏格式字符".into());
        }
        new_settings.nickname = nick;
        if new_settings.relay_feed_url.len() > 512
            || crate::models::has_forbidden_control_or_format_chars(&new_settings.relay_feed_url)
        {
            return Err("公共节点源地址格式无效或过长".into());
        }
        if !new_settings.ui_scale.is_finite() {
            new_settings.ui_scale = 1.0;
        }
        new_settings.ui_scale = new_settings.ui_scale.clamp(0.85, 1.25);
        new_settings.language = if new_settings.language.trim().eq_ignore_ascii_case("en") {
            "en".to_string()
        } else {
            "zh".to_string()
        };
        // Keep KCP and QUIC mutually exclusive in persisted config (QUIC takes precedence).
        if new_settings.enable_quic_proxy {
            new_settings.enable_kcp = false;
        }
        if let Some(lp) = new_settings.listen_port {
            if lp < 1024
                || lp == self.listen_port
                || lp == 1900
                || lp == 5353
                || lp == crate::poke::POKE_UDP_PORT
                || lp == crate::wol::WOL_UDP_PORT
            {
                return Err(format!(
                    "固定监听端口 {lp} 不可用（请选择 1024~65535 且避开系统与 LanLink 保留端口）"
                ));
            }
        }
        if let Some(m) = new_settings.mtu {
            if !(1200..=1420).contains(&m) {
                return Err("自定义 MTU 需在 1200~1420 之间（推荐 1360 或 1280）".into());
            }
        }
        let was_pro_mode = self.persisted.read().await.settings.pro_mode;
        let switched_to_simple = !new_settings.pro_mode;
        let switched_to_pro = new_settings.pro_mode && !was_pro_mode;
        let dirty_reason = self
            .mutate_persisted(|cfg| {
                let mut reason: Option<&'static str> = None;
                if cfg.settings.pro_mode != new_settings.pro_mode {
                    reason = Some(if new_settings.pro_mode {
                        "已切换为专业组网模式，点击重连立即启用专业配置"
                    } else {
                        "已切回简洁联机模式，点击重连恢复纯净默认配置"
                    });
                } else if cfg.settings.nickname != new_settings.nickname {
                    reason = Some("联机昵称已修改");
                } else if cfg.settings.enable_kcp != new_settings.enable_kcp
                    || cfg.settings.enable_quic_proxy != new_settings.enable_quic_proxy
                {
                    reason = Some("弱网加速协议已变更");
                } else if cfg.settings.latency_first != new_settings.latency_first {
                    reason = Some("延迟优先路由设置已变更");
                } else if new_settings.pro_mode
                    && (cfg.settings.use_smoltcp != new_settings.use_smoltcp
                        || cfg.settings.listen_port != new_settings.listen_port
                        || cfg.settings.mtu != new_settings.mtu)
                {
                    reason = Some("专业网络传输参数已变更");
                }
                // Preserve OS-managed autostart toggle flags when generic settings (nickname/theme/scale)
                // are saved, while honoring validated `auto_start_room_ids` pre-selection even when OS
                // autostart is currently disabled.
                new_settings.auto_start_on_boot = cfg.settings.auto_start_on_boot;
                new_settings.auto_start_silent = cfg.settings.auto_start_silent;
                new_settings.auto_start_headless = cfg.settings.auto_start_headless;
                let mut valid_auto_rooms: Vec<String> = Vec::new();
                for rid in &new_settings.auto_start_room_ids {
                    let trimmed = rid.trim();
                    if !trimmed.is_empty()
                        && cfg.rooms.iter().any(|r| r.id == trimmed)
                        && !valid_auto_rooms.iter().any(|x| x == trimmed)
                    {
                        valid_auto_rooms.push(trimmed.to_string());
                        if valid_auto_rooms.len() >= crate::state::MAX_CONCURRENT_SESSIONS {
                            break;
                        }
                    }
                }
                new_settings.auto_start_room_ids = valid_auto_rooms;
                cfg.settings = new_settings;
                Ok(reason)
            })
            .await?;
        if switched_to_simple {
            let _op_guard = self.session_op_lock.lock().await;
            let slots = self.sessions.read().await.clone();
            for slot in slots {
                if let Some(wol) = slot.wol_listener.lock().await.take() {
                    wol.stop();
                }
                {
                    let mut lr = slot.last_req.write().await;
                    lr.allow_wol_relay = false;
                    lr.wol_allowed_macs = None;
                }
                {
                    let mut info = slot.info.write().await;
                    info.discovered_routes.clear();
                    info.allow_wol_relay = false;
                }
            }
        } else if switched_to_pro {
            // Simple -> Pro transition: rehydrate live slots from the saved room so the next
            // hot-reload picks up Pro fields without overriding explicit per-call disables later.
            let _op_guard = self.session_op_lock.lock().await;
            let rooms = self.persisted.read().await.rooms.clone();
            let slots = self.sessions.read().await.clone();
            for slot in slots {
                let Some(ref rid) = slot.room_id else {
                    continue;
                };
                let Some(room) = rooms.iter().find(|r| &r.id == rid) else {
                    continue;
                };
                let stored_secret = self
                    .store
                    .decrypt_secret(&room.encrypted_secret)
                    .ok();
                let mut lr = slot.last_req.write().await;
                let identity_ok = lr.room_name == room.room_name
                    && lr.role == room.role
                    && stored_secret
                        .as_deref()
                        .is_some_and(|secret| secret == lr.room_secret.trim());
                if !identity_ok {
                    continue;
                }
                if lr.virtual_ip_override.is_none() {
                    lr.virtual_ip_override = room.local_virtual_ip.clone();
                }
                if lr.proxy_networks.is_empty() && !room.proxy_networks.is_empty() {
                    lr.proxy_networks = room.proxy_networks.clone();
                }
                if lr.accept_routes.is_empty() && !room.accept_routes.is_empty() {
                    lr.accept_routes = room.accept_routes.clone();
                }
                if !lr.allow_wol_relay && room.allow_wol_relay {
                    lr.allow_wol_relay = true;
                }
                if lr.allow_wol_relay
                    && room.wol_whitelist_only
                    && lr.wol_allowed_macs.is_none()
                {
                    lr.wol_allowed_macs = Some(
                        room.wol_devices.iter().map(|d| d.mac.clone()).collect(),
                    );
                }
            }
        }
        if let Some(r) = dirty_reason {
            self.mark_config_dirty_if_connected(r).await;
        }
        self.broadcast_snapshot().await;
        Ok(())
    }

    /// Collect active live LanLink TUN session `/24` networks so physical LAN conflict detection
    /// excludes only genuine active LanLink virtual interfaces while protecting real physical `10.144.*` LANs.
    pub(crate) async fn live_tun_subnets(&self) -> Vec<crate::network::Ipv4Network> {
        let mut nets = Vec::new();
        for s in self.sessions.read().await.iter() {
            let info = s.info.read().await;
            if info.mode == crate::models::NetworkMode::Tun {
                let ip_src = if !info.host_virtual_ip.is_empty() {
                    info.host_virtual_ip.as_str()
                } else {
                    info.virtual_ip.as_str()
                };
                if !ip_src.is_empty() {
                    let (a, b, c) = crate::easytier::parse_subnet_prefix(ip_src);
                    nets.push(crate::network::Ipv4Network::from_prefix(
                        Ipv4Addr::new(a, b, c, 1),
                        24,
                    ));
                }
            }
        }
        nets
    }

    /// Export saved rooms, custom relay nodes, per-room port forwards, and portable preferences
    /// into a passphrase-encrypted `LLBAK1:...` envelope suitable for cross-device migration.
    pub async fn export_encrypted_backup(
        &self,
        passphrase: String,
    ) -> Result<crate::backup::ExportBackupResponse, String> {
        crate::backup::validate_passphrase(&passphrase)?;
        let cfg = self.persisted.read().await.clone();

        let mut rooms = Vec::with_capacity(cfg.rooms.len());
        let mut undecryptable_rooms: Vec<String> = Vec::new();
        for stored in &cfg.rooms {
            let room_secret = match self.store.decrypt_secret(&stored.encrypted_secret) {
                Ok(secret) if !secret.trim().is_empty() => secret,
                _ => {
                    tracing::warn!(
                        "导出备份时发现无法解密或密码为空的房间 `{}` ({})",
                        stored.label,
                        stored.id
                    );
                    undecryptable_rooms.push(stored.label.clone());
                    continue;
                }
            };
            rooms.push(crate::models::RoomProfile {
                id: stored.id.clone(),
                label: stored.label.clone(),
                role: stored.role,
                mode: stored.mode,
                room_name: stored.room_name.clone(),
                room_secret,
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
            });
        }
        if !undecryptable_rooms.is_empty() {
            return Err(format!(
                "以下房间密钥损坏或无法解密，已拒绝生成不完整备份（请先编辑重置密码或删除这些房间）：{}",
                undecryptable_rooms.join("、")
            ));
        }
        // Only export user-added private/custom relays (never synced public feed relays, which have
        // `is_public == true` and are re-synced automatically via `portable_settings.relay_feed_url`).
        let custom_relays: Vec<crate::models::RelayNode> = cfg
            .relays
            .iter()
            .filter(|r| !r.is_builtin && !r.is_public)
            .cloned()
            .collect();
        let port_forwards = cfg.port_forwards.clone();
        let portable_settings = crate::backup::PortableBackupSettings::from(&cfg.settings);

        let rooms_count = rooms.len();
        let custom_relays_count = custom_relays.len();
        let port_forwards_count = port_forwards.len();
        if rooms_count > 64 {
            return Err(format!(
                "当前保存房间数 ({rooms_count}) 超过备份导出上限 (64)，请清理冗余房间后再导出"
            ));
        }
        if custom_relays_count > 64 {
            return Err(format!(
                "当前自定义节点数 ({custom_relays_count}) 超过备份导出上限 (64)，请清理后再导出"
            ));
        }
        if port_forwards_count > 128 {
            return Err(format!(
                "当前端口转发规则数 ({port_forwards_count}) 超过备份导出上限 (128)，请清理后再导出"
            ));
        }

        let payload = crate::backup::BackupPayloadV1 {
            version: 1,
            exported_at: Utc::now().to_rfc3339(),
            source_app_version: env!("CARGO_PKG_VERSION").to_string(),
            rooms,
            custom_relays,
            port_forwards,
            settings: portable_settings,
        };

        let blob = tokio::task::spawn_blocking(move || {
            crate::backup::seal_backup(&payload, &passphrase)
        })
        .await
        .map_err(|e| format!("加密任务中断: {e}"))??;

        let filename = format!("LanLink-backup-{}.llbak", Utc::now().format("%Y%m%d-%H%M%S"));
        self.append_log(
            "info",
            "backup",
            format!(
                "已生成加密配置备份（房间 {rooms_count} 个 / 自定义节点 {custom_relays_count} 个 / 端口规则 {port_forwards_count} 条）"
            ),
        )
        .await;

        Ok(crate::backup::ExportBackupResponse {
            format: "lanlink-backup-v1".to_string(),
            filename,
            blob,
            rooms_count,
            custom_relays_count,
            port_forwards_count,
        })
    }

    /// Decrypt, validate, and import a passphrase-encrypted `LLBAK1:...` backup.
    pub async fn import_encrypted_backup(
        &self,
        req: crate::backup::ImportBackupRequest,
    ) -> Result<crate::backup::ImportBackupResponse, String> {
        let mode = req.mode.trim().to_ascii_lowercase();
        let replace_mode = match mode.as_str() {
            "" | "merge" => false,
            "replace" => true,
            other => return Err(format!("不支持的导入模式: {other}（仅支持 merge / replace）")),
        };
        let passphrase = req.passphrase;
        let blob = req.blob;
        let payload = tokio::task::spawn_blocking(move || {
            crate::backup::open_backup(&blob, &passphrase)
        })
        .await
        .map_err(|e| format!("解密任务中断: {e}"))??;

        if payload.rooms.len() > 64 {
            return Err("备份包含的房间数量超过上限（最多 64 个）".into());
        }
        if payload.custom_relays.len() > 64 {
            return Err("备份包含的自定义节点数量超过上限（最多 64 个）".into());
        }
        if payload.port_forwards.len() > 128 {
            return Err("备份包含的端口转发规则超过上限（最多 128 条）".into());
        }

        // Pre-validate every room, relay, and port forward before mutating persisted state.
        let mut sanitized_rooms: Vec<(String, crate::models::StoredRoomProfile, String, String)> =
            Vec::with_capacity(payload.rooms.len());
        for raw_room in &payload.rooms {
            let room_name = raw_room.room_name.trim().to_string();
            let room_secret = raw_room.room_secret.trim().to_string();
            if room_name.is_empty()
                || room_name.chars().count() > 64
                || room_name.len() > 250
                || room_secret.is_empty()
                || room_secret.chars().count() > 128
                || room_secret.len() > 250
                || crate::models::has_forbidden_control_or_format_chars(&room_name)
                || crate::models::has_forbidden_control_or_format_chars(&room_secret)
            {
                return Err(format!("备份中的房间 `{}` 凭据格式无效", raw_room.label));
            }
            let label = if raw_room.label.trim().is_empty() {
                room_name.clone()
            } else {
                raw_room.label.trim().to_string()
            };
            if label.chars().count() > 64
                || label.len() > 250
                || crate::models::has_forbidden_control_or_format_chars(&label)
            {
                return Err("备份中的房间名称格式无效".into());
            }

            let mut peer_uris = Vec::new();
            for u in &raw_room.peer_uris {
                if peer_uris.len() >= 16 {
                    break;
                }
                if !u.trim().is_empty() {
                    peer_uris.push(
                        crate::config::normalize_easytier_uri(u).map_err(|e| e.to_string())?,
                    );
                }
            }
            let host_vip = raw_room
                .host_virtual_ip
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let ip: std::net::Ipv4Addr = s
                        .parse()
                        .map_err(|_| format!("备份房间 `{label}` 的房主虚拟 IP 无效: {s}"))?;
                    if !ip.is_private() || crate::network::is_proxy_fake_ipv4(ip) {
                        return Err(format!("备份房间 `{label}` 的房主虚拟 IP 必须是私有内网地址"));
                    }
                    if ip.octets()[3] == 0 || ip.octets()[3] == 255 {
                        return Err(format!(
                            "备份房间 `{label}` 的房主虚拟 IP 末位不能为 0 或 255: {s}"
                        ));
                    }
                    Ok::<String, String>(ip.to_string())
                })
                .transpose()?;
            let local_vip = raw_room
                .local_virtual_ip
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let ip: std::net::Ipv4Addr = s
                        .parse()
                        .map_err(|_| format!("备份房间 `{label}` 的固定虚拟 IP 无效: {s}"))?;
                    if !ip.is_private() || crate::network::is_proxy_fake_ipv4(ip) {
                        return Err(format!("备份房间 `{label}` 的固定虚拟 IP 必须是私有内网地址"));
                    }
                    if ip.octets()[3] == 0 || ip.octets()[3] == 255 {
                        return Err(format!(
                            "备份房间 `{label}` 的固定虚拟 IP 末位不能为 0 或 255: {s}"
                        ));
                    }
                    Ok::<String, String>(ip.to_string())
                })
                .transpose()?;
            if let (Some(ref h), Some(ref l)) = (&host_vip, &local_vip) {
                let h_ip: std::net::Ipv4Addr = h
                    .parse()
                    .map_err(|_| format!("备份房间 `{label}` 的房主虚拟 IP 无效"))?;
                let l_ip: std::net::Ipv4Addr = l
                    .parse()
                    .map_err(|_| format!("备份房间 `{label}` 的固定虚拟 IP 无效"))?;
                if h_ip == l_ip {
                    return Err(format!(
                        "备份房间 `{label}` 的固定虚拟 IP 不能与房主虚拟 IP 相同"
                    ));
                }
                let ho = h_ip.octets();
                let lo = l_ip.octets();
                if ho[0] != lo[0] || ho[1] != lo[1] || ho[2] != lo[2] {
                    return Err(format!(
                        "备份房间 `{label}` 的固定虚拟 IP 必须与房主虚拟 IP 在同一 /24 网段"
                    ));
                }
            }

            let mut proxy_networks = Vec::new();
            for pn in &raw_room.proxy_networks {
                if proxy_networks.len() >= 8 {
                    break;
                }
                let (_, p_prefix, norm_cidr) =
                    crate::network::validate_private_cidr_or_host_ip(&pn.cidr, 16, 32)?;
                let norm_mapped = match pn
                    .mapped_cidr
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(m) => {
                        let (_, m_prefix, m_norm) =
                            crate::network::validate_private_cidr_or_host_ip(m, 16, 32)?;
                        if m_prefix != p_prefix {
                            return Err(format!(
                                "备份房间 `{label}` 的子网映射前缀不一致: {norm_cidr} -> {m_norm}"
                            ));
                        }
                        if m_norm == norm_cidr {
                            None
                        } else {
                            Some(m_norm)
                        }
                    }
                    None => None,
                };
                if !proxy_networks
                    .iter()
                    .any(|x: &crate::models::ProxyNetworkRule| x.cidr == norm_cidr)
                {
                    proxy_networks.push(crate::models::ProxyNetworkRule {
                        cidr: norm_cidr,
                        mapped_cidr: norm_mapped,
                    });
                }
            }

            let mut accept_routes = Vec::new();
            for ar in &raw_room.accept_routes {
                if accept_routes.len() >= 16 {
                    break;
                }
                let (_, _, norm) = crate::network::validate_private_cidr_or_host_ip(ar, 12, 32)?;
                if !accept_routes.contains(&norm) {
                    accept_routes.push(norm);
                }
            }

            let mut wol_devices = Vec::new();
            for wd in &raw_room.wol_devices {
                if wol_devices.len() >= 16 {
                    break;
                }
                let (_, norm_mac) = crate::wol::parse_and_normalize_mac(&wd.mac)?;
                let dev_name = wd.name.trim().to_string();
                if dev_name.is_empty()
                    || dev_name.chars().count() > 48
                    || crate::models::has_forbidden_control_or_format_chars(&dev_name)
                {
                    continue;
                }
                let relay_ip = wd
                    .relay_ip
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
                    .filter(|ip| ip.is_private())
                    .map(|ip| ip.to_string());
                wol_devices.push(crate::models::WolDevice {
                    id: if wd.id.trim().is_empty() {
                        uuid::Uuid::new_v4().to_string()
                    } else {
                        wd.id.clone()
                    },
                    name: dev_name,
                    mac: norm_mac,
                    relay_ip,
                });
            }

            let broadcast_ports =
                crate::config::sanitize_broadcast_ports(&raw_room.broadcast_ports, self.listen_port);

            let encrypted_secret = self
                .store
                .encrypt_secret(&room_secret)
                .map_err(|e| e.to_string())?;
            let raw_id_trimmed = raw_room.id.trim();
            let orig_id = if !raw_id_trimmed.is_empty()
                && raw_id_trimmed.len() <= 64
                && raw_id_trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                raw_id_trimmed.to_string()
            } else {
                uuid::Uuid::new_v4().to_string()
            };
            let stored = crate::models::StoredRoomProfile {
                id: orig_id.clone(),
                label,
                role: raw_room.role,
                mode: raw_room.mode,
                room_name: room_name.clone(),
                encrypted_secret,
                peer_uris,
                use_public_relays: raw_room.use_public_relays,
                civ6_addon: raw_room.civ6_addon,
                broadcast_relay: raw_room.broadcast_relay,
                broadcast_ports,
                game_presets: raw_room
                    .game_presets
                    .iter()
                    .take(MAX_GAME_PRESETS)
                    .cloned()
                    .collect(),
                host_virtual_ip: host_vip,
                local_virtual_ip: local_vip,
                proxy_networks,
                accept_routes,
                allow_wol_relay: raw_room.allow_wol_relay,
                wol_whitelist_only: raw_room.wol_whitelist_only,
                wol_devices,
                updated_at: Utc::now(),
            };
            sanitized_rooms.push((orig_id, stored, room_name, room_secret));
        }

        let mut sanitized_relays: Vec<crate::models::RelayNode> = Vec::new();
        for rel in &payload.custom_relays {
            if rel.is_builtin {
                continue;
            }
            let norm_uri = match crate::config::normalize_easytier_uri(&rel.uri) {
                Ok(u) => u,
                Err(_) => continue,
            };
            let name = rel.name.trim();
            let clean_name = if name.is_empty()
                || name.chars().count() > 48
                || crate::models::has_forbidden_control_or_format_chars(name)
            {
                norm_uri.clone()
            } else {
                name.to_string()
            };
            sanitized_relays.push(crate::models::RelayNode {
                id: uuid::Uuid::new_v4().to_string(),
                name: clean_name,
                uri: norm_uri,
                notes: rel.notes.chars().take(120).collect(),
                is_public: false,
                is_builtin: false,
                enabled: rel.enabled,
                last_rtt_ms: None,
                reachable: None,
                created_at: Utc::now(),
            });
        }

        let mut sanitized_forwards: Vec<crate::models::PortForwardRule> = Vec::new();
        for pf in &payload.port_forwards {
            if pf.remote_port == 0
                || crate::config::is_reserved_local_port(pf.local_port, self.listen_port)
            {
                continue;
            }
            let remote_ip = pf
                .remote_ip
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
                .filter(|ip| ip.is_private() && !crate::network::is_proxy_fake_ipv4(*ip))
                .map(|ip| ip.to_string());
            let clean_name = if pf.name.trim().is_empty()
                || crate::models::has_forbidden_control_or_format_chars(&pf.name)
            {
                format!("Port {}", pf.local_port)
            } else {
                pf.name.trim().chars().take(48).collect()
            };
            sanitized_forwards.push(crate::models::PortForwardRule {
                id: uuid::Uuid::new_v4().to_string(),
                name: clean_name,
                protocol: pf.protocol,
                local_port: pf.local_port,
                remote_port: pf.remote_port,
                enabled: pf.enabled,
                preset_id: pf.preset_id.clone(),
                room_id: pf.room_id.clone(),
                remote_ip,
            });
        }

        let should_apply_settings = replace_mode || req.apply_settings;
        let _replace_op_guard = if replace_mode {
            let guard = self.session_op_lock.lock().await;
            if !self.sessions.read().await.is_empty() {
                return Err(
                    "覆盖恢复前请先断开当前正在运行的联机房间，以免旧会话与导入配置混用".into(),
                );
            }
            Some(guard)
        } else {
            None
        };

        let (imported_rooms, skipped_rooms, imported_relays, imported_forwards) = self
            .mutate_persisted(|cfg| {
                let mut room_id_map: std::collections::HashMap<String, String> =
                    std::collections::HashMap::new();
                let mut imported_rooms = 0usize;
                let mut skipped_rooms = 0usize;

                if replace_mode {
                    cfg.rooms.clear();
                    cfg.port_forwards.clear();
                    cfg.relays.retain(|r| r.is_builtin);
                    // Overwrite import must NEVER allow imported rooms (including legacy `"default-room"` IDs)
                    // to hijack pre-existing OS auto-start targets!
                    cfg.settings.auto_start_room_ids.clear();
                }

                // Build lookup of existing (room_name, plaintext_secret, role) -> room_id for merge deduplication.
                let mut existing_creds: std::collections::HashMap<
                    (String, String, crate::models::RoomRole),
                    String,
                > = std::collections::HashMap::new();
                let mut used_room_ids: std::collections::HashSet<String> =
                    cfg.rooms.iter().map(|r| r.id.clone()).collect();
                for existing in &cfg.rooms {
                    let sec = self
                        .store
                        .decrypt_secret(&existing.encrypted_secret)
                        .unwrap_or_default();
                    existing_creds.insert(
                        (existing.room_name.clone(), sec, existing.role),
                        existing.id.clone(),
                    );
                }

                for (orig_id, mut stored, r_name, r_secret) in sanitized_rooms {
                    let role = stored.role;
                    if !replace_mode {
                        if let Some(existing_id) =
                            existing_creds.get(&(r_name.clone(), r_secret.clone(), role))
                        {
                            room_id_map.insert(orig_id, existing_id.clone());
                            skipped_rooms += 1;
                            continue;
                        }
                    }
                    if used_room_ids.contains(&stored.id) {
                        stored.id = uuid::Uuid::new_v4().to_string();
                    }
                    let final_id = stored.id.clone();
                    used_room_ids.insert(final_id.clone());
                    room_id_map.insert(orig_id, final_id.clone());
                    existing_creds.insert((r_name, r_secret, role), final_id);
                    cfg.rooms.push(stored);
                    imported_rooms += 1;
                }

                // Ensure active_room_id points to a valid room if any exist.
                if !cfg
                    .active_room_id
                    .as_deref()
                    .is_some_and(|aid| cfg.rooms.iter().any(|r| r.id == aid))
                {
                    cfg.active_room_id = cfg.rooms.first().map(|r| r.id.clone());
                }

                // Merge custom relays deduplicated by normalized URI.
                let mut existing_uris: std::collections::HashSet<String> = cfg
                    .relays
                    .iter()
                    .map(|r| r.uri.to_ascii_lowercase())
                    .collect();
                let mut imported_relays = 0usize;
                for relay in sanitized_relays {
                    let key = relay.uri.to_ascii_lowercase();
                    if existing_uris.insert(key) {
                        cfg.relays.push(relay);
                        imported_relays += 1;
                    }
                }

                // Merge port forwards remapping room_id via room_id_map.
                let mut imported_forwards = 0usize;
                for mut pf in sanitized_forwards {
                    let mapped_rid = match pf.room_id {
                        Some(ref orig) => room_id_map.get(orig).cloned(),
                        None => {
                            // Never attach unowned legacy rules to an unrelated local active room.
                            if room_id_map.len() == 1 {
                                room_id_map.values().next().cloned()
                            } else {
                                None
                            }
                        }
                    };
                    let Some(rid) = mapped_rid else {
                        continue;
                    };
                    let dup = cfg.port_forwards.iter().any(|existing| {
                        existing.room_id.as_deref() == Some(rid.as_str())
                            && protocols_overlap(existing.protocol, pf.protocol)
                            && existing.local_port == pf.local_port
                    });
                    if dup {
                        continue;
                    }
                    pf.room_id = Some(rid);
                    cfg.port_forwards.push(pf);
                    imported_forwards += 1;
                }

                if should_apply_settings {
                    let ps = &payload.settings;
                    let nick = ps.nickname.trim();
                    if !nick.is_empty()
                        && nick.chars().count() <= 32
                        && !crate::models::has_forbidden_control_or_format_chars(nick)
                    {
                        cfg.settings.nickname = nick.to_string();
                        cfg.settings.nickname_customized = true;
                    }
                    cfg.settings.preferred_mode = ps.preferred_mode;
                    cfg.settings.enable_kcp = ps.enable_kcp;
                    if matches!(ps.theme_mode.as_str(), "system" | "light" | "dark") {
                        cfg.settings.theme_mode = ps.theme_mode.clone();
                    }
                    if ps.seed_color_hex.starts_with('#') && ps.seed_color_hex.len() == 7 {
                        cfg.settings.seed_color_hex = ps.seed_color_hex.clone();
                    }
                    if matches!(ps.language.as_str(), "zh" | "en") {
                        cfg.settings.language = ps.language.clone();
                    }
                    let trimmed_feed = ps.relay_feed_url.trim();
                    if trimmed_feed.is_empty() || crate::state::relays::is_safe_feed_url(trimmed_feed)
                    {
                        cfg.settings.relay_feed_url = trimmed_feed.to_string();
                    }
                    if ps.ui_scale.is_finite() {
                        cfg.settings.ui_scale = ps.ui_scale.clamp(0.85, 1.25);
                    }
                    cfg.settings.pro_mode = ps.pro_mode;
                    cfg.settings.enable_quic_proxy = ps.enable_quic_proxy;
                    if cfg.settings.enable_quic_proxy {
                        cfg.settings.enable_kcp = false;
                    }
                    cfg.settings.latency_first = ps.latency_first;
                    cfg.settings.use_smoltcp = ps.use_smoltcp;
                    cfg.settings.listen_port = ps.listen_port.filter(|&lp| {
                        lp >= 1024
                            && lp != self.listen_port
                            && lp != 1900
                            && lp != 5353
                            && lp != crate::poke::POKE_UDP_PORT
                            && lp != crate::wol::WOL_UDP_PORT
                    });
                    cfg.settings.mtu = ps.mtu.filter(|&m| (1200..=1420).contains(&m));
                }

                // Prune auto_start_room_ids if replace_mode removed previously referenced rooms.
                let valid_ids: std::collections::HashSet<String> =
                    cfg.rooms.iter().map(|r| r.id.clone()).collect();
                cfg.settings
                    .auto_start_room_ids
                    .retain(|id| valid_ids.contains(id));

                Ok((
                    imported_rooms,
                    skipped_rooms,
                    imported_relays,
                    imported_forwards,
                ))
            })
            .await?;
        if !replace_mode && (should_apply_settings || imported_relays > 0 || imported_forwards > 0)
        {
            self.mark_config_dirty_if_connected("已从加密备份合并配置")
                .await;
        }
        self.append_log(
            "info",
            "backup",
            format!(
                "已恢复加密备份（模式: {} · 新增房间 {imported_rooms}，跳过重复 {skipped_rooms}，节点 {imported_relays}，规则 {imported_forwards}）",
                if replace_mode { "覆盖" } else { "合并" }
            ),
        )
        .await;
        self.broadcast_snapshot().await;

        Ok(crate::backup::ImportBackupResponse {
            mode: if replace_mode {
                "replace".to_string()
            } else {
                "merge".to_string()
            },
            imported_rooms,
            skipped_rooms,
            imported_relays,
            imported_forwards,
            settings_applied: should_apply_settings,
        })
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
        if self.run_mode == "service" {
            return Err(
                "当前为系统服务模式：请先下载新版覆盖打开，再到「设置 → 后台服务」点击「同步升级服务」"
                    .to_string(),
            );
        }
        let Ok(_update_guard) = self.update_op_lock.try_lock() else {
            return Err("正在下载更新中，请勿重复点击".into());
        };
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
        let ws_tx_progress = self.ws_tx.clone();
        let progress_cb: crate::updater::UpdateProgressCallback =
            Arc::new(move |progress| {
                let _ = ws_tx_progress.send(WsEvent::UpdateProgress { progress });
            });
        let res = download_and_apply_update(
            self.store.data_dir().to_path_buf(),
            info,
            None,
            self.launcher_exe.clone(),
            self.parent_pid,
            self.run_mode == "headless",
            Some(self.listen_port),
            self.easytier_dir.clone(),
            Some(progress_cb),
        )
        .await?;
        self.append_log("ok", "update", &res.message).await;
        self.broadcast_snapshot().await;
        Ok(res)
    }

    pub fn mark_shutting_down(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }

    pub fn request_shutdown(&self) {
        self.mark_shutting_down();
        self.shutdown_notify.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_peer(id: &str, rx: u64, tx: u64, is_self: bool) -> PeerInfo {
        PeerInfo {
            id: id.to_string(),
            hostname: id.to_string(),
            virtual_ip: "10.144.144.2".to_string(),
            route_type: if is_self { "local" } else { "p2p" }.to_string(),
            tunnel_proto: "udp".to_string(),
            latency_ms: Some(12.0),
            loss_rate: Some(0.0),
            rx_bytes: rx,
            tx_bytes: tx,
            nat_type: "FullCone".to_string(),
            is_self,
            is_public_server: false,
            proxy_cidrs: Vec::new(),
        }
    }

    #[test]
    fn test_session_traffic_tracker_monotonic_across_reconnect_resets() {
        let mut t = SessionTrafficTracker::default();
        assert_eq!(
            t.update(&[mk_peer("self", 999, 999, true), mk_peer("p1", 1000, 500, false)]),
            (1000, 500)
        );
        // Normal increment
        assert_eq!(t.update(&[mk_peer("p1", 1400, 800, false)]), (1400, 800));
        // EasyTier tunnel resets counter back to 0 (e.g. FlClash toggle) -> must NOT drop!
        assert_eq!(t.update(&[mk_peer("p1", 200, 100, false)]), (1600, 900));
        // New peer reconnects with a brand new peer ID
        assert_eq!(t.update(&[mk_peer("p1_new", 300, 150, false)]), (1900, 1050));
        // Reset on session stop
        t.reset();
        assert_eq!(t.update(&[mk_peer("p1_new", 50, 25, false)]), (50, 25));
    }

    #[test]
    fn test_session_traffic_tracker_no_double_count_over_512_peers() {
        let mut t = SessionTrafficTracker::default();
        // Churn through 600 distinct departed peers
        for i in 0..600 {
            let _ = t.update(&[mk_peer(&format!("old-{i}"), 10, 5, false)]);
        }
        // Now a long-lived active peer stays across multiple polls: must NOT double-count!
        let (rx1, tx1) = t.update(&[mk_peer("active-peer", 1000, 500, false)]);
        let (rx2, tx2) = t.update(&[mk_peer("active-peer", 1000, 500, false)]);
        assert_eq!((rx1, tx1), (rx2, tx2));
        let (rx3, tx3) = t.update(&[mk_peer("active-peer", 1250, 600, false)]);
        assert_eq!((rx3 - rx2, tx3 - tx2), (250, 100));
    }

    #[tokio::test]
    async fn test_append_log_folding_error_retention_and_clear() {
        let dir = std::env::temp_dir().join(format!("lanlink-log-test-{}", uuid::Uuid::new_v4()));
        let state = AppState::new(dir.clone(), None, Arc::new(Notify::new())).unwrap();

        state.append_log("error", "session", "critical startup failure").await;
        for _ in 0..10 {
            state.append_log("warn", "easytier", "waiting for peer").await;
        }
        {
            let logs = state.logs.read().await;
            assert_eq!(logs.len(), 2);
            assert_eq!(logs[1].repeat_count, 10);
        }

        // Flood with 220 distinct routine info entries -> error/warn entries must be preserved!
        for i in 0..220 {
            state
                .append_log("info", "session", format!("routine event {i}"))
                .await;
        }
        {
            let logs = state.logs.read().await;
            assert_eq!(logs.len(), MAX_RECENT_LOGS);
            assert!(logs.iter().any(|e| e.message == "critical startup failure"));
            assert!(logs.iter().any(|e| e.message == "waiting for peer"));
        }

        state.clear_logs().await;
        assert!(state.logs.read().await.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
