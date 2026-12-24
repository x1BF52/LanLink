use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;

use crate::models::DetectedLanGame;
use crate::network::enumerate_local_ipv4_addrs;

/// Default generic LAN discovery port:
/// - 4445: Minecraft Java LAN multicast announce (`224.0.2.60:4445`) with automatic random-port
///   local TCP proxy rewriting so remote worlds appear directly in Minecraft's Multiplayer LAN list!
///
/// Bedrock (19132) / Source (27015) are bound on demand only when their game preset is toggled
/// so we never contend with local game server ports via Windows `SO_REUSEADDR` unless requested.
pub const DEFAULT_BROADCAST_PORTS: &[u16] = &[4445];

const ECHO_SUPPRESS_TTL: Duration = Duration::from_millis(500);
const DEDUPE_TTL: Duration = Duration::from_millis(500);
const MAX_DEDUPE_ENTRIES: usize = 256;
const QUERY_SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_QUERY_SESSIONS: usize = 64;
const MC_PROXY_IDLE_TIMEOUT: Duration = Duration::from_secs(45);
const MAX_MC_TCP_PROXIES: usize = 16;

// Remote-peer -> local broadcast forwarding rate limits (sliding 1s window).
const FORWARD_RATE_WINDOW: Duration = Duration::from_secs(1);
const MAX_FORWARD_PACKETS_PER_PEER_PER_SEC: usize = 25;
const MAX_FORWARD_PACKETS_GLOBAL_PER_SEC: usize = 120;
const FORWARD_RATE_LOG_INTERVAL: Duration = Duration::from_secs(5);
const MAX_RATE_LIMIT_PEERS: usize = 256;

/// Parse a Minecraft Java LAN multicast payload:
/// `[MOTD]Alice's World[/MOTD][AD]54321[/AD]` -> `Some(("Alice's World", 54321))`.
/// Locate the real `[AD]<port>[/AD]` value byte range strictly after `[/MOTD]` (using `rfind("[AD]")`
/// so a forged `[AD]` inside the MOTD text can never shadow the genuine port tag).
fn find_mc_ad_value_range(text: &str) -> Option<(usize, usize)> {
    let search_base = if let Some(m_start) = text.find("[MOTD]") {
        let content_start = m_start + 6;
        let rel_end = text[content_start..].find("[/MOTD]")?;
        content_start + rel_end + 7 // len("[/MOTD]") == 7
    } else {
        0
    };
    let tail = &text[search_base..];
    let rel_ad = tail.rfind("[AD]")?;
    let ad_start = search_base + rel_ad + 4;
    let ad_end = text[ad_start..].find("[/AD]")? + ad_start;
    Some((ad_start, ad_end))
}

pub fn parse_mc_java_announce(payload: &[u8]) -> Option<(String, u16)> {
    let text = std::str::from_utf8(payload).ok()?;
    let (ad_start, ad_end) = find_mc_ad_value_range(text)?;
    let port = text[ad_start..ad_end].trim().parse::<u16>().ok()?;
    if port == 0 {
        return None;
    }
    let motd = if let Some(m_start) = text.find("[MOTD]") {
        let content_start = m_start + 6;
        if let Some(m_rel_end) = text[content_start..].find("[/MOTD]") {
            text[content_start..content_start + m_rel_end]
                .trim()
                .to_string()
        } else {
            "Minecraft LAN".to_string()
        }
    } else {
        "Minecraft LAN".to_string()
    };
    Some((motd, port))
}

/// Rewrite `[AD]<old_port>[/AD]` inside a Minecraft Java LAN announce to `[AD]<new_port>[/AD]`,
/// preserving the original MOTD bytes cleanly.
pub fn rewrite_mc_java_announce_port(payload: &[u8], new_port: u16) -> Option<Vec<u8>> {
    if new_port == 0 {
        return None;
    }
    let text = std::str::from_utf8(payload).ok()?;
    let (ad_start, ad_end) = find_mc_ad_value_range(text)?;
    let orig_port = text[ad_start..ad_end].trim().parse::<u16>().ok()?;
    if orig_port == 0 {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 8);
    out.push_str(&text[..ad_start]);
    out.push_str(&new_port.to_string());
    out.push_str(&text[ad_end..]);
    Some(out.into_bytes())
}

