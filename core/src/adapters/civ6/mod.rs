pub mod bridge;
pub mod detector;

use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{watch, RwLock};

use crate::adapters::civ6::bridge::{
    probe_host_civ6_room, probe_notun_civ6_room, start_notun_client_bridge,
    start_notun_host_bridge, start_tun_l3_discovery_helper, Civ6BridgeHandle,
    Civ6TunDiscoveryConfig,
};
use crate::adapters::civ6::detector::{inspect_local_civ6, Civ6LocalInspection};
use crate::models::{Civ6AdapterState, NetworkMode, RoomRole};

/// Immutable snapshot of Civ VI adapter runtime context so network probing can execute
/// completely outside the `Civ6AddonManager` mutex.
#[derive(Debug, Clone)]
pub struct Civ6ProbeContext {
    pub enabled: bool,
    pub owner_session_id: Option<String>,
    pub owner_session_gen: Option<u64>,
    pub active_mode: Option<NetworkMode>,
    pub active_role: Option<RoomRole>,
    pub active_local_vip: Option<Ipv4Addr>,
    pub active_notun_tunnel_port: Option<u16>,
    pub target_host_ip: String,
}

/// Manages the optional Civilization VI add-on lifecycle.
/// Completely inactive unless explicitly enabled by the user.
pub struct Civ6AddonManager {
    enabled: bool,
    owner_session_id: Option<String>,
    owner_session_gen: Option<u64>,
    target_host_ip: String,
    active_mode: Option<NetworkMode>,
    active_role: Option<RoomRole>,
    active_local_vip: Option<Ipv4Addr>,
    active_notun_tunnel_port: Option<u16>,
    tun_target_tx: Option<watch::Sender<Civ6TunDiscoveryConfig>>,
    active_handle: Option<Civ6BridgeHandle>,
    last_manual_note: String,
    cached_inspection: tokio::sync::Mutex<Option<(Instant, Civ6LocalInspection)>>,
}

impl Default for Civ6AddonManager {
    fn default() -> Self {
        Self {
            enabled: false,
            owner_session_id: None,
            owner_session_gen: None,
            target_host_ip: "10.144.144.1".to_string(),
            active_mode: None,
            active_role: None,
            active_local_vip: None,
            active_notun_tunnel_port: None,
            tun_target_tx: None,
            active_handle: None,
            last_manual_note: "未启用（可选游戏增强模块）".to_string(),
            cached_inspection: tokio::sync::Mutex::new(None),
        }
    }
}

impl Civ6AddonManager {
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn owner_session_id(&self) -> Option<&str> {
        self.owner_session_id.as_deref()
    }

    pub fn target_host_ip(&self) -> &str {
        &self.target_host_ip
    }

    pub fn active_mode(&self) -> Option<NetworkMode> {
        self.active_mode
    }

    pub fn probe_context(&self) -> Civ6ProbeContext {
        Civ6ProbeContext {
            enabled: self.enabled,
            owner_session_id: self.owner_session_id.clone(),
            owner_session_gen: self.owner_session_gen,
            active_mode: self.active_mode,
            active_role: self.active_role,
            active_local_vip: self.active_local_vip,
            active_notun_tunnel_port: self.active_notun_tunnel_port,
            target_host_ip: self.target_host_ip.clone(),
        }
    }

    pub fn set_target_host_ip(&mut self, ip: String) {
        let trimmed = ip.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(next_host) = trimmed.parse::<Ipv4Addr>() else {
            return;
        };
        if !next_host.is_private() {
            return;
        }
        self.target_host_ip = next_host.to_string();
        if let (Some(tx), Some(local_vip)) = (self.tun_target_tx.as_ref(), self.active_local_vip) {
            let _ = tx.send(Civ6TunDiscoveryConfig {
                local_vip,
                target_host_vip: next_host,
            });
        }
    }

    #[allow(dead_code)]
    pub fn disable(&mut self) {
        self.enabled = false;
        self.owner_session_id = None;
        self.owner_session_gen = None;
        self.active_mode = None;
        self.active_role = None;
        self.active_local_vip = None;
        self.active_notun_tunnel_port = None;
        self.tun_target_tx = None;
        if let Some(mut h) = self.active_handle.take() {
            h.stop();
        }
        if let Ok(mut cache) = self.cached_inspection.try_lock() {
            *cache = None;
        }
        self.last_manual_note = "已关闭文明 6 专属增强模块".to_string();
    }

