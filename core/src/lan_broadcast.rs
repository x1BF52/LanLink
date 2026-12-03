use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;

/// Default generic LAN discovery ports:
/// - 4445: Minecraft Java LAN multicast (`224.0.2.60:4445`)
/// - 19132: Minecraft Bedrock LAN broadcast
/// - 27015: Source engine / Valve LAN broadcast
pub const DEFAULT_BROADCAST_PORTS: &[u16] = &[4445, 19132];

/// Relays local LAN broadcast/multicast announcements as unicast UDP to all virtual LAN peers.
pub struct LanBroadcastRelay {
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    pub forwarded_packets: Arc<AtomicU64>,
    pub ports: Vec<u16>,
}

impl LanBroadcastRelay {
    pub fn start(ports: Vec<u16>, peer_ips_rx: Arc<RwLock<Vec<Ipv4Addr>>>) -> Self {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let forwarded_packets = Arc::new(AtomicU64::new(0));
        let mut tasks = Vec::new();

        for &port in &ports {
            let peers_ref = peer_ips_rx.clone();
            let counter = forwarded_packets.clone();
            let mut rx = shutdown_rx.clone();

            let handle = tokio::spawn(async move {
                let Ok(sock) = bind_reusable_udp(port) else {
                    return;
                };
                if port == 4445 {
                    let _ =
                        sock.join_multicast_v4(Ipv4Addr::new(224, 0, 2, 60), Ipv4Addr::UNSPECIFIED);
                }
                let Ok(send_sock) = UdpSocket::bind("0.0.0.0:0").await else {
                    return;
                };

                let mut buf = [0u8; 2048];
                loop {
                    tokio::select! {
                        _ = rx.changed() => {
                            if *rx.borrow() {
                                break;
                            }
                        }
                        res = sock.recv_from(&mut buf) => {
                            let Ok((n, src)) = res else { continue };
                            // Avoid rebroadcasting packets arriving from virtual LAN 10.144.144.x
                            if let std::net::SocketAddr::V4(v4) = src {
                                let octets = v4.ip().octets();
                                if octets[0] == 10 && octets[1] == 144 {
                                    continue;
                                }
                            }
                            let targets = peers_ref.read().await.clone();
                            for ip in targets {
                                let dst = SocketAddrV4::new(ip, port);
                                if send_sock.send_to(&buf[..n], dst).await.is_ok() {
                                    counter.fetch_add(1, Ordering::Relaxed);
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