/// Dual-mode universal LAN discovery relay (TUN mode):
/// 1. **Minecraft Java Smart LAN Relay (UDP 4445)**:
///    - On Host: sniffs local `[MOTD]...[/MOTD][AD]<random_port>[/AD]` announces (regardless of
///      random port like `54321`), exposes them in the UI, and forwards to all virtual LAN peers.
///    - On Client: spawns a lightweight local TCP proxy (`0.0.0.0:<ephem>` -> `peer_vip:<random_port>`),
///      rewrites `[AD]<random_port>[/AD]` to `[AD]<ephem>[/AD]`, and re-injects to `224.0.2.60:4445`
///      with explicit echo suppression so remote worlds appear directly in Minecraft's Multiplayer
///      LAN browser and connect with zero manual IP/port entry!
/// 2. **Stateful Query-Response NAT proxy** (e.g. Bedrock 19132, Source 27015): preserves local
///    client ephemeral ports so remote servers' unicast replies route straight back.
type DetectedGamesMap = Arc<RwLock<HashMap<(Ipv4Addr, u16), (DetectedLanGame, Instant)>>>;

pub struct LanBroadcastRelay {
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    pub forwarded_packets: Arc<AtomicU64>,
    pub ports: Vec<u16>,
    pub bound_ports: Vec<u16>,
    pub failed_ports: Vec<u16>,
    detected_games: DetectedGamesMap,
}

/// Lightweight sliding-window rate limiter for forwarding remote-peer broadcasts
/// onto the local physical/virtual LAN, preventing one misbehaving peer from causing a broadcast storm.
#[derive(Default)]
struct BroadcastRateLimiter {
    global: VecDeque<Instant>,
    per_peer: HashMap<Ipv4Addr, VecDeque<Instant>>,
    last_log: Option<Instant>,
    suppressed: u64,
}

impl BroadcastRateLimiter {
    fn prune_window(queue: &mut VecDeque<Instant>, now: Instant) {
        while queue
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) >= FORWARD_RATE_WINDOW)
        {
            queue.pop_front();
        }
    }

    fn allow(&mut self, peer: Ipv4Addr, now: Instant) -> bool {
        Self::prune_window(&mut self.global, now);
        if let Some(queue) = self.per_peer.get_mut(&peer) {
            Self::prune_window(queue, now);
        }

        let peer_count = self.per_peer.get(&peer).map_or(0, VecDeque::len);
        if self.global.len() >= MAX_FORWARD_PACKETS_GLOBAL_PER_SEC
            || peer_count >= MAX_FORWARD_PACKETS_PER_PEER_PER_SEC
        {
            self.suppressed = self.suppressed.saturating_add(1);
            let should_log = self
                .last_log
                .is_none_or(|ts| now.saturating_duration_since(ts) >= FORWARD_RATE_LOG_INTERVAL);
            if should_log {
                tracing::debug!(
                    "LAN broadcast forwarding rate limit hit for peer {peer}: suppressed {} packet(s)",
                    self.suppressed
                );
                self.last_log = Some(now);
                self.suppressed = 0;
            }
            return false;
        }

        self.global.push_back(now);
        self.per_peer.entry(peer).or_default().push_back(now);

        if self.per_peer.len() > MAX_RATE_LIMIT_PEERS {
            self.per_peer.retain(|_, queue| !queue.is_empty());
            if self.per_peer.len() > MAX_RATE_LIMIT_PEERS {
                if let Some(oldest_peer) = self
                    .per_peer
                    .iter()
                    .filter_map(|(ip, queue)| queue.back().map(|ts| (*ip, *ts)))
                    .min_by_key(|(_, ts)| *ts)
                    .map(|(ip, _)| ip)
                {
                    self.per_peer.remove(&oldest_peer);
                }
            }
        }

        true
    }
}

struct QueryProxySession {
    proxy_sock: Arc<UdpSocket>,
    last_used: Instant,
    pump_task: JoinHandle<()>,
}

impl Drop for QueryProxySession {
    fn drop(&mut self) {
        self.pump_task.abort();
    }
}

struct McTcpProxyEntry {
    local_port: u16,
    last_seen: Instant,
    active_conns: Arc<AtomicUsize>,
    accept_task: JoinHandle<()>,
}

