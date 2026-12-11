use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use chrono::Utc;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;
use std::sync::Arc;
use tokio::sync::{mpsc, watch, Semaphore};
use tokio::task::JoinHandle;

use crate::models::has_forbidden_control_or_format_chars;

/// Dedicated virtual-LAN UDP port for authenticated Wake-on-LAN (WoL) relay commands.
/// Strictly bound to the room's virtual IPv4 (never 0.0.0.0) and opt-in per room (`allow_wol_relay`).
pub const WOL_UDP_PORT: u16 = 17893;

const WOL_REQ_DOMAIN: &str = "LanLink-WoL-Req-v1";
const WOL_ACK_DOMAIN: &str = "LanLink-WoL-Ack-v1";
const MAX_WOL_PACKET_BYTES: usize = 512;
const MAX_CLOCK_SKEW_SECS: i64 = 45;
const MAX_FUTURE_SKEW_SECS: i64 = 10;
const REPLAY_CACHE_TTL: Duration = Duration::from_secs(120);
const PER_SENDER_COOLDOWN: Duration = Duration::from_secs(3);
const MAX_SEEN_NONCES: usize = 512;
const MAX_SENDER_COOLDOWNS: usize = 256;
const MAX_CONCURRENT_WOL_SENDS: usize = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WolRequestPacket {
    v: u8,
    room: String,
    from: String,
    relay_ip: String,
    mac: String,
    nonce: String,
    ts: i64,
    sig: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WolAckPacket {
    v: u8,
    room: String,
    mac: String,
    nonce: String,
    ok: bool,
    msg: String,
    sig: String,
}

/// Parse & normalize a unicast MAC address (`AA:BB:CC:DD:EE:FF`, `aa-bb-cc-dd-ee-ff`,
/// `aabb.ccdd.eeff`, or 12 raw hex digits `aabbccddeeff`).
/// Rejects invalid separator layouts, all-zero `00:00:...`, broadcast `FF:FF:...`, and multicast MACs.
pub fn parse_and_normalize_mac(raw: &str) -> Result<([u8; 6], String), String> {
    let trimmed = raw.trim();
    let cleaned = if trimmed.len() == 12 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        trimmed.to_string()
    } else if trimmed.contains(':') && !trimmed.contains('-') && !trimmed.contains('.') {
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() != 6
            || parts
                .iter()
                .any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(format!(
                "MAC 地址格式无效：`{trimmed}`（示例：AA:BB:CC:DD:EE:FF）"
            ));
        }
        parts.concat()
    } else if trimmed.contains('-') && !trimmed.contains(':') && !trimmed.contains('.') {
        let parts: Vec<&str> = trimmed.split('-').collect();
        if parts.len() != 6
            || parts
                .iter()
                .any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(format!(
                "MAC 地址格式无效：`{trimmed}`（示例：AA-BB-CC-DD-EE-FF）"
            ));
        }
        parts.concat()
    } else if trimmed.contains('.') && !trimmed.contains(':') && !trimmed.contains('-') {
        let parts: Vec<&str> = trimmed.split('.').collect();
        if parts.len() != 3
            || parts
                .iter()
                .any(|p| p.len() != 4 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(format!(
                "MAC 地址格式无效：`{trimmed}`（示例：AABB.CCDD.EEFF）"
            ));
        }
        parts.concat()
    } else {
        return Err(format!(
            "MAC 地址格式无效：`{trimmed}`（示例：AA:BB:CC:DD:EE:FF）"
        ));
    };
    let bytes_vec = hex::decode(&cleaned).map_err(|_| "MAC 地址解析失败".to_string())?;
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&bytes_vec[..6]);
    if mac == [0u8; 6] || mac == [0xFF; 6] {
        return Err("MAC 地址不能为全 0 或全 F 广播地址".to_string());
    }
    if (mac[0] & 0x01) != 0 {
        return Err("MAC 地址不能为组播地址（首字节末位必须为偶数）".to_string());
    }
    let formatted = format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    );
    Ok((mac, formatted))
}

