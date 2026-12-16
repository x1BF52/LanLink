use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{watch, Mutex, RwLock};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::adapters::civ6::detector::{
    inspect_local_civ6, CIV6_DISCOVERY_PAYLOAD, CIV6_DISCOVERY_PORT, CIV6_SESSION_PORT,
};
use crate::easytier::CIV6_TUNNEL_PORT;

const FRAME_DISC_REQ: u8 = 0x01;
const FRAME_DISC_RESP: u8 = 0x02;
const FRAME_SESSION: u8 = 0x03;

/// Shared atomic statistics for the active Civilization VI bridge/helper.
#[derive(Debug, Default)]
pub struct Civ6BridgeCounters {
    pub discovery_requests: AtomicU64,
    pub discovery_responses: AtomicU64,
    pub session_tx_packets: AtomicU64,
    pub session_rx_packets: AtomicU64,
    pub last_activity: RwLock<String>,
}

impl Civ6BridgeCounters {
    pub async fn set_activity(&self, msg: impl Into<String>) {
        *self.last_activity.write().await = msg.into();
    }
}

/// Active running Civ VI background tasks (either TUN L3 Discovery or No-TUN Bridge).
pub struct Civ6BridgeHandle {
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    pub mode_label: String,
    pub counters: Arc<Civ6BridgeCounters>,
}

impl Civ6BridgeHandle {
    pub fn stop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        for t in self.tasks.drain(..) {
            t.abort();
        }
    }
}

impl Drop for Civ6BridgeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Encode a Civ VI No-TUN tunnel frame.
pub fn encode_tunnel_frame(kind: u8, ephem_port: u16, req_id: u32, payload: &[u8]) -> Vec<u8> {
    if kind == FRAME_SESSION {
        let mut out = Vec::with_capacity(1 + payload.len());
        out.push(FRAME_SESSION);
        out.extend_from_slice(payload);
        out
    } else {
        let mut out = Vec::with_capacity(7 + payload.len());
        out.push(kind);
        out.extend_from_slice(&ephem_port.to_be_bytes());
        out.extend_from_slice(&req_id.to_be_bytes());
        out.extend_from_slice(payload);
        out
    }
}

/// Decode a Civ VI No-TUN tunnel frame.
pub fn decode_tunnel_frame(buf: &[u8]) -> Option<(u8, u16, u32, &[u8])> {
    let &kind = buf.first()?;
    match kind {
        FRAME_SESSION => Some((FRAME_SESSION, 0, 0, &buf[1..])),
        FRAME_DISC_REQ | FRAME_DISC_RESP if buf.len() >= 7 => {
            let ephem = u16::from_be_bytes([buf[1], buf[2]]);
            let req_id = u32::from_be_bytes([buf[3], buf[4], buf[5], buf[6]]);
            Some((kind, ephem, req_id, &buf[7..]))
        }
        _ => None,
    }
}

/// One-shot probe to verify whether a Civ VI LAN lobby is responding on `target_ip:62900`.
pub async fn probe_host_civ6_room(target_ip: &str) -> Result<(usize, usize), String> {
    let ip: Ipv4Addr = target_ip
        .parse()
        .map_err(|_| format!("无效的目标 IP 地址: {target_ip}"))?;
    let sock = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("绑定探测端口失败: {e}"))?;
    let dst = SocketAddrV4::new(ip, CIV6_DISCOVERY_PORT);
    sock.send_to(&CIV6_DISCOVERY_PAYLOAD, dst)
        .await
        .map_err(|e| format!("发送 62900 发现包失败: {e}"))?;

    let mut packets = 0usize;
    let mut total_bytes = 0usize;
    let mut buf = [0u8; 4096];
    let deadline = Instant::now() + Duration::from_millis(850);

    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        let wait = if packets > 0 {
            remain.min(Duration::from_millis(180))
        } else {
            remain
        };
        match timeout(wait, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                packets += 1;
                total_bytes += n;
            }
            _ => break,
        }
    }

    if packets == 0 {
        Err(format!(
            "未收到 {target_ip}:62900 响应。请确认房主已在文明6中创建「局域网」房间且防火墙已放行 62900。"
        ))
    } else {
        Ok((packets, total_bytes))
    }
}