impl Drop for McTcpProxyEntry {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

struct ActiveMcConnGuard(Arc<AtomicUsize>);

impl Drop for ActiveMcConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn spawn_mc_local_tcp_proxy(
    remote_ip: Ipv4Addr,
    remote_port: u16,
    local_vip: Ipv4Addr,
    mut allowed_local_ips: Vec<Ipv4Addr>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> std::io::Result<McTcpProxyEntry> {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).await?;
    let local_port = listener.local_addr()?.port();
    let target = SocketAddrV4::new(remote_ip, remote_port);
    let active_conns = Arc::new(AtomicUsize::new(0));
    let active_conns_accept = Arc::clone(&active_conns);

    let accept_task = tokio::spawn(async move {
        let conn_sem = Arc::new(tokio::sync::Semaphore::new(64));
        let mut last_ip_refresh: Option<Instant> = None;
        loop {
            tokio::select! {
                res = shutdown_rx.changed() => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    let Ok((mut inbound, peer_addr)) = accepted else {
                        break;
                    };
                    // Only allow connections originating from THIS machine (loopback or one of our
                    // own local/virtual interfaces) so physical LAN neighbors cannot reach the room.
                    // Refresh local interface list off the async runtime on cache miss.
                    let is_local_origin = match peer_addr.ip() {
                        std::net::IpAddr::V4(v4) => {
                            if v4.is_loopback() || v4 == local_vip || allowed_local_ips.contains(&v4) {
                                true
                            } else {
                                // Cooldown window (>= 2s) so external connection attempts cannot force
                                // expensive spawn_blocking interface enumerations or stall `accept()`.
                                let in_cooldown = last_ip_refresh
                                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
                                if in_cooldown {
                                    false
                                } else {
                                    last_ip_refresh = Some(Instant::now());
                                    let fresh = tokio::time::timeout(
                                        Duration::from_millis(800),
                                        tokio::task::spawn_blocking(enumerate_local_ipv4_addrs),
                                    )
                                    .await
                                    .ok()
                                    .and_then(|r| r.ok())
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter(|ip| {
                                        let o = ip.octets();
                                        !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
                                    })
                                    .collect::<Vec<Ipv4Addr>>();
                                    for ip in fresh {
                                        if !allowed_local_ips.contains(&ip) {
                                            allowed_local_ips.push(ip);
                                        }
                                    }
                                    if !allowed_local_ips.contains(&local_vip) {
                                        allowed_local_ips.push(local_vip);
                                    }
                                    allowed_local_ips.contains(&v4)
                                }
                            }
                        }
                        std::net::IpAddr::V6(v6) => v6.is_loopback(),
                    };
                    if !is_local_origin {
                        tracing::debug!("MC local TCP proxy rejected non-local peer {peer_addr}");
                        drop(inbound);
                        continue;
                    }
                    let Ok(permit) = conn_sem.clone().try_acquire_owned() else {
                        drop(inbound);
                        continue;
                    };
                    let _ = inbound.set_nodelay(true);
                    let mut conn_shutdown = shutdown_rx.clone();
                    let conn_active = Arc::clone(&active_conns_accept);
                    active_conns_accept.fetch_add(1, Ordering::Relaxed);
                    tokio::spawn(async move {
                        let _guard = ActiveMcConnGuard(conn_active);
                        let _permit = permit;
                        let connected = tokio::select! {
                            _ = conn_shutdown.changed() => None,
                            res = tokio::time::timeout(
                                Duration::from_secs(5),
                                TcpStream::connect(target),
                            ) => res.ok().and_then(|r| r.ok()),
                        };
                        if let Some(mut outbound) = connected {
                            let _ = outbound.set_nodelay(true);
                            tokio::select! {
                                _ = conn_shutdown.changed() => {}
                                _ = tokio::io::copy_bidirectional_with_sizes(
                                    &mut inbound,
                                    &mut outbound,
                                    65_536,
                                    65_536,
                                ) => {}
                            }
                        }
                    });
                }
            }
        }
    });

    Ok(McTcpProxyEntry {
        local_port,
        last_seen: Instant::now(),
        active_conns,
        accept_task,
    })
}

impl LanBroadcastRelay {
    pub fn start(
        ports: Vec<u16>,
        peer_ips_rx: Arc<RwLock<Vec<Ipv4Addr>>>,
        local_vip: Ipv4Addr,
        subnet_prefix: (u8, u8, u8),
        core_listen_port: u16,
    ) -> Result<Self, String> {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let forwarded_packets = Arc::new(AtomicU64::new(0));
        let detected_games: DetectedGamesMap = Arc::new(RwLock::new(HashMap::new()));
        let mut tasks = Vec::new();
        let mut bound_ports = Vec::new();
        let mut failed_ports = Vec::new();

        let clean_ports = crate::config::sanitize_broadcast_ports(&ports, core_listen_port);
        if clean_ports.is_empty() {
            return Err("广播转发端口列表为空或全部为系统保留端口".to_string());
        }

        let is_proxy_tun_ip = |ip: Ipv4Addr| -> bool {
            let o = ip.octets();
            o[0] == 198 && (o[1] == 18 || o[1] == 19)
        };
        let local_ifaces: Vec<Ipv4Addr> = enumerate_local_ipv4_addrs()
            .into_iter()
            .filter(|ip| !is_proxy_tun_ip(*ip))
            .collect();

        for &port in &clean_ports {
            let sock = match bind_reusable_udp(port) {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    tracing::warn!("LAN broadcast relay failed to bind UDP :{port}: {e}");
                    failed_ports.push(port);
                    continue;
                }
            };

            let send_sock = match bind_sender_udp(None, false) {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    tracing::warn!(
                        "LAN broadcast relay failed to bind sender UDP for :{port}: {e}"
                    );
                    failed_ports.push(port);
                    continue;
                }
            };

