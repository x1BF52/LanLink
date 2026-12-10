use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;

use crate::models::{has_forbidden_control_or_format_chars, PokeEvent, WsEvent};

/// Dedicated virtual-LAN UDP port for lightweight authenticated "Poke / Nudge" alerts.
/// Strictly bound to the session's virtual IP (never 0.0.0.0) so it is only reachable
/// inside the end-to-end encrypted EasyTier virtual network.
pub const POKE_UDP_PORT: u16 = 17892;

const POKE_DOMAIN: &str = "LanLink-Poke-v1";
const MAX_POKE_PACKET_BYTES: usize = 512;
const MAX_CLOCK_SKEW_SECS: i64 = 45;
const MAX_FUTURE_SKEW_SECS: i64 = 10;
const REPLAY_CACHE_TTL: Duration = Duration::from_secs(120);
const INCOMING_PER_SENDER_COOLDOWN: Duration = Duration::from_secs(6);
const INCOMING_GLOBAL_COOLDOWN: Duration = Duration::from_secs(2);
pub const OUTGOING_PER_TARGET_COOLDOWN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PokePacket {
    v: u8,
    room: String,
    from: String,
    target: String,
    nonce: String,
    ts: i64,
    mac: String,
}

/// Standard RFC 2104 HMAC-SHA256 (zero external crate dependencies beyond `sha2`).
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut res = [0u8; 32];
    res.copy_from_slice(&out);
    res
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn poke_sign_input(
    room_name: &str,
    from_nickname: &str,
    target_ip: &str,
    nonce: &str,
    ts: i64,
) -> String {
    // Length-prefixed canonical encoding eliminates delimiter ambiguity.
    format!(
        "{POKE_DOMAIN}|{}|{}|{}|{}|{}|{}|{}|{}|{ts}",
        room_name.len(),
        room_name,
        from_nickname.len(),
        from_nickname,
        target_ip.len(),
        target_ip,
        nonce.len(),
        nonce,
    )
}

fn generate_poke_nonce() -> String {
    let mut raw = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut raw);
    hex::encode(raw)
}

/// Encode & authenticate an outgoing poke packet using the room's shared secret.
pub fn encode_poke_packet(
    room_name: &str,
    room_secret: &str,
    from_nickname: &str,
    target_ip: &str,
    now_ts: i64,
) -> Result<Vec<u8>, String> {
    let clean_from = sanitize_nick(from_nickname);
    let clean_room = room_name.trim();
    let clean_target = target_ip.trim();
    if clean_room.is_empty() || room_secret.is_empty() || clean_target.is_empty() {
        return Err("房间凭证无效，无法发送戳一戳".into());
    }
    let nonce = generate_poke_nonce();
    let mac = hmac_sha256(
        room_secret.as_bytes(),
        poke_sign_input(clean_room, &clean_from, clean_target, &nonce, now_ts).as_bytes(),
    );
    let pkt = PokePacket {
        v: 1,
        room: clean_room.to_string(),
        from: clean_from,
        target: clean_target.to_string(),
        nonce,
        ts: now_ts,
        mac: hex::encode(mac),
    };
    serde_json::to_vec(&pkt).map_err(|e| format!("序列化戳一戳消息失败: {e}"))
}

/// Verify & decode an incoming poke packet against the active session's room name, secret, and target IP.
pub fn decode_and_verify_poke(
    raw: &[u8],
    expected_room: &str,
    room_secret: &str,
    expected_target_ip: &str,
    now_ts: i64,
) -> Option<(String, String)> {
    if raw.is_empty() || raw.len() > MAX_POKE_PACKET_BYTES || room_secret.is_empty() {
        return None;
    }
    let pkt: PokePacket = serde_json::from_slice(raw).ok()?;
    if pkt.v != 1
        || pkt.room.trim() != expected_room.trim()
        || pkt.target != expected_target_ip
    {
        return None;
    }
    if pkt.nonce.len() < 8 || pkt.nonce.len() > 32 || !pkt.nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if pkt.ts > now_ts.saturating_add(MAX_FUTURE_SKEW_SECS) {
        return None;
    }
    if now_ts.saturating_sub(pkt.ts).saturating_abs() > MAX_CLOCK_SKEW_SECS {
        return None;
    }
    let provided_mac = hex::decode(&pkt.mac).ok()?;
    if provided_mac.len() != 32 {
        return None;
    }
    let expected_mac = hmac_sha256(
        room_secret.as_bytes(),
        poke_sign_input(&pkt.room, &pkt.from, &pkt.target, &pkt.nonce, pkt.ts).as_bytes(),
    );
    if !constant_time_eq(&provided_mac, &expected_mac) {
        return None;
    }
    let clean_from = sanitize_nick(&pkt.from);
    if clean_from.is_empty() {
        return None;
    }
    Some((clean_from, pkt.nonce))
}