/// Build the standard 102-byte Wake-on-LAN Magic Packet (`6 × 0xFF` followed by `16 × MAC`).
pub fn build_magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut pkt = [0u8; 102];
    pkt[..6].fill(0xFF);
    for i in 0..16 {
        let off = 6 + i * 6;
        pkt[off..off + 6].copy_from_slice(&mac);
    }
    pkt
}

/// Broadcast a WoL Magic Packet onto the local physical LAN (255.255.255.255:9/7 + directed NIC broadcasts).
pub fn send_local_wol_magic_packet(mac: [u8; 6]) -> Result<usize, String> {
    let pkt = build_magic_packet(mac);
    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .map_err(|e| format!("创建 WoL UDP 套接字失败: {e}"))?;
    sock.set_broadcast(true)
        .map_err(|e| format!("启用 UDP 广播权限失败: {e}"))?;

    let mut targets: Vec<SocketAddrV4> = vec![
        SocketAddrV4::new(Ipv4Addr::BROADCAST, 9),
        SocketAddrV4::new(Ipv4Addr::BROADCAST, 7),
    ];
    for bcast in crate::network::detect_physical_broadcast_addrs() {
        let addr = SocketAddrV4::new(bcast, 9);
        if !targets.contains(&addr) {
            targets.push(addr);
        }
    }

    let mut sent = 0usize;
    for round in 0..3 {
        for &target in &targets {
            if sock.send_to(&pkt, SocketAddr::V4(target)).is_ok() {
                sent += 1;
            }
        }
        if round < 2 {
            std::thread::sleep(Duration::from_millis(35));
        }
    }
    if sent == 0 {
        return Err("发送 WoL 魔术包失败（无法访问局域网广播地址）".to_string());
    }
    Ok(sent)
}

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

fn req_sign_input(
    room: &str,
    from: &str,
    relay_ip: &str,
    mac: &str,
    nonce: &str,
    ts: i64,
) -> String {
    format!(
        "{WOL_REQ_DOMAIN}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{ts}",
        room.len(),
        room,
        from.len(),
        from,
        relay_ip.len(),
        relay_ip,
        mac.len(),
        mac,
        nonce.len(),
        nonce,
    )
}

fn ack_sign_input(room: &str, mac: &str, nonce: &str, ok: bool, msg: &str) -> String {
    format!(
        "{WOL_ACK_DOMAIN}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        room.len(),
        room,
        mac.len(),
        mac,
        nonce.len(),
        nonce,
        u8::from(ok),
        msg.len(),
        msg,
    )
}

fn generate_nonce() -> String {
    let mut raw = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut raw);
    hex::encode(raw)
}

fn sanitize_sender(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || has_forbidden_control_or_format_chars(trimmed) {
        return "LanLink".to_string();
    }
    trimmed.chars().take(32).collect()
}

pub fn encode_wol_request(
    room_name: &str,
    room_secret: &str,
    from_nickname: &str,
    relay_ip: &str,
    mac_norm: &str,
    now_ts: i64,
) -> Result<(String, Vec<u8>), String> {
    let room = room_name.trim();
    let relay = relay_ip.trim();
    let from = sanitize_sender(from_nickname);
    if room.is_empty() || room_secret.is_empty() || relay.is_empty() {
        return Err("房间凭证无效，无法发送签名唤醒请求".into());
    }
    let nonce = generate_nonce();
    let sig = hmac_sha256(
        room_secret.as_bytes(),
        req_sign_input(room, &from, relay, mac_norm, &nonce, now_ts).as_bytes(),
    );
    let pkt = WolRequestPacket {
        v: 1,
        room: room.to_string(),
        from,
        relay_ip: relay.to_string(),
        mac: mac_norm.to_string(),
        nonce: nonce.clone(),
        ts: now_ts,
        sig: hex::encode(sig),
    };
    let bytes = serde_json::to_vec(&pkt).map_err(|e| format!("序列化 WoL 请求失败: {e}"))?;
    Ok((nonce, bytes))
}