/// Start Civ VI L3 Discovery Helper for TUN (Virtual LAN) mode.
/// Watches newly opened Civ VI ephemeral ports and unicasts `8d e8 fc 70` from `(local_vip, ephem_port)`
/// directly to `(host_vip, 62900)` so the host's response lands directly in Civ VI's LAN lobby!
pub fn start_tun_l3_discovery_helper(local_vip: Ipv4Addr, host_vip: Ipv4Addr) -> Civ6BridgeHandle {
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let counters = Arc::new(Civ6BridgeCounters::default());
    let counters_clone = counters.clone();

    let task = tokio::spawn(async move {
        counters_clone
            .set_activity(format!(
                "TUN 发现补发已就绪：监听文明6刷新动作 -> 定向发往 {host_vip}:62900"
            ))
            .await;

        let mut baseline_done = false;
        let mut known_ports: HashSet<(u32, u16)> = HashSet::new();
        let mut last_sent: HashMap<u16, Instant> = HashMap::new();

        loop {
            tokio::select! {
                res = shutdown_rx.changed() => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(120)) => {
                    let insp = tokio::task::spawn_blocking(inspect_local_civ6)
                        .await
                        .unwrap_or_default();
                    if !insp.running {
                        known_ports.clear();
                        baseline_done = false;
                        continue;
                    }
                    let current: HashSet<(u32, u16)> = insp.candidates.keys().copied().collect();
                    if !baseline_done {
                        known_ports = current;
                        baseline_done = true;
                        continue;
                    }

                    let new_ports: Vec<(u32, u16)> = current.difference(&known_ports).copied().collect();
                    known_ports = current;

                    for (_pid, ephem_port) in new_ports {
                        let now = Instant::now();
                        if let Some(prev) = last_sent.get(&ephem_port) {
                            if now.duration_since(*prev) < Duration::from_millis(400) {
                                continue;
                            }
                        }
                        last_sent.insert(ephem_port, now);

                        match send_l3_discovery_from_ephem(local_vip, ephem_port, host_vip) {
                            Ok(()) => {
                                counters_clone.discovery_requests.fetch_add(1, Ordering::Relaxed);
                                counters_clone.set_activity(format!(
                                    "已从 {local_vip}:{ephem_port} 向房主 {host_vip}:62900 补发房间发现包"
                                )).await;
                            }
                            Err(e) => {
                                tracing::debug!(
                                    "Civ6 L3 discovery bind/send from {local_vip}:{ephem_port} failed: {e}"
                                );
                            }
                        }
                    }
                }
            }
        }
    });

    Civ6BridgeHandle {
        shutdown_tx,
        tasks: vec![task],
        mode_label: "tun_l3_discovery".to_string(),
        counters,
    }
}

fn bind_reusable_udp_v4(addr: SocketAddrV4) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    let _ = sock.set_recv_buffer_size(512 * 1024);
    let _ = sock.set_send_buffer_size(512 * 1024);
    sock.set_nonblocking(true)?;
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}

fn send_l3_discovery_from_ephem(
    local_vip: Ipv4Addr,
    ephem_port: u16,
    host_vip: Ipv4Addr,
) -> std::io::Result<()> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    let bind_addr = SocketAddrV4::new(local_vip, ephem_port);
    sock.bind(&bind_addr.into())?;
    let dst = SocketAddrV4::new(host_vip, CIV6_DISCOVERY_PORT);
    sock.send_to(&CIV6_DISCOVERY_PAYLOAD, &dst.into())?;
    Ok(())
}

