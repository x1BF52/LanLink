use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{watch, Mutex, RwLock};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{timeout, timeout_at};

use crate::adapters::civ6::detector::{
    inspect_local_civ6, is_civ6_discovery_port, is_civ6_discovery_response,
    CIV6_DISCOVERY_PAYLOAD, CIV6_DISCOVERY_PORT_END, CIV6_DISCOVERY_PORT_START, CIV6_SESSION_PORT,
};
use crate::easytier::CIV6_TUNNEL_PORT;

const FRAME_DISC_REQ: u8 = 0x01;
const FRAME_DISC_RESP: u8 = 0x02;
const FRAME_SESSION: u8 = 0x03;
const FRAME_PROBE_REQ: u8 = 0x04;
const FRAME_PROBE_RESP: u8 = 0x05;

/// Max game UDP datagram payload accepted by the Civ VI bridge (bytes).
const GAME_UDP_BUF_SIZE: usize = 8192;
/// Tunnel UDP receive buffer (> GAME_UDP_BUF_SIZE + 7-byte header) so oversized frames can be detected.
const TUNNEL_UDP_BUF_SIZE: usize = 9216;
const MAX_TUN_DISCOVERY_TARGETS: usize = 16;
const MAX_INITIAL_EXISTING_CANDIDATES: usize = 8;
const MAX_PORT_SEND_RETRIES: u8 = 3;
const DISC_REQ_TTL: Duration = Duration::from_secs(5);

static NEXT_PROBE_REQ_ID: AtomicU32 = AtomicU32::new(1);

/// Live dynamic routing target for the TUN L3 Civ6 discovery helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civ6TunDiscoveryConfig {
    pub local_vip: Ipv4Addr,
    pub target_host_vip: Ipv4Addr,
}

/// Disable Windows `SIO_UDP_CONNRESET` on UDP sockets so ICMP Port Unreachable responses
/// from peer/local ports do not cause `recv_from()` to return `WSAECONNRESET (10054)` and
/// prematurely terminate long-lived bridge loops.
#[cfg(windows)]
pub(crate) fn disable_udp_connreset(sock: &Socket) {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{WSAGetLastError, WSAIoctl};

    const SIO_UDP_CONNRESET: u32 = 0x9800_000C;
    let off: i32 = 0;
    let mut bytes_returned: u32 = 0;
    unsafe {
        let rc = WSAIoctl(
            sock.as_raw_socket() as usize,
            SIO_UDP_CONNRESET,
            (&off as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
            None,
        );
        if rc != 0 {
            let err = WSAGetLastError();
            tracing::debug!("WSAIoctl(SIO_UDP_CONNRESET, FALSE) failed with WSA error {err}");
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn disable_udp_connreset(_sock: &Socket) {}

fn is_transient_udp_recv_err(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::ConnectionReset
            | ErrorKind::ConnectionRefused
            | ErrorKind::WouldBlock
            | ErrorKind::Interrupted
            | ErrorKind::TimedOut
    ) || matches!(err.raw_os_error(), Some(10040 | 10054))
}

fn bind_udp_v4(addr: SocketAddrV4, reuse_addr: bool) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    if reuse_addr {
        sock.set_reuse_address(true)?;
    }
    disable_udp_connreset(&sock);
    let _ = sock.set_recv_buffer_size(512 * 1024);
    let _ = sock.set_send_buffer_size(512 * 1024);
    sock.set_nonblocking(true)?;
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}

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
    /// Synchronously signal shutdown and abort tasks (used in `Drop` fallback).
    pub fn stop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        for t in self.tasks.drain(..) {
            t.abort();
        }
    }

    /// Gracefully stop all tasks and await their completion (with bounded fallback abort + join)
    /// so bound UDP ports (`38669`, `127.0.127.x`) are deterministically released before re-binding.
    pub async fn stop_async(&mut self) {
        let _ = self.shutdown_tx.send(true);
        let mut handles: Vec<JoinHandle<()>> = std::mem::take(&mut self.tasks);
        if handles.is_empty() {
            return;
        }
        // Unified shared deadline for ALL tasks concurrently (never N * 1.5s serial timeouts).
        let first_deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
        if !await_join_handles_concurrently(&mut handles, first_deadline).await {
            for h in &handles {
                if !h.is_finished() {
                    h.abort();
                }
            }
            let abort_deadline = tokio::time::Instant::now() + Duration::from_millis(400);
            let _ = await_join_handles_concurrently(&mut handles, abort_deadline).await;
        }
    }
}