fn sanitize_nick(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || has_forbidden_control_or_format_chars(trimmed) {
        trimmed
            .chars()
            .filter(|c| !c.is_control() && !has_forbidden_control_or_format_chars(&c.to_string()))
            .take(32)
            .collect::<String>()
            .trim()
            .to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

/// Send an authenticated UDP poke packet from `local_vip` to `target_ip:POKE_UDP_PORT`.
pub async fn send_poke_udp(
    local_vip: Ipv4Addr,
    target_ip: Ipv4Addr,
    room_name: &str,
    room_secret: &str,
    from_nickname: &str,
) -> Result<(), String> {
    let target_str = target_ip.to_string();
    let payload = encode_poke_packet(
        room_name,
        room_secret,
        from_nickname,
        &target_str,
        Utc::now().timestamp(),
    )?;
    // Bind source socket to the session's virtual IP so traffic strictly routes over the TUN interface
    let bind_addr = SocketAddr::V4(SocketAddrV4::new(local_vip, 0));
    let sock = UdpSocket::bind(bind_addr)
        .await
        .map_err(|e| format!("无法绑定虚拟网卡发送戳一戳 ({local_vip}): {e}"))?;
    let dst = SocketAddr::V4(SocketAddrV4::new(target_ip, POKE_UDP_PORT));
    sock.send_to(&payload, dst)
        .await
        .map_err(|e| format!("发送戳一戳失败: {e}"))?;
    Ok(())
}

/// Handle to a per-session virtual-LAN UDP poke listener. Aborts cleanly on stop/drop.
pub struct PokeListener {
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl PokeListener {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        session_id: String,
        room_label: String,
        room_name: String,
        room_secret: String,
        local_vip: Ipv4Addr,
        peer_vips: Arc<RwLock<Vec<Ipv4Addr>>>,
        ws_tx: tokio::sync::broadcast::Sender<WsEvent>,
    ) -> Self {
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            // Wait until the Wintun/Linux/Android TUN virtual IPv4 becomes bindable (Android VpnService
            // creates tun0 asynchronously after session connects, so keep retrying until stop_rx fires).
            let bind_addr = SocketAddr::V4(SocketAddrV4::new(local_vip, POKE_UDP_PORT));
            let local_vip_str = local_vip.to_string();
            let mut attempt: u32 = 0;
            let sock = loop {
                if *stop_rx.borrow() {
                    return;
                }
                match UdpSocket::bind(bind_addr).await {
                    Ok(s) => break s,
                    Err(_) => {
                        attempt = attempt.saturating_add(1);
                        let wait = if attempt <= 12 {
                            Duration::from_millis(300)
                        } else {
                            Duration::from_secs(1)
                        };
                        tokio::select! {
                            _ = stop_rx.changed() => {
                                if *stop_rx.borrow() {
                                    return;
                                }
                            }
                            _ = tokio::time::sleep(wait) => {}
                        }
                    }
                }
            };

            let mut buf = [0u8; 1024];
            let mut last_by_sender: HashMap<Ipv4Addr, Instant> = HashMap::new();
            let mut seen_nonces: HashMap<(Ipv4Addr, String), Instant> = HashMap::new();
            let mut last_global: Option<Instant> = None;

            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                    res = sock.recv_from(&mut buf) => {
                        let Ok((len, src)) = res else {
                            continue;
                        };
                        let SocketAddr::V4(src_v4) = src else {
                            continue;
                        };
                        let sender_ip = *src_v4.ip();
                        if sender_ip == local_vip {
                            continue;
                        }
                        // Only accept pokes from peers currently present in this session
                        let known_peer = {
                            let peers = peer_vips.read().await;
                            peers.contains(&sender_ip)
                        };
                        if !known_peer {
                            continue;
                        }

                        let now_inst = Instant::now();
                        if let Some(prev) = last_global {
                            if now_inst.duration_since(prev) < INCOMING_GLOBAL_COOLDOWN {
                                continue;
                            }
                        }
                        if let Some(&prev) = last_by_sender.get(&sender_ip) {
                            if now_inst.duration_since(prev) < INCOMING_PER_SENDER_COOLDOWN {
                                continue;
                            }
                        }

                        let now_ts = Utc::now().timestamp();
                        let Some((from_nick, nonce)) = decode_and_verify_poke(
                            &buf[..len],
                            &room_name,
                            &room_secret,
                            &local_vip_str,
                            now_ts,
                        ) else {
                            continue;
                        };

                        // Reject replayed nonces within the replay window
                        seen_nonces.retain(|_, t| now_inst.duration_since(*t) < REPLAY_CACHE_TTL);
                        let nonce_key = (sender_ip, nonce);
                        if seen_nonces.contains_key(&nonce_key) {
                            continue;
                        }
                        if seen_nonces.len() >= 256 {
                            if let Some(oldest) = seen_nonces
                                .iter()
                                .min_by_key(|(_, t)| **t)
                                .map(|(k, _)| k.clone())
                            {
                                seen_nonces.remove(&oldest);
                            }
                        }
                        seen_nonces.insert(nonce_key, now_inst);

                        last_global = Some(now_inst);
                        if last_by_sender.len() >= 128 {
                            last_by_sender.retain(|_, t| now_inst.duration_since(*t) < Duration::from_secs(60));
                        }
                        last_by_sender.insert(sender_ip, now_inst);

                        let _ = ws_tx.send(WsEvent::Poke {
                            event: PokeEvent {
                                session_id: session_id.clone(),
                                room_label: room_label.clone(),
                                from_nickname: from_nick,
                                from_ip: sender_ip.to_string(),
                                timestamp: Utc::now(),
                            },
                        });
                    }
                }
            }
        });
        Self { stop_tx, task }
    }

    pub fn stop(self) {
        let _ = self.stop_tx.send(true);
        self.task.abort();
    }
}

