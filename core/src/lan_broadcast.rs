use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;

use crate::network::enumerate_local_ipv4_addrs;

/// Default generic LAN discovery port:
/// - 4445: Minecraft Java LAN multicast announce (`224.0.2.60:4445`)
///
/// Bedrock (19132) / Source (27015) are bound on demand only when their game preset is toggled
/// so we never contend with local game server ports via Windows `SO_REUSEADDR` unless requested.
pub const DEFAULT_BROADCAST_PORTS: &[u16] = &[4445];

const ECHO_SUPPRESS_TTL: Duration = Duration::from_millis(500);
const DEDUPE_TTL: Duration = Duration::from_millis(500);
const MAX_DEDUPE_ENTRIES: usize = 256;
const QUERY_SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_QUERY_SESSIONS: usize = 64;

/// Dual-mode universal LAN discovery relay (TUN mode only):
/// 1. **Announce mode** (e.g. Minecraft Java UDP 4445): joins `224.0.2.60` across all local IPv4
///    interfaces, forwards local announcements to virtual peers, and re-injects incoming peer
///    announcements with `IP_MULTICAST_LOOP=0`, echo suppression, and virtual-subnet directed
///    broadcast (never spraying `255.255.255.255` onto physical Wi-Fi).
/// 2. **Stateful Query-Response NAT proxy** (e.g. Bedrock 19132, Source 27015): when a local game
///    client broadcasts a discovery query from an ephemeral source port, fans out the query to all
///    virtual LAN peers via per-`(client_addr, peer_vip)` proxy sockets and routes every peer's
///    unicast response straight back to the querying client's exact ephemeral socket!
pub struct LanBroadcastRelay {
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    pub forwarded_packets: Arc<AtomicU64>,
    pub ports: Vec<u16>,
    pub bound_ports: Vec<u16>,
    pub failed_ports: Vec<u16>,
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

impl LanBroadcastRelay {
    pub fn start(
        ports: Vec<u16>,
        peer_ips_rx: Arc<RwLock<Vec<Ipv4Addr>>>,
        local_vip: Ipv4Addr,
        subnet_prefix: (u8, u8, u8),
    ) -> Result<Self, String> {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let forwarded_packets = Arc::new(AtomicU64::new(0));
        let mut tasks = Vec::new();
        let mut bound_ports = Vec::new();
        let mut failed_ports = Vec::new();

        let mut clean_ports = Vec::new();
        for p in ports {
            if p != 0 && !clean_ports.contains(&p) {
                clean_ports.push(p);
            }
        }
        if clean_ports.is_empty() {
            return Err("广播转发端口列表不能为空或包含 0".to_string());
        }

        let local_ifaces = enumerate_local_ipv4_addrs();
        let directed_virtual_broadcast =
            Ipv4Addr::new(subnet_prefix.0, subnet_prefix.1, subnet_prefix.2, 255);

        for &port in &clean_ports {
            let sock = match bind_reusable_udp(port) {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    tracing::warn!("LAN broadcast relay failed to bind UDP :{port}: {e}");
                    failed_ports.push(port);
                    continue;
                }
            };

            let send_sock = match bind_sender_udp(Some(local_vip)) {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    tracing::warn!(
                        "LAN broadcast relay failed to bind sender UDP for :{port}: {e}"
                    );
                    failed_ports.push(port);
                    continue;
                }
            };