/// Concurrently poll all `JoinHandle`s in `handles` until every one completes or `deadline` fires.
/// Returns `true` when all completed. Handles that return `Poll::Ready` are removed from `handles`,
/// leaving only unfinished handles so subsequent calls never poll a completed `JoinHandle` again.
async fn await_join_handles_concurrently(
    handles: &mut Vec<JoinHandle<()>>,
    deadline: tokio::time::Instant,
) -> bool {
    if handles.is_empty() {
        return true;
    }
    let mut finished = vec![false; handles.len()];
    let all_done = timeout_at(deadline, async {
        let mut remaining = handles.len();
        std::future::poll_fn(|cx| {
            for (i, h) in handles.iter_mut().enumerate() {
                if !finished[i] && std::future::Future::poll(std::pin::Pin::new(h), cx).is_ready() {
                    finished[i] = true;
                    remaining -= 1;
                }
            }
            if remaining == 0 {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await;
    })
    .await
    .is_ok();

    let mut pending = Vec::with_capacity(handles.len());
    for (handle, is_done) in handles.drain(..).zip(finished) {
        if !is_done {
            pending.push(handle);
        }
    }
    *handles = pending;
    all_done
}

impl Drop for Civ6BridgeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Encode a Civ VI No-TUN tunnel frame.
pub fn encode_tunnel_frame(kind: u8, port_or_status: u16, req_id: u32, payload: &[u8]) -> Vec<u8> {
    if kind == FRAME_SESSION {
        let mut out = Vec::with_capacity(1 + payload.len());
        out.push(FRAME_SESSION);
        out.extend_from_slice(payload);
        out
    } else {
        let mut out = Vec::with_capacity(7 + payload.len());
        out.push(kind);
        out.extend_from_slice(&port_or_status.to_be_bytes());
        out.extend_from_slice(&req_id.to_be_bytes());
        out.extend_from_slice(payload);
        out
    }
}

/// Decode a Civ VI No-TUN tunnel frame.
pub fn decode_tunnel_frame(buf: &[u8]) -> Option<(u8, u16, u32, &[u8])> {
    let &kind = buf.first()?;
    match kind {
        FRAME_SESSION if buf.len() > 1 && buf.len() - 1 <= GAME_UDP_BUF_SIZE => {
            Some((FRAME_SESSION, 0, 0, &buf[1..]))
        }
        FRAME_DISC_REQ | FRAME_DISC_RESP | FRAME_PROBE_REQ | FRAME_PROBE_RESP if buf.len() >= 7 => {
            let port_or_status = u16::from_be_bytes([buf[1], buf[2]]);
            let req_id = u32::from_be_bytes([buf[3], buf[4], buf[5], buf[6]]);
            Some((kind, port_or_status, req_id, &buf[7..]))
        }
        _ => None,
    }
}

/// Query a local Civ VI host lobby on `127.0.0.1:62900..=62903`, validating loopback source
/// port, payload size (rejecting truncated > `GAME_UDP_BUF_SIZE` packets), and `FLANLobby`
/// response magic (`59 60 69 9B`).
/// First packet waits for the full `first_wait` budget; subsequent fragmented packets use a short tail window.
async fn query_local_civ6_lobby(
    req_bytes: &[u8],
    first_wait: Duration,
) -> (u16, Vec<Vec<u8>>) {
    let Ok(local_s) = bind_udp_v4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), false) else {
        return (0, Vec::new());
    };
    for port in CIV6_DISCOVERY_PORT_START..=CIV6_DISCOVERY_PORT_END {
        let _ = local_s
            .send_to(req_bytes, SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
            .await;
    }

    let mut replies = Vec::new();
    let mut hit_port: u16 = 0;
    let mut rbuf = [0u8; GAME_UDP_BUF_SIZE + 1];
    let deadline = Instant::now() + first_wait;

    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        let wait = if !replies.is_empty() {
            remain.min(Duration::from_millis(180))
        } else {
            remain
        };
        match timeout(wait, local_s.recv_from(&mut rbuf)).await {
            Ok(Ok((rn, src))) => {
                if rn > GAME_UDP_BUF_SIZE {
                    tracing::debug!("Civ6 local discovery reply exceeded {GAME_UDP_BUF_SIZE}B, dropped");
                    continue;
                }
                if !src.ip().is_loopback()
                    || !is_civ6_discovery_port(src.port())
                    || (hit_port != 0 && src.port() != hit_port)
                    || !is_civ6_discovery_response(&rbuf[..rn])
                {
                    continue;
                }
                if hit_port == 0 {
                    hit_port = src.port();
                }
                if replies.len() < 32 {
                    replies.push(rbuf[..rn].to_vec());
                }
            }
            Ok(Err(e)) if is_transient_udp_recv_err(&e) => continue,
            _ => break,
        }
    }

    (hit_port, replies)
}

/// One-shot TUN/L3 probe to verify whether a Civ VI LAN lobby is responding on `target_ip:62900..=62903`.
/// When `local_vip` is provided, binds to `(local_vip, 0)` first so traffic routes over the EasyTier
/// virtual NIC rather than an unrelated physical adapter.
pub async fn probe_host_civ6_room(
    target_ip: &str,
    local_vip: Option<Ipv4Addr>,
) -> Result<(usize, usize), String> {
    let ip: Ipv4Addr = target_ip
        .parse()
        .map_err(|_| format!("无效的目标 IP 地址: {target_ip}"))?;
    let sock = match local_vip {
        Some(vip) => match bind_udp_v4(SocketAddrV4::new(vip, 0), false) {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(
                    "Civ6 TUN probe failed to bind local virtual IP {vip} ({e}); falling back to 0.0.0.0"
                );
                bind_udp_v4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0), false)
                    .map_err(|e2| format!("绑定文明 6 探测端口失败: {e2}"))?
            }
        },
        None => bind_udp_v4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0), false)
            .map_err(|e| format!("绑定文明 6 探测端口失败: {e}"))?,
    };

    let mut sent_any = false;
    let mut last_err = None;
    for port in CIV6_DISCOVERY_PORT_START..=CIV6_DISCOVERY_PORT_END {
        let dst = SocketAddrV4::new(ip, port);
        match sock.send_to(&CIV6_DISCOVERY_PAYLOAD, dst).await {
            Ok(_) => sent_any = true,
            Err(e) => last_err = Some(e),
        }
    }
    if !sent_any {
        return Err(format!(
            "发送 62900-62903 发现包失败: {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "未知错误".to_string())
        ));
    }

    let mut packets = 0usize;
    let mut total_bytes = 0usize;
    let mut buf = [0u8; GAME_UDP_BUF_SIZE + 1];
    let deadline = Instant::now() + Duration::from_millis(850);

    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        let wait = if packets > 0 {
            remain.min(Duration::from_millis(180))
        } else {
            remain
        };
        match timeout(wait, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, src))) => {
                if n > GAME_UDP_BUF_SIZE {
                    continue;
                }
                if src.ip() != std::net::IpAddr::V4(ip)
                    || !is_civ6_discovery_port(src.port())
                    || !is_civ6_discovery_response(&buf[..n])
                {
                    continue;
                }
                packets += 1;
                total_bytes += n;
            }
            Ok(Err(e)) if is_transient_udp_recv_err(&e) => continue,
            _ => break,
        }
    }

    if packets == 0 {
        Err(format!(
            "未收到 {target_ip}:62900-62903 有效文明 6 房间响应。请确认房主已在文明 6 中创建「局域网」房间且防火墙已放行 UDP 62900/62056。"
        ))
    } else {
        Ok((packets, total_bytes))
    }
}