impl Drop for PokeListener {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_poke_hmac_roundtrip_and_tamper_rejection() {
        let now = 1_700_000_000i64;
        let raw = encode_poke_packet("lan-abc123", "sec-xyz", "Alice", "10.144.144.2", now).unwrap();
        let (nick, nonce) =
            decode_and_verify_poke(&raw, "lan-abc123", "sec-xyz", "10.144.144.2", now + 5)
                .unwrap();
        assert_eq!(nick, "Alice");
        assert!(!nonce.is_empty());

        // Wrong secret must be rejected
        assert!(decode_and_verify_poke(&raw, "lan-abc123", "wrong-sec", "10.144.144.2", now + 5).is_none());
        // Wrong room must be rejected
        assert!(decode_and_verify_poke(&raw, "lan-other", "sec-xyz", "10.144.144.2", now + 5).is_none());
        // Wrong target IP (cross-member replay) must be rejected
        assert!(decode_and_verify_poke(&raw, "lan-abc123", "sec-xyz", "10.144.144.3", now + 5).is_none());
        // Expired / future-dated timestamps must be rejected without overflow
        assert!(decode_and_verify_poke(&raw, "lan-abc123", "sec-xyz", "10.144.144.2", now + 180).is_none());
        assert!(decode_and_verify_poke(&raw, "lan-abc123", "sec-xyz", "10.144.144.2", now - 25).is_none());
        assert!(decode_and_verify_poke(&raw, "lan-abc123", "sec-xyz", "10.144.144.2", i64::MAX).is_none());
        // Tampered nickname must fail MAC check
        let tampered = String::from_utf8(raw).unwrap().replace("Alice", "Mallory");
        assert!(decode_and_verify_poke(
            tampered.as_bytes(),
            "lan-abc123",
            "sec-xyz",
            "10.144.144.2",
            now
        )
        .is_none());
    }
}