            if port == 4445 {
                let mc_group = Ipv4Addr::new(224, 0, 2, 60);
                let mut joined_any = false;
                for iface in &local_ifaces {
                    if sock.join_multicast_v4(mc_group, *iface).is_ok() {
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
            let mut rx = shutdown_rx.clone();
            let use_stateful_query_proxy = port != 4445;

            let handle = tokio::spawn(async move {
                let mut recent_hashes: HashMap<[u8; 8], Instant> = HashMap::new();
                let mut injected_echoes: HashMap<[u8; 8], Instant> = HashMap::new();
                let mut query_sessions: HashMap<(SocketAddrV4, Ipv4Addr), QueryProxySession> =
                    HashMap::new();
                let mut buf = [0u8; 4096];

                loop {
                    tokio::select! {
                        _ = rx.changed() => {
                            if *rx.borrow() {
                                break;
                            }
                        }
                        res = sock.recv_from(&mut buf) => {
                            let (n, src) = match res {
                                Ok(v) => v,
                                Err(_) => {
                                    // Brief backoff prevents busy-spinning on transient Windows WSAECONNRESET errors
                                    tokio::time::sleep(Duration::from_millis(50)).await;
                                    continue;
                                }
                            };
                            if n == 0 { continue; }
                            if n >= buf.len() {
                                tracing::warn!("LAN broadcast packet on UDP :{port} hit {}B buffer cap and may be truncated", buf.len());
                            }
                            let payload = &buf[..n];

                            let now = Instant::now();
                            if recent_hashes.len() > MAX_DEDUPE_ENTRIES {
                                recent_hashes.retain(|_, ts| now.duration_since(*ts) < DEDUPE_TTL);
                            }
                            if injected_echoes.len() > MAX_DEDUPE_ENTRIES {
                                injected_echoes.retain(|_, ts| now.duration_since(*ts) < ECHO_SUPPRESS_TTL);
                            }
                            if query_sessions.len() >= MAX_QUERY_SESSIONS {
                                query_sessions.retain(|_, s| {
                                    !s.pump_task.is_finished()
                                        && now.duration_since(s.last_used)
                                            < QUERY_SESSION_IDLE_TIMEOUT
                                });
                            }

                            let src_v4_addr = match src {
                                SocketAddr::V4(v4) => v4,
                                _ => continue,
                            };
                            let src_v4 = *src_v4_addr.ip();

                            if src_v4 == local_vip {
                                continue;
                            }

                            let octets = src_v4.octets();
                            let from_virtual_subnet =
                                octets[0] == subnet_prefix.0
                                    && octets[1] == subnet_prefix.1
                                    && octets[2] == subnet_prefix.2;

                            let key = short_payload_hash(port, payload);

                            if from_virtual_subnet {
                                // Incoming packet from a virtual LAN teammate -> dedupe & re-inject locally
                                if recent_hashes
                                    .get(&key)
                                    .is_some_and(|ts| now.duration_since(*ts) < DEDUPE_TTL)
                                {
                                    continue;
                                }
                                recent_hashes.insert(key, now);
                                // Mark payload as locally injected so any OS loopback echo is dropped immediately
                                injected_echoes.insert(key, now);

                                if port == 4445 {
                                    let _ = send_sock
                                        .send_to(
                                            payload,
                                            SocketAddrV4::new(Ipv4Addr::new(224, 0, 2, 60), 4445),
                                        )
                                        .await;
                                }
                                // Send to virtual-subnet directed broadcast instead of global 255.255.255.255
                                // to avoid leaking game discovery packets onto physical Wi-Fi / LANs.
                                let _ = send_sock
                                    .send_to(
                                        payload,
                                        SocketAddrV4::new(directed_virtual_broadcast, port),
                                    )
                                    .await;
                                counter.fetch_add(1, Ordering::Relaxed);
                            } else {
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

                                // Local game broadcast/query -> forward to all connected virtual LAN peers
                                let targets = peers_ref.read().await.clone();
                                for peer_ip in targets {
                                    let dst = SocketAddrV4::new(peer_ip, port);
                                    if use_stateful_query_proxy && src_v4_addr.port() != port {
                                        // Stateful query-response NAT proxy: preserves the local client's
                                        // ephemeral port so Bedrock (19132) / Source (27015) unicast replies
                                        // route straight back to the querying game client!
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
                                            if query_sessions.len() < MAX_QUERY_SESSIONS {
                                                if let Ok(psock) = bind_sender_udp(None) {
                                                    let psock = Arc::new(psock);
                                                    let reply_sock = psock.clone();
                                                    let main_sock = sock.clone();
                                                    let reply_counter = counter.clone();
                                                    let mut pump_rx = rx.clone();
                                                    let client_target = SocketAddr::V4(src_v4_addr);
                                                    let expected_peer = SocketAddr::V4(dst);
                                                    let pump_task = tokio::spawn(async move {
                                                        let mut rbuf = [0u8; 4096];
                                                        loop {
                                                            tokio::select! {
                                                                _ = pump_rx.changed() => {
                                                                    if *pump_rx.borrow() { break; }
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
                                                    }
                                                    query_sessions.insert(
                                                        sess_key,
                                                        QueryProxySession {
                                                            proxy_sock: psock,
                                                            last_used: now,
                                                            pump_task,
                                                        },
                                                    );
                                                }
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
        })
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

fn bind_reusable_udp(port: u16) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    #[cfg(unix)]
    {
        let _ = sock.set_reuse_port(true);
    }
    sock.set_broadcast(true)?;
    sock.set_nonblocking(true)?;
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}

fn bind_sender_udp(multicast_iface: Option<Ipv4Addr>) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_broadcast(true)?;
    let _ = sock.set_multicast_loop_v4(false);
    if let Some(iface) = multicast_iface {
        let _ = sock.set_multicast_if_v4(&iface);
    }
    sock.set_nonblocking(true)?;
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}
