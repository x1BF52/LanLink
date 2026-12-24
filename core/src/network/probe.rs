use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

use crate::models::{PortProtocol, PortTestResponse};

/// Run a bounded continuous latency/jitter/loss probe against a private LAN or loopback IPv4.
/// - When `port` is `Some(p)` (`1..=65535`), runs `count` TCP connect probes against `target_ip:p`.
/// - When `port` is `None`, runs `count` OS ICMP pings (single-packet per probe, hidden window on Windows).
pub async fn run_continuous_ping(
    target_ip: &str,
    port: Option<u16>,
    count: u8,
    route_type: Option<String>,
    tunnel_proto: Option<String>,
) -> crate::models::ContinuousPingReport {
    let trimmed = target_ip.trim();
    let count = count.clamp(3, 10);
    let parsed_ip: Option<Ipv4Addr> = trimmed.parse().ok();
    let allowed = parsed_ip.is_some_and(|ip| is_allowed_probe_target(IpAddr::V4(ip)));
    if !allowed {
        return crate::models::ContinuousPingReport {
            target_ip: trimmed.to_string(),
            method: "rejected".to_string(),
            samples_ms: Vec::new(),
            sent: 0,
            received: 0,
            loss_pct: 100.0,
            min_ms: None,
            avg_ms: None,
            max_ms: None,
            jitter_ms: None,
            route_type,
            tunnel_proto,
            detail: "出于安全考虑，连续诊断仅允许探测内网私网地址或 127.0.0.1（已拒绝公网地址）"
                .to_string(),
        };
    }
    let ip = parsed_ip.unwrap();
    let mut samples: Vec<Option<f64>> = Vec::with_capacity(count as usize);
    let method = if let Some(p) = port.filter(|&p| p > 0) {
        for i in 0..count {
            let start = std::time::Instant::now();
            let addr = std::net::SocketAddr::V4(std::net::SocketAddrV4::new(ip, p));
            let res = tokio::time::timeout(
                Duration::from_millis(1200),
                tokio::net::TcpStream::connect(addr),
            )
            .await;
            match res {
                Ok(Ok(stream)) => {
                    drop(stream);
                    let ms = (start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
                    samples.push(Some(ms));
                }
                _ => samples.push(None),
            }
            if i + 1 < count {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
        }
        format!("TCP :{p}")
    } else {
        for i in 0..count {
            let ip_s = ip.to_string();
            let sample = tokio::task::spawn_blocking(move || run_single_icmp_ping(&ip_s))
                .await
                .ok()
                .flatten();
            samples.push(sample);
            if i + 1 < count {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
        }
        "ICMP Ping".to_string()
    };

    let received_vals: Vec<f64> = samples.iter().filter_map(|x| *x).collect();
    let received = received_vals.len() as u8;
    let loss_pct = (((count - received) as f64 / count as f64) * 100.0 * 10.0).round() / 10.0;
    let min_ms = received_vals.iter().copied().reduce(f64::min);
    let max_ms = received_vals.iter().copied().reduce(f64::max);
    let avg_ms = if received > 0 {
        Some((received_vals.iter().sum::<f64>() / received as f64 * 10.0).round() / 10.0)
    } else {
        None
    };
    // RFC 3550-style mean absolute consecutive difference as jitter
    let jitter_ms = if received_vals.len() >= 2 {
        let mut diffs = 0.0;
        for pair in received_vals.windows(2) {
            diffs += (pair[1] - pair[0]).abs();
        }
        Some((diffs / (received_vals.len() - 1) as f64 * 10.0).round() / 10.0)
    } else if received_vals.len() == 1 {
        Some(0.0)
    } else {
        None
    };

    let detail = if received == 0 {
        format!("连续 {count} 次 {method} 全部超时（目标可能关闭了 ICMP/端口或防火墙拦截）")
    } else if loss_pct > 0.0 {
        format!(
            "收到 {received}/{count}（丢包 {loss_pct:.0}%），平均 {:.1} ms，抖动 {:.1} ms",
            avg_ms.unwrap_or(0.0),
            jitter_ms.unwrap_or(0.0)
        )
    } else {
        format!(
            "连续 {count} 次全部连通，平均 {:.1} ms（{:.1}~{:.1} ms），抖动 {:.1} ms",
            avg_ms.unwrap_or(0.0),
            min_ms.unwrap_or(0.0),
            max_ms.unwrap_or(0.0),
            jitter_ms.unwrap_or(0.0)
        )
    };

    crate::models::ContinuousPingReport {
        target_ip: ip.to_string(),
        method,
        samples_ms: samples,
        sent: count,
        received,
        loss_pct,
        min_ms,
        avg_ms,
        max_ms,
        jitter_ms,
        route_type,
        tunnel_proto,
        detail,
    }
}

fn run_single_icmp_ping(ip: &str) -> Option<f64> {
    let start = std::time::Instant::now();
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(crate::win_util::system32_tool("ping.exe"))
            .args(["-n", "1", "-w", "1200", ip])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?
    };
    #[cfg(not(windows))]
    let output = {
        use std::process::Stdio;
        let mut cmd = std::process::Command::new("ping");
        cmd.args(["-c", "1"]);
        #[cfg(target_os = "macos")]
        cmd.args(["-W", "1000"]);
        #[cfg(not(target_os = "macos"))]
        cmd.args(["-W", "1"]);
        cmd.arg(ip)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().ok()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1800);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        child.wait_with_output().ok()?
    };
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    if let Some(ms) = parse_ping_time_ms(&text) {
        return Some((ms * 10.0).round() / 10.0);
    }
    Some((start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0)
}

pub(super) fn parse_ping_time_ms(text: &str) -> Option<f64> {
    // Handles `time=12.3 ms`, `time<1ms`, `时间=12ms`, `时间<1ms`
    for token in text.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let val_part = if let Some(rest) = lower.strip_prefix("time=") {
            Some(rest)
        } else if let Some(rest) = lower.strip_prefix("time<") {
            Some(rest)
        } else if let Some(rest) = token.strip_prefix("时间=") {
            Some(rest)
        } else {
            token.strip_prefix("时间<")
        };
        if let Some(raw) = val_part {
            let num = raw
                .trim_end_matches(|c: char| {
                    c.is_ascii_alphabetic()
                        || c.is_whitespace()
                        || c == ','
                        || c == ';'
                })
                .trim();
            if let Ok(v) = num.parse::<f64>() {
                return Some(v.max(0.1));
            }
        }
    }
    None
}

/// Unified target allowlist for both continuous ping and one-shot port diagnostics.
/// Permits only loopback, RFC1918 private, CGNAT/virtual (except Alibaba metadata 100.100.100.200),
/// and IPv6 ULA/loopback targets; rejects public, link-local, multicast, broadcast and unspecified IPs.
fn is_allowed_probe_target(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            // Explicitly reject Alibaba Cloud metadata endpoint (100.100.100.200)
            if v4 == Ipv4Addr::new(100, 100, 100, 200) {
                return false;
            }
            if v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
            {
                return false;
            }
            if v4.is_loopback() || v4.is_private() {
                return true;
            }
            // CGNAT 100.64.0.0/10 (Tailscale / carrier virtual nets)
            let o = v4.octets();
            o[0] == 100 && (64..=127).contains(&o[1])
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_allowed_probe_target(IpAddr::V4(v4));
            }
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
        }
    }
}