/// Start Civ VI Host Bridge for No-TUN (driver-free) mode.
/// Listens on `127.0.0.1:38669` (exposed to clients via EasyTier `--port-forward`)
/// and forwards discovery (62900) and session (62056) packets to local Civ VI using fake loopback IPs.
pub async fn start_notun_host_bridge() -> Result<Civ6BridgeHandle, String> {
    let tunnel_sock = Arc::new(
        UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, CIV6_TUNNEL_PORT))
            .await
            .map_err(|e| format!("绑定文明6宿主隧道端口 {CIV6_TUNNEL_PORT} 失败: {e}"))?,
    );

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let counters = Arc::new(Civ6BridgeCounters::default());
    counters
        .set_activity(format!(
            "免权限房主桥接已启动 (127.0.0.1:{CIV6_TUNNEL_PORT} <-> 62900/62056)"
        ))
        .await;

    const MAX_PEER_SESSIONS: usize = 64;
    const MAX_DISC_INFLIGHT: usize = 16;
    const PEER_SESSION_IDLE_TTL: Duration = Duration::from_secs(180);
    struct PeerSessionEntry {
        sock: Arc<UdpSocket>,
        last_seen: Instant,
        reader_task: JoinHandle<()>,
    }

    let peer_sessions: Arc<Mutex<HashMap<SocketAddr, PeerSessionEntry>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let disc_sem = Arc::new(tokio::sync::Semaphore::new(MAX_DISC_INFLIGHT));
    let next_fake_octet = Arc::new(AtomicU64::new(1));

    let counters_loop = counters.clone();
    let sock_loop = tunnel_sock.clone();
    let sessions_loop = peer_sessions.clone();
    let shutdown_clone = shutdown_rx.clone();

    let main_task = tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            tokio::select! {
                res = shutdown_rx.changed() => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                res = sock_loop.recv_from(&mut buf) => {
                    let Ok((n, client_addr)) = res else { continue };
                    let Some((kind, ephem_port, req_id, payload)) = decode_tunnel_frame(&buf[..n]) else {
                        continue;
                    };

                    match kind {
                        FRAME_DISC_REQ => {
                            counters_loop.discovery_requests.fetch_add(1, Ordering::Relaxed);
                            let Ok(permit) = disc_sem.clone().try_acquire_owned() else {
                                continue;
                            };
                            let reply_sock = sock_loop.clone();
                            let c = counters_loop.clone();
                            let req_bytes = if payload.is_empty() {
                                CIV6_DISCOVERY_PAYLOAD.to_vec()
                            } else {
                                payload.to_vec()
                            };
                            tokio::spawn(async move {
                                let _permit = permit;
                                if let Ok(local_s) = UdpSocket::bind("127.0.0.1:0").await {
                                    let _ = local_s
                                        .send_to(&req_bytes, SocketAddrV4::new(Ipv4Addr::LOCALHOST, CIV6_DISCOVERY_PORT))
                                        .await;
                                    let mut rbuf = [0u8; 4096];
                                    let deadline = Instant::now() + Duration::from_millis(650);
                                    while Instant::now() < deadline {
                                        let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(200));
                                        match timeout(wait, local_s.recv_from(&mut rbuf)).await {
                                            Ok(Ok((rn, _))) => {
                                                let frame = encode_tunnel_frame(FRAME_DISC_RESP, ephem_port, req_id, &rbuf[..rn]);
                                                let _ = reply_sock.send_to(&frame, client_addr).await;
                                                c.discovery_responses.fetch_add(1, Ordering::Relaxed);
                                                c.set_activity(format!("已向 {client_addr} 转发房主房间信息 ({rn}B)")).await;
                                            }
                                            _ => break,
                                        }
                                    }
                                }
                            });
                        }
                        FRAME_SESSION => {
                            counters_loop.session_rx_packets.fetch_add(1, Ordering::Relaxed);
                            let now = Instant::now();
                            let sess_sock = {
                                let mut map = sessions_loop.lock().await;
                                // Evict idle peer sessions so churned ports never leak sockets/tasks
                                let expired: Vec<SocketAddr> = map
                                    .iter()
                                    .filter(|(_, entry)| now.duration_since(entry.last_seen) > PEER_SESSION_IDLE_TTL)
                                    .map(|(k, _)| *k)
                                    .collect();
                                for k in expired {
                                    if let Some(removed) = map.remove(&k) {
                                        removed.reader_task.abort();
                                    }
                                }
                                let reusable = if map
                                    .get(&client_addr)
                                    .is_some_and(|entry| !entry.reader_task.is_finished())
                                {
                                    if let Some(entry) = map.get_mut(&client_addr) {
                                        entry.last_seen = now;
                                        Some(entry.sock.clone())
                                    } else {
                                        None
                                    }
                                } else {
                                    if let Some(stale) = map.remove(&client_addr) {
                                        stale.reader_task.abort();
                                    }
                                    None
                                };
                                if let Some(existing_sock) = reusable {
                                    Some(existing_sock)
                                } else {
                                    if map.len() >= MAX_PEER_SESSIONS {
                                        if let Some(oldest_key) = map
                                            .iter()
                                            .min_by_key(|(_, e)| e.last_seen)
                                            .map(|(k, _)| *k)
                                        {
                                            if let Some(evicted) = map.remove(&oldest_key) {
                                                evicted.reader_task.abort();
                                            }
                                        }
                                    }
                                    let octet = ((next_fake_octet.fetch_add(1, Ordering::Relaxed) % 200) + 1) as u8;
                                    let fake_ip = Ipv4Addr::new(127, 0, 127, octet);
                                    let bound = std::net::UdpSocket::bind(SocketAddrV4::new(
                                        fake_ip,
                                        CIV6_SESSION_PORT,
                                    ))
                                    .and_then(|s| {
                                        s.set_nonblocking(true)?;
                                        UdpSocket::from_std(s)
                                    })
                                    .or_else(|_| {
                                        std::net::UdpSocket::bind("127.0.0.1:0").and_then(|s| {
                                            s.set_nonblocking(true)?;
                                            UdpSocket::from_std(s)
                                        })
                                    });
                                    if let Ok(s) = bound {
                                        let arc_s = Arc::new(s);
                                        // Spawn reverse reader: local Civ6 -> tunnel client
                                        let reader_s = arc_s.clone();
                                        let back_tunnel = sock_loop.clone();
                                        let c = counters_loop.clone();
                                        let mut s_rx = shutdown_clone.clone();
                                        let reader_task = tokio::spawn(async move {
                                            let mut sbuf = [0u8; 8192];
                                            loop {
                                                tokio::select! {
                                                    res = s_rx.changed() => {
                                                        if res.is_err() || *s_rx.borrow() { break; }
                                                    }
                                                    r = reader_s.recv_from(&mut sbuf) => {
                                                        let Ok((sn, _)) = r else { break };
                                                        let frame = encode_tunnel_frame(FRAME_SESSION, 0, 0, &sbuf[..sn]);
                                                        if back_tunnel.send_to(&frame, client_addr).await.is_ok() {
                                                            c.session_tx_packets.fetch_add(1, Ordering::Relaxed);
                                                        }
                                                    }
                                                }
                                            }
                                        });
                                        map.insert(
                                            client_addr,
                                            PeerSessionEntry {
                                                sock: arc_s.clone(),
                                                last_seen: now,
                                                reader_task,
                                            },
                                        );
                                        Some(arc_s)
                                    } else {
                                        None
                                    }
                                }
                            };
                            if let Some(s) = sess_sock {
                                let _ = s
                                    .send_to(payload, SocketAddrV4::new(Ipv4Addr::LOCALHOST, CIV6_SESSION_PORT))
                                    .await;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    Ok(Civ6BridgeHandle {
        shutdown_tx,
        tasks: vec![main_task],
        mode_label: "notun_host_bridge".to_string(),
        counters,
    })
}

/// Start Civ VI Client Bridge for No-TUN (driver-free) mode.
/// Binds `127.0.127.1:62900` & `127.0.127.1:62056` locally and tunnels all traffic
/// through `127.0.0.1:<easytier_local_tunnel_port>`.
pub async fn start_notun_client_bridge(
    easytier_local_tunnel_port: u16,
) -> Result<Civ6BridgeHandle, String> {
    let fake_host_ip = Ipv4Addr::new(127, 0, 127, 1);
    let fake_disc_sock = Arc::new(
        bind_reusable_udp_v4(SocketAddrV4::new(fake_host_ip, CIV6_DISCOVERY_PORT)).map_err(
            |e| {
                format!("绑定假房主发现端口 {fake_host_ip}:{CIV6_DISCOVERY_PORT} 失败: {e}")
            },
        )?,
    );
    let fake_sess_sock = Arc::new(
        bind_reusable_udp_v4(SocketAddrV4::new(fake_host_ip, CIV6_SESSION_PORT)).map_err(|e| {
            format!("绑定假房主会话端口 {fake_host_ip}:{CIV6_SESSION_PORT} 失败: {e}")
        })?,
    );
    let tunnel_sock = Arc::new(
        UdpSocket::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("绑定隧道本地端口失败: {e}"))?,
    );
    let tunnel_dst = SocketAddrV4::new(Ipv4Addr::LOCALHOST, easytier_local_tunnel_port);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let counters = Arc::new(Civ6BridgeCounters::default());
    counters
        .set_activity(format!(
            "免权限客户端桥接已启动 (假房主 {fake_host_ip} <-> EasyTier 端口 {easytier_local_tunnel_port})"
        ))
        .await;

    let last_game_sess_addr: Arc<RwLock<Option<SocketAddr>>> = Arc::new(RwLock::new(None));
    let known_ephem_ports: Arc<RwLock<HashSet<u16>>> = Arc::new(RwLock::new(HashSet::new()));

    // Task 1: Watch Civ6 ephemeral ports -> send DISC_REQ to host over tunnel
    let mut rx1 = shutdown_rx.clone();
    let t_sock1 = tunnel_sock.clone();
    let c1 = counters.clone();
    let ephem_ports1 = known_ephem_ports.clone();
    let watch_task = tokio::spawn(async move {
        let mut baseline_done = false;
        let mut known: HashSet<(u32, u16)> = HashSet::new();
        let mut req_seq = 1u32;
        loop {
            tokio::select! {
                res = rx1.changed() => { if res.is_err() || *rx1.borrow() { break; } }
                _ = tokio::time::sleep(Duration::from_millis(120)) => {
                    let insp = tokio::task::spawn_blocking(inspect_local_civ6)
                        .await
                        .unwrap_or_default();
                    if !insp.running {
                        known.clear();
                        ephem_ports1.write().await.clear();
                        baseline_done = false;
                        continue;
                    }
                    let cur: HashSet<(u32, u16)> = insp.candidates.keys().copied().collect();
                    {
                        let mut port_set = ephem_ports1.write().await;
                        port_set.clear();
                        for &(_, p) in &cur {
                            port_set.insert(p);
                        }
                    }
                    if !baseline_done {
                        known = cur;
                        baseline_done = true;
                        continue;
                    }
                    let added: Vec<(u32, u16)> = cur.difference(&known).copied().collect();
                    known = cur;
                    for (_pid, ephem_port) in added {
                        req_seq = req_seq.wrapping_add(1);
                        let frame = encode_tunnel_frame(FRAME_DISC_REQ, ephem_port, req_seq, &CIV6_DISCOVERY_PAYLOAD);
                        if t_sock1.send_to(&frame, tunnel_dst).await.is_ok() {
                            c1.discovery_requests.fetch_add(1, Ordering::Relaxed);
                            c1.set_activity(format!("捕获文明6刷新端口 {ephem_port}，已通过隧道请求房主房间")).await;
                        }
                    }
                }
            }
        }
    });

    // Task 2: Local Civ6 -> fake_host_ip:62056 -> send SESSION over tunnel
    let mut rx2 = shutdown_rx.clone();
    let f_sess2 = fake_sess_sock.clone();
    let t_sock2 = tunnel_sock.clone();
    let game_addr2 = last_game_sess_addr.clone();
    let c2 = counters.clone();
    let local_sess_task = tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            tokio::select! {
                res = rx2.changed() => { if res.is_err() || *rx2.borrow() { break; } }
                res = f_sess2.recv_from(&mut buf) => {
                    let Ok((n, src)) = res else { continue };
                    // Ignore any malformed source endpoint with an invalid port 0.
                    if src.port() == 0 {
                        continue;
                    }
                    *game_addr2.write().await = Some(src);
                    let frame = encode_tunnel_frame(FRAME_SESSION, 0, 0, &buf[..n]);
                    if t_sock2.send_to(&frame, tunnel_dst).await.is_ok() {
                        c2.session_tx_packets.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
    });

    // Task 3: Tunnel recv -> inject DISC_RESP to 127.0.0.1:ephem_port or SESSION to local Civ6
    let mut rx3 = shutdown_rx;
    let t_sock3 = tunnel_sock.clone();
    let f_disc3 = fake_disc_sock.clone();
    let f_sess3 = fake_sess_sock.clone();
    let game_addr3 = last_game_sess_addr.clone();
    let ephem_ports3 = known_ephem_ports;
    let c3 = counters.clone();
    let expected_tunnel_src = SocketAddr::V4(tunnel_dst);
    let tunnel_recv_task = tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            tokio::select! {
                res = rx3.changed() => { if res.is_err() || *rx3.borrow() { break; } }
                res = t_sock3.recv_from(&mut buf) => {
                    let Ok((n, src)) = res else { continue };
                    // Only accept frames coming from the local EasyTier tunnel endpoint
                    if src != expected_tunnel_src {
                        continue;
                    }
                    let Some((kind, ephem_port, _req_id, payload)) = decode_tunnel_frame(&buf[..n]) else {
                        continue;
                    };
                    match kind {
                        FRAME_DISC_RESP if ephem_port > 0 => {
                            // Strictly validate `ephem_port` against known local Civ6 UDP ports
                            // so a malicious peer cannot inject UDP packets to arbitrary loopback ports.
                            if !ephem_ports3.read().await.contains(&ephem_port) {
                                continue;
                            }
                            let target = SocketAddrV4::new(Ipv4Addr::LOCALHOST, ephem_port);
                            if f_disc3.send_to(payload, target).await.is_ok() {
                                c3.discovery_responses.fetch_add(1, Ordering::Relaxed);
                                c3.set_activity(format!("已将房主房间信息注入本机文明6端口 {ephem_port}")).await;
                            }
                        }
                        FRAME_SESSION => {
                            // Only forward to a valid local Civ6 client endpoint learned from
                            // actual game traffic; never fall back to a guessed port or port 0.
                            let dst = *game_addr3.read().await;
                            let Some(dst) = dst.filter(|addr| addr.port() != 0) else {
                                continue;
                            };
                            if f_sess3.send_to(payload, dst).await.is_ok() {
                                c3.session_rx_packets.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    Ok(Civ6BridgeHandle {
        shutdown_tx,
        tasks: vec![watch_task, local_sess_task, tunnel_recv_task],
        mode_label: "notun_client_bridge".to_string(),
        counters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tunnel_frame_codec() {
        let disc = encode_tunnel_frame(FRAME_DISC_REQ, 51234, 42, &CIV6_DISCOVERY_PAYLOAD);
        let (k, port, id, payload) = decode_tunnel_frame(&disc).unwrap();
        assert_eq!(k, FRAME_DISC_REQ);
        assert_eq!(port, 51234);
        assert_eq!(id, 42);
        assert_eq!(payload, &CIV6_DISCOVERY_PAYLOAD);

        let sess = encode_tunnel_frame(FRAME_SESSION, 0, 0, b"hello-civ6");
        let (sk, _, _, sp) = decode_tunnel_frame(&sess).unwrap();
        assert_eq!(sk, FRAME_SESSION);
        assert_eq!(sp, b"hello-civ6");
    }
}
