use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;

/// Default generic LAN discovery ports:
/// - 4445: Minecraft Java LAN multicast (`224.0.2.60:4445`)
/// - 19132: Minecraft Bedrock LAN broadcast
/// - 27015: Source engine / Valve LAN broadcast
pub const DEFAULT_BROADCAST_PORTS: &[u16] = &[4445, 19132, 27015];

/// Closed-loop bidirectional LAN broadcast / multicast relay:
/// 1. Local game broadcast/multicast -> unicast UDP to all virtual LAN peers.
/// 2. Incoming peer relay packet (from active virtual subnet) -> re-injected locally to
///    multicast (`224.0.2.60:4445` for Minecraft Java) and local broadcast so receiving games
///    actually list the room in their LAN browser, with 300ms payload-hash deduplication to prevent loops.
pub struct LanBroadcastRelay {
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    pub forwarded_packets: Arc<AtomicU64>,
    pub ports: Vec<u16>,
}

impl LanBroadcastRelay {
    pub fn start(
        ports: Vec<u16>,
        peer_ips_rx: Arc<RwLock<Vec<Ipv4Addr>>>,
        local_vip: Ipv4Addr,
        subnet_prefix: (u8, u8, u8),
    ) -> Self {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let forwarded_packets = Arc::new(AtomicU64::new(0));
        let mut tasks = Vec::new();

        for &port in &ports {
            let peers_ref = peer_ips_rx.clone();
            let counter = forwarded_packets.clone();
            let mut rx = shutdown_rx.clone();

            let handle = tokio::spawn(async move {
                let Ok(sock) = bind_reusable_udp(port) else {
                    tracing::warn!("LAN broadcast relay failed to bind UDP :{port}");
                    return;
                };
                if port == 4445 {
                    let _ =
                        sock.join_multicast_v4(Ipv4Addr::new(224, 0, 2, 60), Ipv4Addr::UNSPECIFIED);
                }
                let Ok(send_sock) = bind_sender_udp() else {
                    return;
                };

                let mut recent_hashes: HashMap<[u8; 8], Instant> = HashMap::new();
                let mut buf = [0u8; 4096];

                loop {
                    tokio::select! {
                        _ = rx.changed() => {
                            if *rx.borrow() {
                                break;
                            }
                        }
                        res = sock.recv_from(&mut buf) => {
                            let Ok((n, src)) = res else { continue };
                            if n == 0 { continue; }
                            let payload = &buf[..n];

                            let now = Instant::now();
                            // Periodically prune dedupe map
                            if recent_hashes.len() > 64 {
                                recent_hashes.retain(|_, ts| now.duration_since(*ts) < Duration::from_millis(600));
                            }

                            let key = short_payload_hash(port, payload);
                            if recent_hashes.get(&key).is_some_and(|ts| now.duration_since(*ts) < Duration::from_millis(300)) {
                                continue;
                            }

                            let src_v4 = match src {
                                std::net::SocketAddr::V4(v4) => *v4.ip(),
                                _ => continue,
                            };

                            let octets = src_v4.octets();
                            let from_virtual_subnet =
                                octets[0] == subnet_prefix.0
                                    && octets[1] == subnet_prefix.1
                                    && octets[2] == subnet_prefix.2;

                            if src_v4 == local_vip {
                                continue;
                            }

                            recent_hashes.insert(key, now);

                            if from_virtual_subnet {
                                // Incoming packet from a virtual LAN teammate -> re-inject into local game discovery!
                                if port == 4445 {
                                    let _ = send_sock
                                        .send_to(payload, SocketAddrV4::new(Ipv4Addr::new(224, 0, 2, 60), 4445))
                                        .await;
                                }
                                let _ = send_sock
                                    .send_to(payload, SocketAddrV4::new(Ipv4Addr::BROADCAST, port))
                                    .await;
                                counter.fetch_add(1, Ordering::Relaxed);
                            } else {
                                // Local game broadcast/multicast -> unicast to all connected virtual LAN peers
                                let targets = peers_ref.read().await.clone();
                                for ip in targets {
                                    let dst = SocketAddrV4::new(ip, port);
                                    if send_sock.send_to(payload, dst).await.is_ok() {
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

        Self {
            shutdown_tx,
            tasks,
            forwarded_packets,
            ports,
        }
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
    sock.set_broadcast(true)?;
    sock.set_nonblocking(true)?;
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}

fn bind_sender_udp() -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_broadcast(true)?;
    sock.set_nonblocking(true)?;
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}