/// One-shot No-TUN probe over the active EasyTier UDP tunnel (`127.0.0.1:<port>` -> `host_vip:38669`).
/// Distinguishes tunnel/host-bridge unreachable from host Civ VI not hosting a lobby yet.
pub async fn probe_notun_civ6_room(
    easytier_local_tunnel_port: u16,
) -> Result<(usize, usize), String> {
    let sock = bind_udp_v4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), false)
        .map_err(|e| format!("绑定免权限探测端口失败: {e}"))?;
    let tunnel_dst = SocketAddrV4::new(Ipv4Addr::LOCALHOST, easytier_local_tunnel_port);
    let expected_src = SocketAddr::V4(tunnel_dst);
    let req_id = NEXT_PROBE_REQ_ID.fetch_add(1, Ordering::Relaxed);
    let frame = encode_tunnel_frame(FRAME_PROBE_REQ, 0, req_id, &CIV6_DISCOVERY_PAYLOAD);
    sock.send_to(&frame, tunnel_dst)
        .await
        .map_err(|e| format!("发送免权限隧道探测包失败: {e}"))?;

    let mut bridge_alive = false;
    let mut bridge_busy = false;
    let mut packets = 0usize;
    let mut total_bytes = 0usize;
    let mut buf = [0u8; TUNNEL_UDP_BUF_SIZE];
    let deadline = Instant::now() + Duration::from_millis(1200);

    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        let wait = if packets > 0 {
            remain.min(Duration::from_millis(200))
        } else {
            remain
        };
        match timeout(wait, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, src))) => {
                if src != expected_src || n >= TUNNEL_UDP_BUF_SIZE {
                    continue;
                }
                let Some((kind, port_or_status, resp_id, payload)) = decode_tunnel_frame(&buf[..n])
                else {
                    continue;
                };
                if kind != FRAME_PROBE_RESP || resp_id != req_id {
                    continue;
                }
                bridge_alive = true;
                if port_or_status == u16::MAX {
                    bridge_busy = true;
                    break;
                }
                if port_or_status == 0 {
                    break;
                }
                if is_civ6_discovery_port(port_or_status)
                    && payload.len() <= GAME_UDP_BUF_SIZE
                    && is_civ6_discovery_response(payload)
                {
                    packets += 1;
                    total_bytes += payload.len();
                }
            }
            Ok(Err(e)) if is_transient_udp_recv_err(&e) => continue,
            _ => break,
        }
    }

    if packets > 0 {
        Ok((packets, total_bytes))
    } else if bridge_busy {
        Err("免权限隧道与房主桥接已连通，但当前探测请求较多（房主桥接繁忙），请稍后重试。".to_string())
    } else if bridge_alive {
        Err(
            "免权限隧道与房主桥接已连通，但房主本机文明 6（62900-62903）未响应。请确认房主已在游戏内创建「局域网」房间。"
                .to_string(),
        )
    } else {
        Err(format!(
            "免权限隧道探测超时（本地映射端口 {easytier_local_tunnel_port} 无房主桥接响应）。请确认房主同样处于免权限模式并已开启文明 6 增强（若房主为 TUN 模式，请双方统一使用 TUN 模式）。"
        ))
    }
}