            // Dedicated local multicast re-injection sockets with `IP_MULTICAST_LOOP=true` & `TTL=1`
            // explicitly bound away from proxy TUN (`198.18.0.0/15`) so Minecraft Java's
            // LanServerDetector reliably receives `[AD]<local_proxy_port>[/AD]` without touching FlClash TUN.
            let local_mc_inject_socks: Vec<Arc<UdpSocket>> = if port == 4445 {
                let mut socks = Vec::new();
                if let Ok(s) = bind_sender_udp(Some(local_vip), true) {
                    socks.push(Arc::new(s));
                }
                if let Some(&phys_ip) = local_ifaces.iter().find(|ip| {
                    let o = ip.octets();
                    !(o[0] == subnet_prefix.0 && o[1] == subnet_prefix.1 && o[2] == subnet_prefix.2)
                }) {
                    if let Ok(s) = bind_sender_udp(Some(phys_ip), true) {
                        socks.push(Arc::new(s));
                    }
                }
                if socks.is_empty() {
                    if let Ok(s) = bind_sender_udp(None, true) {
                        socks.push(Arc::new(s));
                    }
                }
                socks
            } else {
                Vec::new()
            };

            if port == 4445 {
                let mc_group = Ipv4Addr::new(224, 0, 2, 60);
                let mut joined_any = false;
                if sock.join_multicast_v4(mc_group, local_vip).is_ok() {
                    joined_any = true;
                }
                for iface in &local_ifaces {
                    if *iface != local_vip && sock.join_multicast_v4(mc_group, *iface).is_ok() {
                        joined_any = true;
                    }
                }
                if !joined_any {
                    if let Err(e) = sock.join_multicast_v4(mc_group, Ipv4Addr::UNSPECIFIED) {
                        tracing::warn!(
                            "LAN broadcast relay failed to join multicast 224.0.2.60 on :{port}: {e}"
                        );
                    }
                }
            }

            bound_ports.push(port);
            let peers_ref = peer_ips_rx.clone();
            let counter = forwarded_packets.clone();
            let detected_ref = detected_games.clone();
            let mut rx = shutdown_rx.clone();
            let use_stateful_query_proxy = port != 4445;
            let mut allowed_proxy_ips = local_ifaces.clone();
            if !allowed_proxy_ips.contains(&local_vip) {
                allowed_proxy_ips.push(local_vip);
            }