/// Verify an incoming WoL request packet; returns `(from_nickname, mac_bytes, mac_norm, nonce)`.
pub fn decode_and_verify_wol_request(
    raw: &[u8],
    expected_room: &str,
    room_secret: &str,
    expected_relay_ip: &str,
    now_ts: i64,
) -> Option<(String, [u8; 6], String, String)> {
    if raw.is_empty() || raw.len() > MAX_WOL_PACKET_BYTES || room_secret.is_empty() {
        return None;
    }
    let pkt: WolRequestPacket = serde_json::from_slice(raw).ok()?;
    if pkt.v != 1
        || pkt.room != expected_room.trim()
        || pkt.relay_ip != expected_relay_ip.trim()
        || pkt.nonce.len() != 16
        || !pkt.nonce.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let delta = now_ts.saturating_sub(pkt.ts);
    if !(-MAX_FUTURE_SKEW_SECS..=MAX_CLOCK_SKEW_SECS).contains(&delta) {
        return None;
    }
    let (mac_bytes, mac_norm) = parse_and_normalize_mac(&pkt.mac).ok()?;
    if mac_norm != pkt.mac {
        return None;
    }
    let sig_bytes = hex::decode(&pkt.sig).ok()?;
    let expected = hmac_sha256(
        room_secret.as_bytes(),
        req_sign_input(
            &pkt.room,
            &pkt.from,
            &pkt.relay_ip,
            &pkt.mac,
            &pkt.nonce,
            pkt.ts,
        )
        .as_bytes(),
    );
    if !constant_time_eq(&sig_bytes, &expected) {
        return None;
    }
    Some((sanitize_sender(&pkt.from), mac_bytes, mac_norm, pkt.nonce))
}

fn encode_wol_ack(
    room_name: &str,
    room_secret: &str,
    mac_norm: &str,
    nonce: &str,
    ok: bool,
    msg: &str,
) -> Option<Vec<u8>> {
    let sig = hmac_sha256(
        room_secret.as_bytes(),
        ack_sign_input(room_name, mac_norm, nonce, ok, msg).as_bytes(),
    );
    let pkt = WolAckPacket {
        v: 1,
        room: room_name.to_string(),
        mac: mac_norm.to_string(),
        nonce: nonce.to_string(),
        ok,
        msg: msg.to_string(),
        sig: hex::encode(sig),
    };
    serde_json::to_vec(&pkt).ok()
}

fn decode_and_verify_wol_ack(
    raw: &[u8],
    expected_room: &str,
    room_secret: &str,
    expected_mac: &str,
    expected_nonce: &str,
) -> Option<(bool, String)> {
    if raw.is_empty() || raw.len() > MAX_WOL_PACKET_BYTES {
        return None;
    }
    let pkt: WolAckPacket = serde_json::from_slice(raw).ok()?;
    if pkt.v != 1
        || pkt.room != expected_room.trim()
        || pkt.mac != expected_mac
        || pkt.nonce != expected_nonce
    {
        return None;
    }
    let sig_bytes = hex::decode(&pkt.sig).ok()?;
    let expected = hmac_sha256(
        room_secret.as_bytes(),
        ack_sign_input(&pkt.room, &pkt.mac, &pkt.nonce, pkt.ok, &pkt.msg).as_bytes(),
    );
    if !constant_time_eq(&sig_bytes, &expected) {
        return None;
    }
    let safe_msg = if crate::models::has_forbidden_control_or_format_chars(&pkt.msg) {
        if pkt.ok {
            "已发送 WoL 魔术包".to_string()
        } else {
            "代发唤醒失败".to_string()
        }
    } else {
        pkt.msg.trim().chars().take(200).collect()
    };
    Some((pkt.ok, safe_msg))
}