    /// Gracefully stops the active bridge and waits for all bound UDP sockets to release.
    pub async fn disable_async(&mut self) {
        self.enabled = false;
        self.owner_session_id = None;
        self.owner_session_gen = None;
        self.active_mode = None;
        self.active_role = None;
        self.active_local_vip = None;
        self.active_notun_tunnel_port = None;
        self.tun_target_tx = None;
        if let Some(mut h) = self.active_handle.take() {
            h.stop_async().await;
        }
        *self.cached_inspection.lock().await = None;
        self.last_manual_note = "已关闭文明 6 专属增强模块".to_string();
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enable(
        &mut self,
        owner_session_id: Option<String>,
        owner_session_gen: Option<u64>,
        mode: NetworkMode,
        role: RoomRole,
        local_vip: &str,
        host_vip: &str,
        notun_local_tunnel_port: Option<u16>,
        peer_vips_shared: Option<Arc<RwLock<Vec<Ipv4Addr>>>>,
    ) -> Result<(), String> {
        // Parse & validate ALL parameters BEFORE tearing down any currently running bridge.
        let parsed_local_vip = local_vip
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| format!("无效本机虚拟 IP: {local_vip}"))?;
        let parsed_host_vip = host_vip
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| format!("无效房主虚拟 IP: {host_vip}"))?;
        if parsed_local_vip.is_unspecified()
            || parsed_local_vip.is_multicast()
            || parsed_host_vip.is_unspecified()
            || parsed_host_vip.is_multicast()
        {
            return Err(format!(
                "无效的虚拟 IP 参数（本机 {local_vip}，房主 {host_vip}）：不能为未指定或组播地址"
            ));
        }
        let notun_client_port = if matches!((mode, role), (NetworkMode::NoTun, RoomRole::Client)) {
            let port = notun_local_tunnel_port.ok_or_else(|| {
                "免权限模式下请先开启文明 6 增强并连接房间，以便 EasyTier 映射 38669 隧道端口"
                    .to_string()
            })?;
            if port == 0 {
                return Err("免权限隧道本地端口不能为 0".to_string());
            }
            Some(port)
        } else {
            None
        };

        self.disable_async().await;

        match (mode, role) {
            (NetworkMode::Tun, RoomRole::Host) => {
                // In TUN mode, Host Civ VI listens natively on 0.0.0.0:62900-62903 / 62056 via EasyTier virtual NIC.
                self.last_manual_note = format!(
                    "TUN 房主模式已就绪：直接在文明 6 中创建局域网房间即可，好友将向你的虚拟 IP ({local_vip}) 及房间成员补发发现包。"
                );
            }
            (NetworkMode::Tun, RoomRole::Client) => {
                let l_ip = parsed_local_vip;
                let h_ip = parsed_host_vip;
                let (tx, rx) = watch::channel(Civ6TunDiscoveryConfig {
                    local_vip: l_ip,
                    target_host_vip: h_ip,
                });
                let handle = start_tun_l3_discovery_helper(rx, peer_vips_shared);
                #[cfg(not(windows))]
                {
                    handle
                        .counters
                        .set_activity("非 Windows 平台不支持自动捕获文明 6 进程端口，可直接使用「探测房主」验证连通性")
                        .await;
                }
                self.tun_target_tx = Some(tx);
                self.active_handle = Some(handle);
            }
            (NetworkMode::NoTun, RoomRole::Host) => {
                let handle = start_notun_host_bridge().await?;
                self.active_handle = Some(handle);
            }
            (NetworkMode::NoTun, RoomRole::Client) => {
                let Some(port) = notun_client_port else {
                    return Err("无效的免权限隧道本地端口".to_string());
                };
                let handle = start_notun_client_bridge(port).await?;
                self.active_notun_tunnel_port = Some(port);
                self.active_handle = Some(handle);
            }
        }