            let handle = tokio::spawn(async move {
                let mut recent_hashes: HashMap<[u8; 8], Instant> = HashMap::new();
                let mut injected_echoes: HashMap<[u8; 8], Instant> = HashMap::new();
                let mut forward_rate_limiter = BroadcastRateLimiter::default();
                let mut query_sessions: HashMap<(SocketAddrV4, Ipv4Addr), QueryProxySession> =
                    HashMap::new();
                let mut mc_tcp_proxies: HashMap<(Ipv4Addr, u16), McTcpProxyEntry> = HashMap::new();
                let mut local_origin_ips: Vec<Ipv4Addr> = allowed_proxy_ips.clone();
                let mut last_local_ip_refresh = Instant::now();
                let mut buf = [0u8; 8192];
                let mut prune_tick = tokio::time::interval(Duration::from_secs(30));
                prune_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                loop {
                    tokio::select! {
                        res = rx.changed() => {
                            if res.is_err() || *rx.borrow() {
                                break;
                            }
                        }
                        _ = prune_tick.tick() => {
                            let now = Instant::now();
                            if !mc_tcp_proxies.is_empty() {
                                mc_tcp_proxies.retain(|_, p| {
                                    !p.accept_task.is_finished()
                                        && (now.duration_since(p.last_seen) < MC_PROXY_IDLE_TIMEOUT
                                            || p.active_conns.load(Ordering::Relaxed) > 0)
                                });
                            }
                            if !query_sessions.is_empty() {
                                query_sessions.retain(|_, s| {
                                    !s.pump_task.is_finished()
                                        && now.duration_since(s.last_used)
                                            < QUERY_SESSION_IDLE_TIMEOUT
                                });
                            }
                            recent_hashes.retain(|_, ts| now.duration_since(*ts) < DEDUPE_TTL);
                            injected_echoes
                                .retain(|_, ts| now.duration_since(*ts) < ECHO_SUPPRESS_TTL);
                        }
                        res = sock.recv_from(&mut buf) => {
                            let (n, src) = match res {
                                Ok(v) => v,
                                Err(_) => {
                                    tokio::time::sleep(Duration::from_millis(50)).await;
                                    continue;
                                }
                            };
                            if n == 0 { continue; }
                            if n >= buf.len() {
                                tracing::warn!("LAN broadcast packet on UDP :{port} hit {}B buffer cap and was truncated; dropping packet", buf.len());
                                continue;
                            }
                            let payload = &buf[..n];

                            let now = Instant::now();
                            if recent_hashes.len() > MAX_DEDUPE_ENTRIES {
                                recent_hashes.retain(|_, ts| now.duration_since(*ts) < DEDUPE_TTL);
                                if recent_hashes.len() > MAX_DEDUPE_ENTRIES * 2 {
                                    recent_hashes.clear();
                                }
                            }
                            if injected_echoes.len() > MAX_DEDUPE_ENTRIES {
                                injected_echoes.retain(|_, ts| now.duration_since(*ts) < ECHO_SUPPRESS_TTL);
                                if injected_echoes.len() > MAX_DEDUPE_ENTRIES * 2 {
                                    injected_echoes.clear();
                                }
                            }
                            if query_sessions.len() >= MAX_QUERY_SESSIONS {
                                query_sessions.retain(|_, s| {
                                    !s.pump_task.is_finished()
                                        && now.duration_since(s.last_used)
                                            < QUERY_SESSION_IDLE_TIMEOUT
                                });
                            }
                            if !mc_tcp_proxies.is_empty() {
                                mc_tcp_proxies.retain(|_, p| {
                                    !p.accept_task.is_finished()
                                        && (now.duration_since(p.last_seen) < MC_PROXY_IDLE_TIMEOUT
                                            || p.active_conns.load(Ordering::Relaxed) > 0)
                                });
                            }

                            let src_v4_addr = match src {
                                SocketAddr::V4(v4) => v4,
                                _ => continue,
                            };
                            let src_v4 = *src_v4_addr.ip();

                            let octets = src_v4.octets();
                            // Treat packets as arriving from the virtual LAN ONLY when the source IP
                            // both belongs to this room's `/24` AND matches a currently online EasyTier
                            // peer in `peers_ref`, preventing physical-LAN spoofed source-IP injection.
                            let from_virtual_subnet = src_v4 != local_vip
                                && octets[0] == subnet_prefix.0
                                && octets[1] == subnet_prefix.1
                                && octets[2] == subnet_prefix.2
                                && peers_ref.read().await.contains(&src_v4);

                            let key = short_payload_hash(port, payload);

                            if from_virtual_subnet {
                                // Include peer source IP in virtual-subnet dedupe so two distinct teammates
                                // broadcasting identical payloads never shadow each other.
                                let peer_dedupe_key = short_peer_payload_hash(src_v4, port, payload);
                                if recent_hashes
                                    .get(&peer_dedupe_key)
                                    .is_some_and(|ts| now.duration_since(*ts) < DEDUPE_TTL)
                                {
                                    continue;
                                }
                                recent_hashes.insert(peer_dedupe_key, now);

                                // Protect the physical/local LAN from broadcast storms caused by
                                // a misbehaving remote peer flooding forwarded packets.
                                if !forward_rate_limiter.allow(src_v4, now) {
                                    continue;
                                }

                                if port == 4445 {
                                    // Smart MC Java announce rewrite: spin up a local TCP proxy -> peer_vip:remote_port
                                    // and rewrite `[AD]remote_port[/AD]` -> `[AD]local_proxy_port[/AD]` so the game
                                    // client's LanServerDetector connects cleanly without raw socket IP spoofing!
                                    if let Some((motd, remote_port)) = parse_mc_java_announce(payload) {
                                        let proxy_key = (src_v4, remote_port);
                                        let local_proxy_port = if let Some(entry) = mc_tcp_proxies.get_mut(&proxy_key) {
                                            entry.last_seen = now;
                                            Some(entry.local_port)
                                        } else if mc_tcp_proxies.len() < MAX_MC_TCP_PROXIES {
                                            match spawn_mc_local_tcp_proxy(
                                                src_v4,
                                                remote_port,
                                                local_vip,
                                                allowed_proxy_ips.clone(),
                                                rx.clone(),
                                            )
                                            .await
                                            {
                                                Ok(entry) => {
                                                    let lp = entry.local_port;
                                                    mc_tcp_proxies.insert(proxy_key, entry);
                                                    Some(lp)
                                                }
                                                Err(e) => {
                                                    tracing::warn!("MC local TCP proxy failed for {src_v4}:{remote_port}: {e}");
                                                    None
                                                }
                                            }
                                        } else {
                                            None
                                        };
                                        {
                                            let mut map = detected_ref.write().await;
                                            map.retain(|_, (_, ts)| now.duration_since(*ts) < MC_PROXY_IDLE_TIMEOUT);
                                            map.insert(
                                                proxy_key,
                                                (
                                                    DetectedLanGame {
                                                        game: "Minecraft Java".to_string(),
                                                        motd,
                                                        host_ip: src_v4.to_string(),
                                                        remote_port,
                                                        local_proxy_port,
                                                        is_local: false,
                                                    },
                                                    now,
                                                ),
                                            );
                                        }

                                        let Some(local_proxy_port) = local_proxy_port else {
                                            tracing::warn!(
                                                "MC local TCP proxy unavailable for {src_v4}:{remote_port} (table full or bind failed); skipping injection of unrewritten port"
                                            );
                                            continue;
                                        };

                                        let Some(inject_bytes) =
                                            rewrite_mc_java_announce_port(payload, local_proxy_port)
                                        else {
                                            tracing::warn!(
                                                "Failed to rewrite MC Java announce port for {src_v4}:{remote_port}; dropping announce"
                                            );
                                            continue;
                                        };
                                        let inject_key = short_payload_hash(port, &inject_bytes);
                                        injected_echoes.insert(key, now);
                                        injected_echoes.insert(inject_key, now);

                                        for mc_sock in &local_mc_inject_socks {
                                            let _ = mc_sock
                                                .send_to(
                                                    &inject_bytes,
                                                    SocketAddrV4::new(Ipv4Addr::new(224, 0, 2, 60), 4445),
                                                )
                                                .await;
                                        }
                                        counter.fetch_add(1, Ordering::Relaxed);
                                        continue;
                                    }
                                }

                                // Generic non-MC virtual peer packet -> deliver locally to self `local_vip`
                                // (NEVER re-broadcast to `10.x.y.255`, which would traverse TUN back to all
                                // peers with our own VIP as source and trigger O(N^2) broadcast amplification).
                                injected_echoes.insert(key, now);
                                let _ = send_sock
                                    .send_to(payload, SocketAddrV4::new(local_vip, port))
                                    .await;
                                counter.fetch_add(1, Ordering::Relaxed);
                            } else {
                                // Only relay packets genuinely originated from THIS host (loopback, virtual IP,
                                // or a local OS interface) so external physical-LAN or WAN hosts cannot reflect
                                // arbitrary UDP packets into the encrypted virtual LAN via our 0.0.0.0 bind.
                                let is_local_origin = if src_v4.is_loopback()
                                    || src_v4 == local_vip
                                    || local_origin_ips.contains(&src_v4)
                                {
                                    true
                                } else if src_v4.is_private()
                                    && now.duration_since(last_local_ip_refresh)
                                        >= Duration::from_secs(5)
                                {
                                    last_local_ip_refresh = now;
                                    let mut refreshed: Vec<Ipv4Addr> = enumerate_local_ipv4_addrs()
                                        .into_iter()
                                        .filter(|ip| !is_proxy_tun_ip(*ip))
                                        .collect();
                                    if !refreshed.contains(&local_vip) {
                                        refreshed.push(local_vip);
                                    }
                                    local_origin_ips = refreshed;
                                    local_origin_ips.contains(&src_v4)
                                } else {
                                    false
                                };
                                if !is_local_origin {
                                    continue;
                                }

                                // Drop echoes of packets we just re-injected locally
                                if injected_echoes
                                    .get(&key)
                                    .is_some_and(|ts| now.duration_since(*ts) < ECHO_SUPPRESS_TTL)
                                {
                                    continue;
                                }
                                if recent_hashes
                                    .get(&key)
                                    .is_some_and(|ts| now.duration_since(*ts) < DEDUPE_TTL)
                                {
                                    continue;
                                }
                                recent_hashes.insert(key, now);

                                // Record local MC Java "Open to LAN" world so UI displays its random port!
                                if port == 4445 {
                                    if let Some((motd, local_game_port)) = parse_mc_java_announce(payload) {
                                        let mut map = detected_ref.write().await;
                                        map.retain(|_, (_, ts)| now.duration_since(*ts) < MC_PROXY_IDLE_TIMEOUT);
                                        map.insert(
                                            (local_vip, local_game_port),
                                            (
                                                DetectedLanGame {
                                                    game: "Minecraft Java".to_string(),
                                                    motd,
                                                    host_ip: local_vip.to_string(),
                                                    remote_port: local_game_port,
                                                    local_proxy_port: None,
                                                    is_local: true,
                                                },
                                                now,
                                            ),
                                        );
                                    }
                                }

                                // Local game broadcast/query -> forward to all connected virtual LAN peers
                                let targets = peers_ref.read().await.clone();
                                for peer_ip in targets {
                                    let po = peer_ip.octets();
                                    if peer_ip == local_vip
                                        || po[0] != subnet_prefix.0
                                        || po[1] != subnet_prefix.1
                                        || po[2] != subnet_prefix.2
                                        || po[3] == 0
                                        || po[3] == 255
                                    {
                                        continue;
                                    }
                                    let dst = SocketAddrV4::new(peer_ip, port);
                                    if use_stateful_query_proxy && src_v4_addr.port() != port {
                                        let sess_key = (src_v4_addr, peer_ip);
                                        let reuse_alive = query_sessions
                                            .get(&sess_key)
                                            .is_some_and(|s| !s.pump_task.is_finished());
                                        if reuse_alive {
                                            if let Some(sess) = query_sessions.get_mut(&sess_key) {
                                                sess.last_used = now;
                                                if sess.proxy_sock.send_to(payload, dst).await.is_ok() {
                                                    counter.fetch_add(1, Ordering::Relaxed);
                                                }
                                            }
                                        } else {
                                            query_sessions.remove(&sess_key);
                                            // Limit sessions per peer to 4 so a single peer cannot exhaust
                                            // global query session slots; evict oldest session for this peer.
                                            const MAX_SESSIONS_PER_PEER: usize = 4;
                                            let peer_sessions: Vec<((SocketAddrV4, Ipv4Addr), Instant)> =
                                                query_sessions
                                                    .iter()
                                                    .filter(|((_, pip), _)| *pip == peer_ip)
                                                    .map(|(k, v)| (*k, v.last_used))
                                                    .collect();
                                            if peer_sessions.len() >= MAX_SESSIONS_PER_PEER {
                                                if let Some((oldest_key, _)) = peer_sessions
                                                    .into_iter()
                                                    .min_by_key(|(_, ts)| *ts)
                                                {
                                                    query_sessions.remove(&oldest_key);
                                                }
                                            }
                                            if query_sessions.len() < MAX_QUERY_SESSIONS {
                                                if let Ok(psock) = bind_sender_udp(None, false) {
                                                    let psock = Arc::new(psock);
                                                    let reply_sock = psock.clone();
                                                    let main_sock = sock.clone();
                                                    let reply_counter = counter.clone();
                                                    let mut pump_rx = rx.clone();
                                                    let client_target = SocketAddr::V4(src_v4_addr);
                                                    let expected_peer = SocketAddr::V4(dst);
                                                    let pump_task = tokio::spawn(async move {
                                                        let mut rbuf = [0u8; 8192];
                                                        loop {
                                                            tokio::select! {
                                                                res = pump_rx.changed() => {
                                                                    if res.is_err() || *pump_rx.borrow() { break; }
                                                                }
                                                                r = tokio::time::timeout(
                                                                    QUERY_SESSION_IDLE_TIMEOUT,
                                                                    reply_sock.recv_from(&mut rbuf),
                                                                ) => {
                                                                    match r {
                                                                        Ok(Ok((rn, from))) if rn > 0 => {
                                                                            if from != expected_peer {
                                                                                continue;
                                                                            }
                                                                            if main_sock.send_to(&rbuf[..rn], client_target).await.is_ok() {
                                                                                reply_counter.fetch_add(1, Ordering::Relaxed);
                                                                            }
                                                                        }
                                                                        _ => break,
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    });
                                                    if psock.send_to(payload, dst).await.is_ok() {
                                                        counter.fetch_add(1, Ordering::Relaxed);
                                                        query_sessions.insert(
                                                            sess_key,
                                                            QueryProxySession {
                                                                proxy_sock: psock,
                                                                last_used: now,
                                                                pump_task,
                                                            },
                                                        );
                                                    } else {
                                                        pump_task.abort();
                                                    }
                                                }
                                            } else if send_sock.send_to(payload, dst).await.is_ok() {
                                                counter.fetch_add(1, Ordering::Relaxed);
                                            }
                                        }
                                    } else if send_sock.send_to(payload, dst).await.is_ok() {
                                        counter.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                            }
                        }
                    }
                }
            });
            tasks.push(handle);
        }

        if bound_ports.is_empty() {
            return Err(format!(
                "广播转发端口均被占用或无权限绑定（失败端口: {:?}）",
                failed_ports
            ));
        }

        Ok(Self {
            shutdown_tx,
            tasks,
            forwarded_packets,
            ports: clean_ports,
            bound_ports,
            failed_ports,
            detected_games,
        })
    }

    pub async fn snapshot_detected_games(&self) -> Vec<DetectedLanGame> {
        let now = Instant::now();
        let guard = self.detected_games.read().await;
        let mut list: Vec<DetectedLanGame> = guard
            .values()
            .filter(|(_, ts)| now.duration_since(*ts) < MC_PROXY_IDLE_TIMEOUT)
            .map(|(g, _)| g.clone())
            .collect();
        list.sort_by(|a, b| a.remote_port.cmp(&b.remote_port).then(a.host_ip.cmp(&b.host_ip)));
        list
    }

    pub fn stop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }
}

impl Drop for LanBroadcastRelay {
    fn drop(&mut self) {
        self.stop();
    }
}

fn short_payload_hash(port: u16, data: &[u8]) -> [u8; 8] {
    let mut h = Sha256::new();
    h.update(port.to_be_bytes());
    h.update(data);
    let digest = h.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

fn short_peer_payload_hash(src_ip: Ipv4Addr, port: u16, data: &[u8]) -> [u8; 8] {
    let mut h = Sha256::new();
    h.update(src_ip.octets());
    h.update(port.to_be_bytes());
    h.update(data);
    let digest = h.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

fn bind_reusable_udp(port: u16) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    #[cfg(unix)]
    {
        let _ = sock.set_reuse_port(true);
    }
    crate::adapters::civ6::bridge::disable_udp_connreset(&sock);
    let _ = sock.set_recv_buffer_size(512 * 1024);
    let _ = sock.set_send_buffer_size(512 * 1024);
    sock.set_broadcast(true)?;
    sock.set_nonblocking(true)?;
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}

fn bind_sender_udp(
    multicast_iface: Option<Ipv4Addr>,
    multicast_loop: bool,
) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    crate::adapters::civ6::bridge::disable_udp_connreset(&sock);
    let _ = sock.set_recv_buffer_size(512 * 1024);
    let _ = sock.set_send_buffer_size(512 * 1024);
    sock.set_broadcast(true)?;
    let _ = sock.set_multicast_loop_v4(multicast_loop);
    let _ = sock.set_multicast_ttl_v4(1);
    if let Some(iface) = multicast_iface {
        let _ = sock.set_multicast_if_v4(&iface);
    }
    sock.set_nonblocking(true)?;
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mc_java_announce_parse_and_rewrite() {
        let sample = b"[MOTD]Alex - Survival World[/MOTD][AD]54321[/AD]";
        let (motd, port) = parse_mc_java_announce(sample).unwrap();
        assert_eq!(motd, "Alex - Survival World");
        assert_eq!(port, 54321);

        let rewritten = rewrite_mc_java_announce_port(sample, 49812).unwrap();
        assert_eq!(
            String::from_utf8(rewritten).unwrap(),
            "[MOTD]Alex - Survival World[/MOTD][AD]49812[/AD]"
        );

        assert!(parse_mc_java_announce(b"[MOTD]Bad[/MOTD][AD]0[/AD]").is_none());
        assert!(parse_mc_java_announce(b"random udp noise").is_none());
    }

    #[test]
    fn test_broadcast_rate_limiter_per_peer_and_global() {
        let base = Instant::now();
        let peer_a = Ipv4Addr::new(10, 144, 144, 2);
        let peer_b = Ipv4Addr::new(10, 144, 144, 3);
        let mut limiter = BroadcastRateLimiter::default();

        for i in 0..MAX_FORWARD_PACKETS_PER_PEER_PER_SEC {
            assert!(limiter.allow(peer_a, base + Duration::from_millis(i as u64)));
        }
        let after_peer_burst = base + Duration::from_millis(MAX_FORWARD_PACKETS_PER_PEER_PER_SEC as u64);
        assert!(!limiter.allow(peer_a, after_peer_burst));
        assert!(limiter.allow(peer_b, after_peer_burst));

        let mut global_limiter = BroadcastRateLimiter::default();
        for i in 0..MAX_FORWARD_PACKETS_GLOBAL_PER_SEC {
            let peer = Ipv4Addr::new(10, 0, 0, (i + 1) as u8);
            assert!(global_limiter.allow(peer, base + Duration::from_millis(10)));
        }
        let extra_peer = Ipv4Addr::new(10, 0, 1, 1);
        assert!(!global_limiter.allow(extra_peer, base + Duration::from_millis(10)));
        assert!(global_limiter.allow(extra_peer, base + Duration::from_secs(2)));
    }
}
