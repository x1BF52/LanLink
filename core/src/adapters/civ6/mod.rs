pub mod bridge;
pub mod detector;

use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::adapters::civ6::bridge::{
    probe_host_civ6_room, start_notun_client_bridge, start_notun_host_bridge,
    start_tun_l3_discovery_helper, Civ6BridgeHandle,
};
use crate::adapters::civ6::detector::{inspect_local_civ6, Civ6LocalInspection};
use crate::models::{Civ6AdapterState, NetworkMode, RoomRole};

/// Manages the optional Civilization VI add-on lifecycle.
/// Completely inactive unless explicitly enabled by the user.
pub struct Civ6AddonManager {
    enabled: bool,
    target_host_ip: String,
    active_handle: Option<Civ6BridgeHandle>,
    last_manual_note: String,
    cached_inspection: tokio::sync::Mutex<Option<(Instant, Civ6LocalInspection)>>,
}

impl Default for Civ6AddonManager {
    fn default() -> Self {
        Self {
            enabled: false,
            target_host_ip: "10.144.144.1".to_string(),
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

    pub fn set_target_host_ip(&mut self, ip: String) {
        if !ip.trim().is_empty() {
            self.target_host_ip = ip.trim().to_string();
        }
    }

    pub fn disable(&mut self) {
        self.enabled = false;
        if let Some(mut h) = self.active_handle.take() {
            h.stop();
        }
        self.last_manual_note = "已关闭文明6专属增强模块".to_string();
    }

    pub async fn enable(
        &mut self,
        mode: NetworkMode,
        role: RoomRole,
        local_vip: &str,
        host_vip: &str,
        notun_local_tunnel_port: Option<u16>,
    ) -> Result<(), String> {
        self.disable();

        match (mode, role) {
            (NetworkMode::Tun, RoomRole::Host) => {
                // In TUN mode, Host Civ VI listens natively on 0.0.0.0:62900 / 62056 via EasyTier virtual NIC.
                self.last_manual_note = format!(
                    "TUN 房主模式已就绪：直接在文明6中创建局域网房间即可，好友将向你的虚拟 IP ({local_vip}) 补发发现包。"
                );
            }
            (NetworkMode::Tun, RoomRole::Client) => {
                let l_ip: Ipv4Addr = local_vip
                    .parse()
                    .map_err(|_| format!("无效本机虚拟 IP: {local_vip}"))?;
                let h_ip: Ipv4Addr = host_vip
                    .parse()
                    .map_err(|_| format!("无效房主虚拟 IP: {host_vip}"))?;
                let handle = start_tun_l3_discovery_helper(l_ip, h_ip);
                self.active_handle = Some(handle);
            }
            (NetworkMode::NoTun, RoomRole::Host) => {
                let handle = start_notun_host_bridge().await?;
                self.active_handle = Some(handle);
            }
            (NetworkMode::NoTun, RoomRole::Client) => {
                let port = notun_local_tunnel_port.ok_or_else(|| {
                    "免权限模式下请先开启文明6增强并连接房间，以便 EasyTier 映射 38669 隧道端口"
                        .to_string()
                })?;
                let handle = start_notun_client_bridge(port).await?;
                self.active_handle = Some(handle);
            }
        }

        // Only flip enabled=true AFTER the adapter mode actually succeeded
        self.target_host_ip = host_vip.to_string();
        self.enabled = true;
        Ok(())
    }

    pub async fn probe_room(
        &self,
        target_override: Option<&str>,
    ) -> Result<(usize, usize), String> {
        let ip = target_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.target_host_ip);
        probe_host_civ6_room(ip).await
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
                owner_session_id: None,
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
                owner_session_id: None,
            }
        }
    }
}