        // Only flip enabled=true AFTER the adapter mode actually succeeded
        self.owner_session_id = owner_session_id;
        self.owner_session_gen = owner_session_gen;
        self.active_mode = Some(mode);
        self.active_role = Some(role);
        self.active_local_vip = Some(parsed_local_vip);
        self.target_host_ip = parsed_host_vip.to_string();
        self.enabled = true;
        Ok(())
    }

    /// Execute a Civ VI room probe using a pre-captured `Civ6ProbeContext` completely unlocked.
    pub async fn probe_with_context(
        ctx: &Civ6ProbeContext,
        target_override: Option<&str>,
        session_local_vip: Option<Ipv4Addr>,
        session_mode: Option<NetworkMode>,
        session_role: Option<RoomRole>,
        expected_session_id: Option<&str>,
        expected_session_gen: Option<u64>,
    ) -> Result<(usize, usize), String> {
        let explicit_target = target_override.map(str::trim).filter(|s| !s.is_empty());

        let owned_by_target_session = expected_session_id
            .is_none_or(|sid| ctx.owner_session_id.as_deref() == Some(sid))
            && expected_session_gen.is_none_or(|g| ctx.owner_session_gen == Some(g));

        let is_notun_client = session_mode == Some(NetworkMode::NoTun)
            && session_role == Some(RoomRole::Client);

        if is_notun_client {
            if !ctx.enabled
                || !owned_by_target_session
                || ctx.active_mode != Some(NetworkMode::NoTun)
                || ctx.active_role != Some(RoomRole::Client)
            {
                return Err(
                    "当前房间尚未接管文明 6 免权限桥接（或会话正在重载），请稍后重试。".into(),
                );
            }
            let Some(tunnel_port) = ctx.active_notun_tunnel_port else {
                return Err(
                    "免权限模式尚未建立文明 6 隧道映射，请先重新开启文明 6 增强插件。".into(),
                );
            };
            let matches_active_target =
                explicit_target.is_none_or(|t| t == ctx.target_host_ip.as_str());
            if matches_active_target {
                return probe_notun_civ6_room(tunnel_port).await;
            }
            return Err(format!(
                "免权限模式下的隧道当前指向房主 {}，如需探测 {} 请先点击「应用」将目标房主切换至该地址。",
                ctx.target_host_ip,
                explicit_target.unwrap_or("")
            ));
        }

        let ip = explicit_target.unwrap_or(&ctx.target_host_ip);
        // Never borrow another room's `active_local_vip`: prefer the target session's own VIP.
        let bind_local_vip = session_local_vip.or_else(|| {
            if owned_by_target_session && ctx.active_mode == Some(NetworkMode::Tun) {
                ctx.active_local_vip
            } else {
                None
            }
        });
        probe_host_civ6_room(ip, bind_local_vip).await
    }

    pub async fn snapshot(&self) -> Civ6AdapterState {
        let insp = if self.enabled {
            let mut cache = self.cached_inspection.lock().await;
            let fresh = cache
                .as_ref()
                .filter(|(ts, _)| ts.elapsed() < Duration::from_millis(1500))
                .map(|(_, data)| data.clone());
            if let Some(data) = fresh {
                data
            } else {
                let data = tokio::task::spawn_blocking(inspect_local_civ6)
                    .await
                    .unwrap_or_default();
                *cache = Some((Instant::now(), data.clone()));
                data
            }
        } else {
            Default::default()
        };

        let mut processes: Vec<String> = insp
            .processes
            .iter()
            .map(|(pid, name)| format!("{name} (PID {pid})"))
            .collect();
        processes.sort();

        if let Some(ref handle) = self.active_handle {
            let last_activity = handle.counters.last_activity.read().await.clone();
            Civ6AdapterState {
                enabled: self.enabled,
                active_mode: handle.mode_label.clone(),
                game_running: insp.running,
                processes,
                room_port_62900_ready: insp.has_discovery_port,
                session_port_62056_ready: insp.has_session_port,
                ephemeral_port_count: insp.candidates.len(),
                target_host_ip: self.target_host_ip.clone(),
                fake_host_ip: "127.0.127.1".to_string(),
                discovery_requests: handle.counters.discovery_requests.load(Ordering::Relaxed),
                discovery_responses: handle.counters.discovery_responses.load(Ordering::Relaxed),
                session_tx_packets: handle.counters.session_tx_packets.load(Ordering::Relaxed),
                session_rx_packets: handle.counters.session_rx_packets.load(Ordering::Relaxed),
                last_activity,
                owner_session_id: self.owner_session_id.clone(),
            }
        } else {
            Civ6AdapterState {
                enabled: self.enabled,
                active_mode: if self.enabled {
                    "tun_host_native".to_string()
                } else {
                    "inactive".to_string()
                },
                game_running: insp.running,
                processes,
                room_port_62900_ready: insp.has_discovery_port,
                session_port_62056_ready: insp.has_session_port,
                ephemeral_port_count: insp.candidates.len(),
                target_host_ip: self.target_host_ip.clone(),
                fake_host_ip: "127.0.127.1".to_string(),
                discovery_requests: 0,
                discovery_responses: 0,
                session_tx_packets: 0,
                session_rx_packets: 0,
                last_activity: self.last_manual_note.clone(),
                owner_session_id: self.owner_session_id.clone(),
            }
        }
    }
}