/// Start Civ VI L3 Discovery Helper for TUN (Virtual LAN) mode.
/// Watches newly opened Civ VI ephemeral ports (and re-probes active ports when target VIP changes)
/// and unicasts `8d e8 fc 70` from `(local_vip, ephem_port)` to `(target_host_vip, 62900..=62903)`
/// as well as online room peers so anyone hosting a LAN lobby in the room appears in Civ VI's LAN list!
pub fn start_tun_l3_discovery_helper(
    mut target_rx: watch::Receiver<Civ6TunDiscoveryConfig>,
    peer_vips: Option<Arc<RwLock<Vec<Ipv4Addr>>>>,
) -> Civ6BridgeHandle {
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let counters = Arc::new(Civ6BridgeCounters::default());
    let counters_clone = counters.clone();

    let task = tokio::spawn(async move {
        let initial = *target_rx.borrow();
        counters_clone
            .set_activity(format!(
                "TUN 发现补发已就绪：监听文明 6 刷新动作 -> 定向发往房主 {} 及同房间在线成员 (62900-62903)",
                initial.target_host_vip
            ))
            .await;

        let mut baseline_done = false;
        let mut known_ports: HashSet<(u32, u16)> = HashSet::new();
        let mut pending_rediscover: HashSet<(u32, u16)> = HashSet::new();
        let mut retry_counts: HashMap<(u32, u16), u8> = HashMap::new();
        // Track (last_sent_time, target_version_sent_for) per (pid, port) so a target change
        // within the debounce window defers instead of permanently skipping the new target.
        let mut last_sent: HashMap<(u32, u16), (Instant, u64)> = HashMap::new();
        let mut poll_interval = Duration::from_millis(60);
        let mut target_version: u64 = 1;
        let mut queue_all_current_on_next_tick = false;
        let mut last_seen_peers: HashSet<Ipv4Addr> = HashSet::new();

        loop {
            tokio::select! {
                res = shutdown_rx.changed() => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                res = target_rx.changed() => {
                    match res {
                        Ok(()) => {
                            target_version = target_version.wrapping_add(1);
                            queue_all_current_on_next_tick = true;
                            retry_counts.clear();
                            poll_interval = Duration::from_millis(20);
                        }
                        Err(_) => break,
                    }
                }
                _ = tokio::time::sleep(poll_interval) => {
                    let insp = tokio::task::spawn_blocking(inspect_local_civ6)
                        .await
                        .unwrap_or_default();
                    if insp.inspection_failed {
                        poll_interval = Duration::from_millis(120);
                        continue;
                    }
                    if !insp.running {
                        known_ports.clear();
                        pending_rediscover.clear();
                        retry_counts.clear();
                        last_sent.clear();
                        baseline_done = false;
                        queue_all_current_on_next_tick = false;
                        poll_interval = Duration::from_millis(400);
                        continue;
                    }
                    poll_interval = Duration::from_millis(60);

                    let current: HashSet<(u32, u16)> = insp.candidates.keys().copied().collect();
                    // Drop ports that no longer exist from all tracking sets.
                    known_ports.retain(|k| current.contains(k));
                    pending_rediscover.retain(|k| current.contains(k));
                    retry_counts.retain(|k, _| current.contains(k));

                    // Detect newly joined room members so existing open discovery ports also probe them.
                    let mut new_peer_arrived = false;
                    if let Some(ref peers_lock) = peer_vips {
                        let peers = peers_lock.read().await;
                        let cur_set: HashSet<Ipv4Addr> = peers.iter().copied().collect();
                        if cur_set.iter().any(|p| !last_seen_peers.contains(p)) {
                            new_peer_arrived = !last_seen_peers.is_empty();
                        }
                        last_seen_peers = cur_set;
                    }
                    if new_peer_arrived && !current.is_empty() {
                        target_version = target_version.wrapping_add(1);
                        queue_all_current_on_next_tick = true;
                    }

                    if !baseline_done {
                        baseline_done = true;
                        if current.len() <= MAX_INITIAL_EXISTING_CANDIDATES {
                            pending_rediscover.extend(current.iter().copied());
                        } else {
                            known_ports = current.clone();
                        }
                    } else if queue_all_current_on_next_tick {
                        queue_all_current_on_next_tick = false;
                        pending_rediscover.extend(current.iter().copied());
                    } else {
                        for &k in current.difference(&known_ports) {
                            pending_rediscover.insert(k);
                        }
                    }

                    if pending_rediscover.is_empty() {
                        continue;
                    }

                    let mut to_probe: Vec<(u32, u16)> = pending_rediscover.iter().copied().collect();
                    to_probe.sort_unstable();
                    to_probe.truncate(MAX_INITIAL_EXISTING_CANDIDATES);

                    let cfg = *target_rx.borrow();
                    let mut targets: Vec<Ipv4Addr> = Vec::with_capacity(MAX_TUN_DISCOVERY_TARGETS);
                    if cfg.target_host_vip != cfg.local_vip {
                        targets.push(cfg.target_host_vip);
                    }
                    if let Some(ref peers_lock) = peer_vips {
                        let peers = peers_lock.read().await;
                        for &p in peers.iter() {
                            if p != cfg.local_vip && !targets.contains(&p) {
                                targets.push(p);
                                if targets.len() >= MAX_TUN_DISCOVERY_TARGETS {
                                    break;
                                }
                            }
                        }
                    }
                    if targets.is_empty() {
                        targets.push(cfg.target_host_vip);
                    }

                    let now = Instant::now();
                    last_sent.retain(|_, (ts, _)| now.duration_since(*ts) < Duration::from_secs(10));

                    for (pid, ephem_port) in to_probe {
                        let key = (pid, ephem_port);
                        if let Some(&(prev_ts, prev_ver)) = last_sent.get(&key) {
                            if now.duration_since(prev_ts) < Duration::from_millis(350) {
                                if prev_ver == target_version {
                                    pending_rediscover.remove(&key);
                                    known_ports.insert(key);
                                }
                                // Otherwise keep `key` in `pending_rediscover` so it sends once debounce expires.
                                continue;
                            }
                        }

                        match send_l3_discovery_from_ephem(cfg.local_vip, ephem_port, &targets) {
                            Ok(sent_count) if sent_count > 0 => {
                                pending_rediscover.remove(&key);
                                known_ports.insert(key);
                                retry_counts.remove(&key);
                                last_sent.insert(key, (now, target_version));
                                counters_clone.discovery_requests.fetch_add(1, Ordering::Relaxed);
                                counters_clone.set_activity(format!(
                                    "已从 {}:{} 向 {} 个成员（含 {}）补发房间发现包 (62900-62903)",
                                    cfg.local_vip,
                                    ephem_port,
                                    targets.len(),
                                    cfg.target_host_vip
                                )).await;
                            }
                            Ok(_) => {
                                pending_rediscover.remove(&key);
                                known_ports.insert(key);
                            }
                            Err(e) => {
                                let attempts = retry_counts.entry(key).or_insert(0);
                                *attempts = attempts.saturating_add(1);
                                if *attempts >= MAX_PORT_SEND_RETRIES {
                                    pending_rediscover.remove(&key);
                                    known_ports.insert(key);
                                }
                                tracing::debug!(
                                    "Civ6 L3 discovery bind/send from {}:{} failed (attempt {attempts}): {e}",
                                    cfg.local_vip,
                                    ephem_port
                                );
                                counters_clone.set_activity(format!(
                                    "尝试从 {}:{} 补发发现包失败（{e}），请检查虚拟网卡与防火墙状态",
                                    cfg.local_vip,
                                    ephem_port
                                )).await;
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

fn send_l3_discovery_from_ephem(
    local_vip: Ipv4Addr,
    ephem_port: u16,
    targets: &[Ipv4Addr],
) -> std::io::Result<usize> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    disable_udp_connreset(&sock);
    let bind_addr = SocketAddrV4::new(local_vip, ephem_port);
    sock.bind(&bind_addr.into())?;

    let mut sent = 0usize;
    let mut last_err = None;
    // Send 62900 to all targets first (highest probability), then cover fallback ports 62901..=62903.
    for port in CIV6_DISCOVERY_PORT_START..=CIV6_DISCOVERY_PORT_END {
        for &target in targets {
            let dst = SocketAddrV4::new(target, port);
            match sock.send_to(&CIV6_DISCOVERY_PAYLOAD, &dst.into()) {
                Ok(_) => sent += 1,
                Err(e) => last_err = Some(e),
            }
        }
    }
    if sent == 0 {
        if let Some(e) = last_err {
            return Err(e);
        }
    }
    Ok(sent)
}

/// Start Civ VI Host Bridge for No-TUN (driver-free) mode.
/// Listens on `127.0.0.1:38669` (exposed to clients via EasyTier `--port-forward`)
/// and forwards discovery (62900-62903), tunnel probes, and session (62056) packets to local Civ VI
/// using isolated fake loopback IPs (`127.0.127.2..200`).
pub async fn start_notun_host_bridge() -> Result<Civ6BridgeHandle, String> {
    let tunnel_sock = Arc::new(
        bind_udp_v4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, CIV6_TUNNEL_PORT), false)
            .map_err(|e| format!("绑定文明 6 宿主隧道端口 {CIV6_TUNNEL_PORT} 失败: {e}"))?,
    );

    // Non-fatal preflight check: verify whether loopback FakeIP:62056 binding works alongside local Civ VI.
    let fake_bind_preflight_ok = bind_udp_v4(
        SocketAddrV4::new(Ipv4Addr::new(127, 0, 127, 201), CIV6_SESSION_PORT),
        false,
    )
    .is_ok();

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let counters = Arc::new(Civ6BridgeCounters::default());
    if fake_bind_preflight_ok {
        counters
            .set_activity(format!(
                "免权限房主桥接已启动 (127.0.0.1:{CIV6_TUNNEL_PORT} <-> 62900-62903/62056)"
            ))
            .await;
    } else {
        tracing::warn!(
            "Civ6 No-TUN host bridge preflight failed to bind 127.0.127.201:{CIV6_SESSION_PORT}; session forwarding may fail if Civ VI holds an exclusive 0.0.0.0:62056 bind"
        );
        counters
            .set_activity(format!(
                "免权限房主桥接已启动（警告：127.0.127.x:{CIV6_SESSION_PORT} 预检被占用，若无法进房请改用 TUN 模式）"
            ))
            .await;
    }

    const MAX_PEER_SESSIONS: usize = 64;
    const MAX_DISC_INFLIGHT: usize = 16;
    const PEER_SESSION_IDLE_TTL_MS: u64 = 180_000;
    struct PeerSessionEntry {
        octet: u8,
        sock: Arc<UdpSocket>,
        /// Milliseconds since `bridge_epoch` (updated ONLY on inbound client -> bridge traffic;
        /// outbound host -> client replies never refresh it, so idle eviction only uses this).
        last_inbound_ms: Arc<AtomicU64>,
        reader_task: JoinHandle<()>,
    }

    let bridge_epoch = Instant::now();
    let peer_sessions: Arc<Mutex<HashMap<SocketAddr, PeerSessionEntry>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let disc_sem = Arc::new(tokio::sync::Semaphore::new(MAX_DISC_INFLIGHT));
    // Start at 0 so the first allocated FakeIP is `127.0.127.2` (`.1` is reserved for fake host).
    let next_fake_octet = Arc::new(AtomicU64::new(0));

    let counters_loop = counters.clone();
    let sock_loop = tunnel_sock.clone();
    let sessions_loop = peer_sessions.clone();
    let shutdown_clone = shutdown_rx.clone();

    let main_task = tokio::spawn(async move {
        let mut buf = [0u8; TUNNEL_UDP_BUF_SIZE];
        let mut disc_tasks: JoinSet<()> = JoinSet::new();
        let mut cleanup_tick = tokio::time::interval(Duration::from_secs(30));
        cleanup_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                res = shutdown_rx.changed() => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                Some(_) = disc_tasks.join_next(), if !disc_tasks.is_empty() => {}
                _ = cleanup_tick.tick() => {
                    let now_ms = bridge_epoch.elapsed().as_millis() as u64;
                    let mut map = sessions_loop.lock().await;
                    let expired: Vec<SocketAddr> = map
                        .iter()
                        .filter(|(_, entry)| {
                            now_ms.saturating_sub(entry.last_inbound_ms.load(Ordering::Relaxed)) > PEER_SESSION_IDLE_TTL_MS
                                || entry.reader_task.is_finished()
                        })
                        .map(|(k, _)| *k)
                        .collect();
                    for k in expired {
                        if let Some(removed) = map.remove(&k) {
                            removed.reader_task.abort();
                        }
                    }
                }
                res = sock_loop.recv_from(&mut buf) => {
                    let (n, client_addr) = match res {
                        Ok(v) => v,
                        Err(e) if is_transient_udp_recv_err(&e) => continue,
                        Err(_) => continue,
                    };
                    if n >= TUNNEL_UDP_BUF_SIZE {
                        continue;
                    }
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
                            disc_tasks.spawn(async move {
                                let _permit = permit;
                                let (_hit_port, replies) =
                                    query_local_civ6_lobby(&req_bytes, Duration::from_millis(650)).await;
                                for r in replies {
                                    let frame = encode_tunnel_frame(FRAME_DISC_RESP, ephem_port, req_id, &r);
                                    if reply_sock.send_to(&frame, client_addr).await.is_ok() {
                                        c.discovery_responses.fetch_add(1, Ordering::Relaxed);
                                        c.set_activity(format!("已向 {client_addr} 转发房主房间信息 ({}B)", r.len())).await;
                                    }
                                }
                            });
                        }
                        FRAME_PROBE_REQ => {
                            let Ok(permit) = disc_sem.clone().try_acquire_owned() else {
                                let busy = encode_tunnel_frame(FRAME_PROBE_RESP, u16::MAX, req_id, &[]);
                                let _ = sock_loop.send_to(&busy, client_addr).await;
                                continue;
                            };
                            let reply_sock = sock_loop.clone();
                            let req_bytes = if payload.is_empty() {
                                CIV6_DISCOVERY_PAYLOAD.to_vec()
                            } else {
                                payload.to_vec()
                            };
                            disc_tasks.spawn(async move {
                                let _permit = permit;
                                let (hit_port, replies) =
                                    query_local_civ6_lobby(&req_bytes, Duration::from_millis(650)).await;
                                if replies.is_empty() {
                                    let frame = encode_tunnel_frame(FRAME_PROBE_RESP, 0, req_id, &[]);
                                    let _ = reply_sock.send_to(&frame, client_addr).await;
                                } else {
                                    for r in replies {
                                        let frame = encode_tunnel_frame(FRAME_PROBE_RESP, hit_port, req_id, &r);
                                        let _ = reply_sock.send_to(&frame, client_addr).await;
                                    }
                                }
                            });
                        }
                        FRAME_SESSION => {
                            if payload.len() > GAME_UDP_BUF_SIZE {
                                continue;
                            }
                            counters_loop.session_rx_packets.fetch_add(1, Ordering::Relaxed);
                            let now_ms = bridge_epoch.elapsed().as_millis() as u64;
                            let sess_sock = {
                                let mut map = sessions_loop.lock().await;
                                let mut evicted_octets: HashSet<u8> = HashSet::new();
                                let expired: Vec<SocketAddr> = map
                                    .iter()
                                    .filter(|(_, entry)| {
                                        now_ms.saturating_sub(entry.last_inbound_ms.load(Ordering::Relaxed))
                                            > PEER_SESSION_IDLE_TTL_MS
                                            || entry.reader_task.is_finished()
                                    })
                                    .map(|(k, _)| *k)
                                    .collect();
                                for k in expired {
                                    if let Some(removed) = map.remove(&k) {
                                        evicted_octets.insert(removed.octet);
                                        removed.reader_task.abort();
                                    }
                                }
                                let reusable = if map
                                    .get(&client_addr)
                                    .is_some_and(|entry| !entry.reader_task.is_finished())
                                {
                                    if let Some(entry) = map.get(&client_addr) {
                                        entry.last_inbound_ms.store(now_ms, Ordering::Relaxed);
                                        Some(entry.sock.clone())
                                    } else {
                                        None
                                    }
                                } else {
                                    if let Some(stale) = map.remove(&client_addr) {
                                        evicted_octets.insert(stale.octet);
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
                                            .min_by_key(|(_, e)| e.last_inbound_ms.load(Ordering::Relaxed))
                                            .map(|(k, _)| *k)
                                        {
                                            if let Some(evicted) = map.remove(&oldest_key) {
                                                evicted_octets.insert(evicted.octet);
                                                evicted.reader_task.abort();
                                            }
                                        }
                                    }
                                    let in_use: HashSet<u8> = map.values().map(|e| e.octet).collect();
                                    let mut bound_pair: Option<(u8, UdpSocket)> = None;
                                    // Pass 1 skips just-evicted octets (their reader tasks may still be
                                    // releasing 127.0.127.x:62056); Pass 2 falls back to any free octet.
                                    for allow_evicted in [false, true] {
                                        for _ in 0..199 {
                                            let raw = next_fake_octet.fetch_add(1, Ordering::Relaxed);
                                            let octet = ((raw % 199) + 2) as u8; // 2..=200 (never collide with fake host .1)
                                            if in_use.contains(&octet)
                                                || (!allow_evicted && evicted_octets.contains(&octet))
                                            {
                                                continue;
                                            }
                                            let fake_ip = Ipv4Addr::new(127, 0, 127, octet);
                                            if let Ok(s) = bind_udp_v4(
                                                SocketAddrV4::new(fake_ip, CIV6_SESSION_PORT),
                                                false,
                                            ) {
                                                bound_pair = Some((octet, s));
                                                break;
                                            }
                                        }
                                        if bound_pair.is_some() {
                                            break;
                                        }
                                    }
                                    if let Some((octet, s)) = bound_pair {
                                        let arc_s = Arc::new(s);
                                        let last_inbound_ms = Arc::new(AtomicU64::new(now_ms));
                                        let reader_s = arc_s.clone();
                                        let back_tunnel = sock_loop.clone();
                                        let c = counters_loop.clone();
                                        let mut s_rx = shutdown_clone.clone();
                                        let reader_task = tokio::spawn(async move {
                                            let mut sbuf = [0u8; GAME_UDP_BUF_SIZE + 1];
                                            loop {
                                                tokio::select! {
                                                    res = s_rx.changed() => {
                                                        if res.is_err() || *s_rx.borrow() { break; }
                                                    }
                                                    r = reader_s.recv_from(&mut sbuf) => {
                                                        match r {
                                                            Ok((sn, _)) => {
                                                                if sn > GAME_UDP_BUF_SIZE {
                                                                    continue;
                                                                }
                                                                // Outbound host->client traffic intentionally does
                                                                // NOT touch `last_inbound_ms`.
                                                                let frame = encode_tunnel_frame(FRAME_SESSION, 0, 0, &sbuf[..sn]);
                                                                if back_tunnel.send_to(&frame, client_addr).await.is_ok() {
                                                                    c.session_tx_packets.fetch_add(1, Ordering::Relaxed);
                                                                }
                                                            }
                                                            Err(e) if is_transient_udp_recv_err(&e) => {
                                                                continue;
                                                            }
                                                            Err(_) => break,
                                                        }
                                                    }
                                                }
                                            }
                                        });
                                        map.insert(
                                            client_addr,
                                            PeerSessionEntry {
                                                octet,
                                                sock: arc_s.clone(),
                                                last_inbound_ms,
                                                reader_task,
                                            },
                                        );
                                        Some(arc_s)
                                    } else {
                                        tracing::warn!(
                                            "Civ6 No-TUN host bridge failed to allocate 127.0.127.x:62056 for {client_addr}"
                                        );
                                        counters_loop
                                            .set_activity(
                                                "无法为加入者分配 127.0.127.x:62056 映射端口（可能被本机文明 6 独占或冲突，建议改用 TUN 模式）",
                                            )
                                            .await;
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

        // Clean shutdown: abort all discovery and peer reader tasks up front, then drain concurrently
        // under ONE shared 300ms deadline so all bound sockets (`38669` and `127.0.127.x:62056`) drop promptly.
        disc_tasks.abort_all();
        let drained: Vec<PeerSessionEntry> = {
            let mut map = sessions_loop.lock().await;
            map.drain().map(|(_, v)| v).collect()
        };
        for entry in &drained {
            entry.reader_task.abort();
        }
        let mut reader_handles: Vec<JoinHandle<()>> =
            drained.into_iter().map(|entry| entry.reader_task).collect();
        let drain_deadline = tokio::time::Instant::now() + Duration::from_millis(300);
        let _ = await_join_handles_concurrently(&mut reader_handles, drain_deadline).await;
        let _ = timeout(Duration::from_millis(300), async {
            while disc_tasks.join_next().await.is_some() {}
        })
        .await;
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
        bind_udp_v4(
            SocketAddrV4::new(fake_host_ip, CIV6_DISCOVERY_PORT_START),
            true,
        )
        .map_err(|e| {
            format!(
                "绑定假房主发现端口 {fake_host_ip}:{CIV6_DISCOVERY_PORT_START} 失败: {e}"
            )
        })?,
    );
    let fake_sess_sock = Arc::new(
        bind_udp_v4(SocketAddrV4::new(fake_host_ip, CIV6_SESSION_PORT), true).map_err(|e| {
            format!("绑定假房主会话端口 {fake_host_ip}:{CIV6_SESSION_PORT} 失败: {e}")
        })?,
    );
    let tunnel_sock = Arc::new(
        bind_udp_v4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), false)
            .map_err(|e| format!("绑定隧道本地端口失败: {e}"))?,
    );
    let tunnel_dst = SocketAddrV4::new(Ipv4Addr::LOCALHOST, easytier_local_tunnel_port);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let counters = Arc::new(Civ6BridgeCounters::default());
    counters
        .set_activity(format!(
            "免权限客户端桥接已启动（实验性双人兼容：假房主 {fake_host_ip} <-> EasyTier 端口 {easytier_local_tunnel_port}）"
        ))
        .await;

    let last_game_sess_addr: Arc<RwLock<Option<SocketAddr>>> = Arc::new(RwLock::new(None));
    let known_ephem_ports: Arc<RwLock<HashSet<u16>>> = Arc::new(RwLock::new(HashSet::new()));
    let pending_disc_reqs: Arc<RwLock<HashMap<u32, (u16, Instant)>>> =
        Arc::new(RwLock::new(HashMap::new()));

    // Task 1: Watch Civ6 ephemeral ports -> register pending req_id FIRST -> send DISC_REQ over tunnel
    let mut rx1 = shutdown_rx.clone();
    let t_sock1 = tunnel_sock.clone();
    let c1 = counters.clone();
    let ephem_ports1 = known_ephem_ports.clone();
    let pending_reqs1 = pending_disc_reqs.clone();
    let game_addr1 = last_game_sess_addr.clone();
    let watch_task = tokio::spawn(async move {
        let mut baseline_done = false;
        let mut known: HashSet<(u32, u16)> = HashSet::new();
        let mut retry_counts: HashMap<(u32, u16), u8> = HashMap::new();
        let mut req_seq = 1u32;
        let mut poll_interval = Duration::from_millis(60);
        loop {
            tokio::select! {
                res = rx1.changed() => { if res.is_err() || *rx1.borrow() { break; } }
                _ = tokio::time::sleep(poll_interval) => {
                    let insp = tokio::task::spawn_blocking(inspect_local_civ6)
                        .await
                        .unwrap_or_default();
                    if insp.inspection_failed {
                        poll_interval = Duration::from_millis(120);
                        continue;
                    }
                    if !insp.running {
                        known.clear();
                        retry_counts.clear();
                        ephem_ports1.write().await.clear();
                        pending_reqs1.write().await.clear();
                        *game_addr1.write().await = None;
                        baseline_done = false;
                        poll_interval = Duration::from_millis(400);
                        continue;
                    }
                    poll_interval = Duration::from_millis(60);
                    let cur: HashSet<(u32, u16)> = insp.candidates.keys().copied().collect();
                    {
                        let mut port_set = ephem_ports1.write().await;
                        port_set.clear();
                        for &(_, p) in &cur {
                            port_set.insert(p);
                        }
                    }
                    known.retain(|k| cur.contains(k));
                    retry_counts.retain(|k, _| cur.contains(k));

                    let added: Vec<(u32, u16)> = if !baseline_done {
                        baseline_done = true;
                        if cur.len() <= MAX_INITIAL_EXISTING_CANDIDATES {
                            cur.iter().copied().collect()
                        } else {
                            known = cur;
                            Vec::new()
                        }
                    } else {
                        cur.difference(&known).copied().collect()
                    };

                    let now = Instant::now();
                    const MAX_PENDING_DISC_REQS: usize = 256;
                    {
                        let mut pending = pending_reqs1.write().await;
                        pending.retain(|_, (_, ts)| now.duration_since(*ts) < DISC_REQ_TTL);
                        while pending.len() > MAX_PENDING_DISC_REQS {
                            if let Some(oldest_key) = pending
                                .iter()
                                .min_by_key(|(_, (_, ts))| *ts)
                                .map(|(k, _)| *k)
                            {
                                pending.remove(&oldest_key);
                            } else {
                                break;
                            }
                        }
                    }

                    if added.is_empty() {
                        continue;
                    }

                    for (pid, ephem_port) in added {
                        let key = (pid, ephem_port);
                        req_seq = req_seq.wrapping_add(1).max(1);
                        let frame = encode_tunnel_frame(FRAME_DISC_REQ, ephem_port, req_seq, &CIV6_DISCOVERY_PAYLOAD);
                        // Register BEFORE sending so ultra-fast loopback replies never race ahead of registration!
                        {
                            let mut pending = pending_reqs1.write().await;
                            if pending.len() >= MAX_PENDING_DISC_REQS {
                                if let Some(oldest_key) = pending
                                    .iter()
                                    .min_by_key(|(_, (_, ts))| *ts)
                                    .map(|(k, _)| *k)
                                {
                                    pending.remove(&oldest_key);
                                }
                            }
                            pending.insert(req_seq, (ephem_port, now));
                        }
                        if t_sock1.send_to(&frame, tunnel_dst).await.is_ok() {
                            known.insert(key);
                            retry_counts.remove(&key);
                            c1.discovery_requests.fetch_add(1, Ordering::Relaxed);
                            c1.set_activity(format!("捕获文明 6 刷新端口 {ephem_port}，已通过隧道请求房主房间")).await;
                        } else {
                            pending_reqs1.write().await.remove(&req_seq);
                            let attempts = retry_counts.entry(key).or_insert(0);
                            *attempts = attempts.saturating_add(1);
                            if *attempts >= MAX_PORT_SEND_RETRIES {
                                known.insert(key);
                            }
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
        let mut buf = [0u8; GAME_UDP_BUF_SIZE + 1];
        loop {
            tokio::select! {
                res = rx2.changed() => { if res.is_err() || *rx2.borrow() { break; } }
                res = f_sess2.recv_from(&mut buf) => {
                    let (n, src) = match res {
                        Ok(v) => v,
                        Err(e) if is_transient_udp_recv_err(&e) => continue,
                        Err(_) => continue,
                    };
                    // Only accept local loopback packets within max payload bounds from a valid port.
                    if n > GAME_UDP_BUF_SIZE || src.port() == 0 || !src.ip().is_loopback() {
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
    let pending_reqs3 = pending_disc_reqs;
    let c3 = counters.clone();
    let expected_tunnel_src = SocketAddr::V4(tunnel_dst);
    let tunnel_recv_task = tokio::spawn(async move {
        let mut buf = [0u8; TUNNEL_UDP_BUF_SIZE];
        let mut disc_resp_counts: HashMap<u32, u8> = HashMap::new();
        loop {
            tokio::select! {
                res = rx3.changed() => { if res.is_err() || *rx3.borrow() { break; } }
                res = t_sock3.recv_from(&mut buf) => {
                    let (n, src) = match res {
                        Ok(v) => v,
                        Err(e) if is_transient_udp_recv_err(&e) => continue,
                        Err(_) => continue,
                    };
                    // Only accept well-sized frames coming from the local EasyTier tunnel endpoint
                    if src != expected_tunnel_src || n >= TUNNEL_UDP_BUF_SIZE {
                        continue;
                    }
                    let Some((kind, ephem_port, req_id, payload)) = decode_tunnel_frame(&buf[..n]) else {
                        continue;
                    };
                    match kind {
                        FRAME_DISC_RESP if ephem_port > 0 => {
                            if payload.len() > GAME_UDP_BUF_SIZE || !is_civ6_discovery_response(payload) {
                                continue;
                            }
                            // Strictly validate both `req_id` freshness and active local Civ6 UDP port
                            // so stale or forged replies cannot inject UDP packets to wrong ports.
                            let req_valid = {
                                let guard = pending_reqs3.read().await;
                                guard
                                    .get(&req_id)
                                    .is_some_and(|&(p, ts)| p == ephem_port && ts.elapsed() < DISC_REQ_TTL)
                            };
                            if !req_valid || !ephem_ports3.read().await.contains(&ephem_port) {
                                continue;
                            }
                            // Cap responses per single `req_id` (at most 8) to block reply amplification.
                            {
                                if disc_resp_counts.len() > 256 {
                                    let now = Instant::now();
                                    let guard = pending_reqs3.read().await;
                                    disc_resp_counts.retain(|id, _| {
                                        guard
                                            .get(id)
                                            .is_some_and(|&(_, ts)| now.duration_since(ts) < DISC_REQ_TTL)
                                    });
                                }
                                let cnt = disc_resp_counts.entry(req_id).or_insert(0);
                                if *cnt >= 8 {
                                    continue;
                                }
                                *cnt += 1;
                            }
                            let target = SocketAddrV4::new(Ipv4Addr::LOCALHOST, ephem_port);
                            if f_disc3.send_to(payload, target).await.is_ok() {
                                c3.discovery_responses.fetch_add(1, Ordering::Relaxed);
                                c3.set_activity(format!("已将房主房间信息注入本机文明 6 端口 {ephem_port}")).await;
                            }
                        }
                        FRAME_SESSION => {
                            if payload.len() > GAME_UDP_BUF_SIZE {
                                continue;
                            }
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
    use crate::adapters::civ6::detector::CIV6_DISCOVERY_RESPONSE_MAGIC;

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

        let probe_req = encode_tunnel_frame(FRAME_PROBE_REQ, 0, 99, &CIV6_DISCOVERY_PAYLOAD);
        let (pk, pport, pid, ppayload) = decode_tunnel_frame(&probe_req).unwrap();
        assert_eq!(pk, FRAME_PROBE_REQ);
        assert_eq!(pport, 0);
        assert_eq!(pid, 99);
        assert_eq!(ppayload, &CIV6_DISCOVERY_PAYLOAD);

        let probe_resp = encode_tunnel_frame(FRAME_PROBE_RESP, 62901, 99, &CIV6_DISCOVERY_RESPONSE_MAGIC);
        let (rk, rport, rid, rpayload) = decode_tunnel_frame(&probe_resp).unwrap();
        assert_eq!(rk, FRAME_PROBE_RESP);
        assert_eq!(rport, 62901);
        assert_eq!(rid, 99);
        assert_eq!(rpayload, &CIV6_DISCOVERY_RESPONSE_MAGIC);
    }

    #[tokio::test]
    async fn test_probe_notun_distinguishes_bridge_alive_vs_lobby_ready() {
        // 1. Bridge responds with discovered_port=0 (bridge online, game not hosting)
        let fake_tunnel = bind_udp_v4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), false).unwrap();
        let port = fake_tunnel.local_addr().unwrap().port();
        let srv = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            if let Ok((n, src)) = fake_tunnel.recv_from(&mut buf).await {
                if let Some((FRAME_PROBE_REQ, _, req_id, _)) = decode_tunnel_frame(&buf[..n]) {
                    let resp = encode_tunnel_frame(FRAME_PROBE_RESP, 0, req_id, &[]);
                    let _ = fake_tunnel.send_to(&resp, src).await;
                }
            }
        });
        let err = probe_notun_civ6_room(port).await.unwrap_err();
        assert!(err.contains("已连通"), "expected bridge-alive error, got: {err}");
        let _ = srv.await;

        // 2. Bridge responds with valid FLANLobby magic on fallback port 62901
        let fake_tunnel2 = bind_udp_v4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), false).unwrap();
        let port2 = fake_tunnel2.local_addr().unwrap().port();
        let srv2 = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            if let Ok((n, src)) = fake_tunnel2.recv_from(&mut buf).await {
                if let Some((FRAME_PROBE_REQ, _, req_id, _)) = decode_tunnel_frame(&buf[..n]) {
                    let mut payload = CIV6_DISCOVERY_RESPONSE_MAGIC.to_vec();
                    payload.extend_from_slice(b"{\"room\":\"test\"}");
                    let resp = encode_tunnel_frame(FRAME_PROBE_RESP, 62901, req_id, &payload);
                    let _ = fake_tunnel2.send_to(&resp, src).await;
                }
            }
        });
        let (pkts, bytes) = probe_notun_civ6_room(port2).await.unwrap();
        assert_eq!(pkts, 1);
        assert_eq!(bytes, 4 + 15);
        let _ = srv2.await;
    }

    #[tokio::test]
    async fn test_tun_helper_updates_target_and_stops_cleanly() {
        let initial = Civ6TunDiscoveryConfig {
            local_vip: Ipv4Addr::new(10, 144, 144, 2),
            target_host_vip: Ipv4Addr::new(10, 144, 144, 1),
        };
        let (tx, rx) = watch::channel(initial);
        let mut handle = start_tun_l3_discovery_helper(rx, None);
        let updated = Civ6TunDiscoveryConfig {
            local_vip: Ipv4Addr::new(10, 144, 144, 2),
            target_host_vip: Ipv4Addr::new(10, 144, 144, 5),
        };
        assert!(tx.send(updated).is_ok());
        handle.stop_async().await;
    }

    #[tokio::test]
    async fn test_notun_host_bridge_probe_and_deterministic_port_release() {
        let mut host = start_notun_host_bridge()
            .await
            .expect("host bridge should bind 127.0.0.1:38669");
        let err = probe_notun_civ6_room(CIV6_TUNNEL_PORT).await.unwrap_err();
        assert!(
            err.contains("已连通"),
            "expected bridge-alive status from host bridge, got: {err}"
        );
        host.stop_async().await;
        let mut host2 = start_notun_host_bridge()
            .await
            .expect("port 38669 must be immediately released after stop_async()");
        host2.stop_async().await;
    }
}