/// Send an authenticated remote Wake-on-LAN request over the virtual LAN to an always-on
/// relay peer (e.g. OpenWrt router / NAS / home PC with `allow_wol_relay == true`), waiting up
/// to 2.5 seconds for its signed ACK confirmation.
pub async fn send_signed_wol_via_peer(
    local_virtual_ip: Ipv4Addr,
    relay_peer_ip: Ipv4Addr,
    room_name: &str,
    room_secret: &str,
    from_nickname: &str,
    mac_norm: &str,
) -> Result<String, String> {
    if relay_peer_ip == local_virtual_ip {
        let (mac_bytes, _) = parse_and_normalize_mac(mac_norm)?;
        let sent = tokio::task::spawn_blocking(move || send_local_wol_magic_packet(mac_bytes))
            .await
            .map_err(|e| format!("本地发送 WoL 异常: {e}"))??;
        return Ok(format!(
            "已在本机局域网向 {mac_norm} 广播 WoL 魔术包（共 {sent} 次）"
        ));
    }

    let now_ts = Utc::now().timestamp();
    let relay_str = relay_peer_ip.to_string();
    let (nonce, payload) = encode_wol_request(
        room_name,
        room_secret,
        from_nickname,
        &relay_str,
        mac_norm,
        now_ts,
    )?;

    let sock = UdpSocket::bind(SocketAddr::V4(SocketAddrV4::new(local_virtual_ip, 0)))
        .await
        .map_err(|e| format!("无法绑定本机虚拟 IP 发送唤醒请求: {e}"))?;
    let dest = SocketAddr::V4(SocketAddrV4::new(relay_peer_ip, WOL_UDP_PORT));
    sock.send_to(&payload, dest)
        .await
        .map_err(|e| format!("发送远程唤醒请求失败: {e}"))?;

    let mut buf = [0u8; 640];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2500);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "已向代发节点 {relay_peer_ip} 发送唤醒请求，但 2.5 秒内未收到回执（请确认该节点在线且已开启「允许代发 WoL 唤醒」）"
            ));
        }
        match tokio::time::timeout(remaining, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, src))) => {
                if src.ip() != std::net::IpAddr::V4(relay_peer_ip) {
                    continue;
                }
                if let Some((ok, msg)) =
                    decode_and_verify_wol_ack(&buf[..n], room_name, room_secret, mac_norm, &nonce)
                {
                    return if ok {
                        Ok(msg)
                    } else {
                        Err(format!("代发节点 {relay_peer_ip} 唤醒失败：{msg}"))
                    };
                }
            }
            Ok(Err(_)) | Err(_) => {
                return Err(format!(
                    "代发节点 {relay_peer_ip} 未响应唤醒请求（请确认该节点在线、使用 TUN 模式且已开启「允许代发 WoL 唤醒」）"
                ));
            }
        }
    }
}

/// Active virtual-LAN WoL relay listener (runs ONLY on rooms that explicitly enabled `allow_wol_relay`).
pub struct WolRelayListener {
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl WolRelayListener {
    pub fn start(
        bind_ip: Ipv4Addr,
        room_name: String,
        room_secret: String,
        allowed_macs: Option<std::collections::HashSet<String>>,
        log_tx: mpsc::UnboundedSender<(String, String)>,
    ) -> Self {
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            let bind_addr = SocketAddr::V4(SocketAddrV4::new(bind_ip, WOL_UDP_PORT));
            let mut attempt: u32 = 0;
            let sock = loop {
                if *stop_rx.borrow() {
                    return;
                }
                match UdpSocket::bind(bind_addr).await {
                    Ok(s) => break s,
                    Err(e) => {
                        attempt = attempt.saturating_add(1);
                        if attempt == 16 {
                            let _ = log_tx.send((
                                "warn".to_string(),
                                format!("WoL 代发监听暂未绑定 {bind_addr}（{e}），将持续等待虚拟网卡就绪"),
                            ));
                        }
                        let backoff = if attempt < 16 {
                            Duration::from_millis(500)
                        } else {
                            Duration::from_secs(2)
                        };
                        tokio::select! {
                            _ = stop_rx.changed() => { return; }
                            _ = tokio::time::sleep(backoff) => {}
                        }
                    }
                }
            };
            let sock = Arc::new(sock);
            let send_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_WOL_SENDS));
            let _ = log_tx.send((
                "ok".to_string(),
                format!("已开启本房间 WoL 远程唤醒代发服务 ({bind_addr})"),
            ));