async fn probe_tcp_port(addr: SocketAddr) -> PortTestResponse {
    let start = Instant::now();
    match timeout(Duration::from_secs(3), TcpStream::connect(addr)).await {
        Ok(Ok(_)) => {
            let rtt = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
            PortTestResponse {
                reachable: true,
                status: "reachable".to_string(),
                latency_ms: Some(rtt),
                detail: format!("TCP {addr} 连接成功（{rtt:.1} ms），网络与目标端口畅通。"),
            }
        }
        Ok(Err(e)) => PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: format!(
                "TCP {addr} 被拒绝或不可达（{e}）：请确认目标服务已启动，或检查房主防火墙是否放行。"
            ),
        },
        Err(_) => PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: format!(
                "TCP {addr} 连接超时（3s）：请检查目标端口或房主防火墙是否放行虚拟网卡入站。"
            ),
        },
    }
}

async fn probe_udp_port(addr: SocketAddr) -> PortTestResponse {
    let bind_addr = if addr.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let Ok(sock) = UdpSocket::bind(bind_addr).await else {
        return PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: "无法绑定本机 UDP 测试端口".to_string(),
        };
    };
    if let Err(e) = sock.connect(addr).await {
        return PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: format!("UDP 路由不可达（{e}）：请确认双方已进入 TUN 虚拟局域网"),
        };
    }
    let start = Instant::now();
    if let Err(e) = sock.send(&[0u8; 4]).await {
        return PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: format!("UDP {addr} 探测包发送失败（{e}）：请确认虚拟网路由与目标地址可达。"),
        };
    }
    let mut buf = [0u8; 256];
    match timeout(Duration::from_millis(800), sock.recv(&mut buf)).await {
        Ok(Ok(_)) => {
            let rtt = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
            PortTestResponse {
                reachable: true,
                status: "reachable".to_string(),
                latency_ms: Some(rtt),
                detail: format!("UDP {addr} 收到响应（{rtt:.1} ms），通路畅通。"),
            }
        }
        Ok(Err(e)) => PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: format!(
                "UDP {addr} 端口不可达（{e}）：目标服务可能尚未在该端口监听。"
            ),
        },
        Err(_) => PortTestResponse {
            reachable: false,
            status: "unknown".to_string(),
            latency_ms: None,
            detail: format!(
                "UDP {addr} 已发出探测但无回包（结果不确定）：多数游戏服务端会静默忽略空 UDP 包，不一定代表不通。"
            ),
        },
    }
}