            let bind_ip_str = bind_ip.to_string();
            let mut buf = [0u8; 640];
            let mut seen_nonces: HashMap<String, Instant> = HashMap::new();
            let mut sender_cooldowns: HashMap<Ipv4Addr, Instant> = HashMap::new();

            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                    res = sock.recv_from(&mut buf) => {
                        let Ok((n, src)) = res else {
                            continue;
                        };
                        let SocketAddr::V4(src_v4) = src else {
                            continue;
                        };
                        let sender_ip = *src_v4.ip();
                        let now_inst = Instant::now();

                        // 1. Authenticate FIRST so unauthenticated floods can never poison per-sender cooldowns.
                        let now_ts = Utc::now().timestamp();
                        let Some((from_nick, mac_bytes, mac_norm, nonce)) = decode_and_verify_wol_request(
                            &buf[..n],
                            &room_name,
                            &room_secret,
                            &bind_ip_str,
                            now_ts,
                        ) else {
                            continue;
                        };

                        // 2. Prune & enforce bounded replay / per-sender cooldown caches.
                        seen_nonces.retain(|_, ts| now_inst.duration_since(*ts) < REPLAY_CACHE_TTL);
                        sender_cooldowns.retain(|_, ts| now_inst.duration_since(*ts) < REPLAY_CACHE_TTL);
                        if seen_nonces.contains_key(&nonce) {
                            continue;
                        }
                        if let Some(prev) = sender_cooldowns.get(&sender_ip) {
                            if now_inst.duration_since(*prev) < PER_SENDER_COOLDOWN {
                                continue;
                            }
                        }
                        if seen_nonces.len() >= MAX_SEEN_NONCES {
                            if let Some(oldest) = seen_nonces
                                .iter()
                                .min_by_key(|(_, ts)| **ts)
                                .map(|(k, _)| k.clone())
                            {
                                seen_nonces.remove(&oldest);
                            }
                        }
                        if sender_cooldowns.len() >= MAX_SENDER_COOLDOWNS {
                            if let Some(oldest) = sender_cooldowns
                                .iter()
                                .min_by_key(|(_, ts)| **ts)
                                .map(|(k, _)| *k)
                            {
                                sender_cooldowns.remove(&oldest);
                            }
                        }
                        seen_nonces.insert(nonce.clone(), now_inst);
                        sender_cooldowns.insert(sender_ip, now_inst);

                        // 2b. Optional per-room MAC allowlist guard (minimum-privilege mode).
                        if let Some(ref wl) = allowed_macs {
                            if !wl.contains(&mac_norm) {
                                let _ = log_tx.send((
                                    "warn".to_string(),
                                    format!("已拦截「{from_nick}」({sender_ip}) 对未登记 MAC {mac_norm} 的唤醒请求（白名单保护）"),
                                ));
                                if let Some(ack_bytes) = encode_wol_ack(
                                    &room_name,
                                    &room_secret,
                                    &mac_norm,
                                    &nonce,
                                    false,
                                    "代发节点已开启白名单保护，仅允许唤醒已登记的设备 MAC",
                                ) {
                                    let _ = sock.send_to(&ack_bytes, src).await;
                                }
                                continue;
                            }
                        }

                        // 3. Bound concurrent blocking broadcasts so the Tokio blocking pool cannot be saturated.
                        let Ok(permit) = Arc::clone(&send_sem).try_acquire_owned() else {
                            if let Some(ack_bytes) = encode_wol_ack(
                                &room_name,
                                &room_secret,
                                &mac_norm,
                                &nonce,
                                false,
                                "代发节点当前唤醒请求繁忙，请稍后再试",
                            ) {
                                let _ = sock.send_to(&ack_bytes, src).await;
                            }
                            continue;
                        };

                        let sock_c = Arc::clone(&sock);
                        let room_c = room_name.clone();
                        let secret_c = room_secret.clone();
                        let bind_ip_c = bind_ip_str.clone();
                        let log_tx_c = log_tx.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let send_res = tokio::task::spawn_blocking(move || {
                                send_local_wol_magic_packet(mac_bytes)
                            })
                            .await
                            .map_err(|e| format!("执行唤醒任务异常: {e}"))
                            .and_then(|r| r);

                            let (ok, ack_msg) = match send_res {
                                Ok(cnt) => {
                                    let msg = format!(
                                        "代发节点 ({bind_ip_c}) 已向 {mac_norm} 广播 WoL 魔术包（{cnt} 次）"
                                    );
                                    let _ = log_tx_c.send((
                                        "ok".to_string(),
                                        format!("已响应「{from_nick}」({sender_ip}) 的 WoL 远程唤醒请求 → {mac_norm}"),
                                    ));
                                    (true, msg)
                                }
                                Err(e) => {
                                    let _ = log_tx_c.send((
                                        "warn".to_string(),
                                        format!("响应「{from_nick}」的 WoL 唤醒失败 ({mac_norm}): {e}"),
                                    ));
                                    (false, e)
                                }
                            };

                            if let Some(ack_bytes) =
                                encode_wol_ack(&room_c, &secret_c, &mac_norm, &nonce, ok, &ack_msg)
                            {
                                let _ = sock_c.send_to(&ack_bytes, src).await;
                            }
                        });
                    }
                }
            }
        });
        Self { stop_tx, task }
    }

    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
        self.task.abort();
    }
}

impl Drop for WolRelayListener {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mac_parse_and_magic_packet() {
        let (bytes, norm) = parse_and_normalize_mac("aa-bb-cc-dd-ee-ff").unwrap();
        assert_eq!(bytes, [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
        assert_eq!(norm, "AA:BB:CC:DD:EE:FF");
        assert_eq!(
            parse_and_normalize_mac("001122334455").unwrap().1,
            "00:11:22:33:44:55"
        );
        assert_eq!(
            parse_and_normalize_mac("0011.2233.4455").unwrap().1,
            "00:11:22:33:44:55"
        );
        assert!(parse_and_normalize_mac("00:00:00:00:00:00").is_err());
        assert!(parse_and_normalize_mac("FF:FF:FF:FF:FF:FF").is_err());
        assert!(parse_and_normalize_mac("01:00:5E:00:00:01").is_err());
        assert!(parse_and_normalize_mac("A:A:B:B:C:C:DDEEFF").is_err());
        assert!(parse_and_normalize_mac("not-a-mac").is_err());

        let pkt = build_magic_packet(bytes);
        assert_eq!(pkt.len(), 102);
        assert_eq!(&pkt[..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(&pkt[6 + i * 6..12 + i * 6], &bytes);
        }
    }

    #[test]
    fn test_wol_hmac_roundtrip_and_tamper_rejection() {
        let now = 1_750_000_000i64;
        let (nonce, pkt) = encode_wol_request(
            "home-lan",
            "super-secret",
            "Alice",
            "10.144.144.1",
            "AA:BB:CC:DD:EE:FF",
            now,
        )
        .unwrap();

        let verified =
            decode_and_verify_wol_request(&pkt, "home-lan", "super-secret", "10.144.144.1", now + 2)
                .unwrap();
        assert_eq!(verified.0, "Alice");
        assert_eq!(verified.2, "AA:BB:CC:DD:EE:FF");
        assert_eq!(verified.3, nonce);

        // Wrong secret / wrong room / wrong relay IP / expired timestamp MUST fail
        assert!(decode_and_verify_wol_request(&pkt, "home-lan", "wrong", "10.144.144.1", now).is_none());
        assert!(decode_and_verify_wol_request(&pkt, "other", "super-secret", "10.144.144.1", now).is_none());
        assert!(decode_and_verify_wol_request(&pkt, "home-lan", "super-secret", "10.144.144.2", now).is_none());
        assert!(decode_and_verify_wol_request(&pkt, "home-lan", "super-secret", "10.144.144.1", now + 120).is_none());

        // Signed ACK roundtrip
        let ack = encode_wol_ack("home-lan", "super-secret", "AA:BB:CC:DD:EE:FF", &nonce, true, "OK").unwrap();
        let (ok, msg) = decode_and_verify_wol_ack(&ack, "home-lan", "super-secret", "AA:BB:CC:DD:EE:FF", &nonce).unwrap();
        assert!(ok);
        assert_eq!(msg, "OK");
        assert!(decode_and_verify_wol_ack(&ack, "home-lan", "wrong", "AA:BB:CC:DD:EE:FF", &nonce).is_none());
    }
}