/// Test reachability to a specific game port on a virtual LAN / local peer (RFC1918/CGNAT/loopback only).
pub async fn test_remote_port(
    target_ip: &str,
    port: u16,
    protocol: PortProtocol,
) -> PortTestResponse {
    if port == 0 {
        return PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: "端口号必须在 1~65535 之间".to_string(),
        };
    }
    let Ok(ip) = target_ip.trim().parse::<IpAddr>() else {
        return PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: format!("无效目标 IP: {target_ip}"),
        };
    };
    if !is_allowed_probe_target(ip) {
        return PortTestResponse {
            reachable: false,
            status: "unreachable".to_string(),
            latency_ms: None,
            detail: format!("出于安全限制，端口测试仅允许探测本机或内网/虚拟局域网 IP（拒绝公网地址 {ip}）"),
        };
    }
    let addr = SocketAddr::new(ip, port);

    match protocol {
        PortProtocol::Tcp => probe_tcp_port(addr).await,
        PortProtocol::Udp => probe_udp_port(addr).await,
        PortProtocol::Both => {
            let (tcp_res, udp_res) = tokio::join!(probe_tcp_port(addr), probe_udp_port(addr));
            let reachable = tcp_res.reachable || udp_res.reachable;
            let status = if reachable {
                "reachable"
            } else if tcp_res.status == "unknown" || udp_res.status == "unknown" {
                "unknown"
            } else {
                "unreachable"
            };
            PortTestResponse {
                reachable,
                status: status.to_string(),
                latency_ms: tcp_res.latency_ms.or(udp_res.latency_ms),
                detail: format!("TCP: {} | UDP: {}", tcp_res.detail, udp_res.detail),
            }
        }
    }
}
