use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use crate::easytier::{parse_subnet_prefix, query_peers_json_from};
use crate::models::{DiscoveredRoute, NetworkMode, PeerInfo, RoomRole, SessionStatus};
use crate::state::{AppState, SessionSlot};

impl AppState {
    /// Spawn background peer/health poller for a session slot.
    pub(super) async fn spawn_session_poller(
        self: &Arc<Self>,
        slot: Arc<SessionSlot>,
        my_gen: u64,
    ) {
        let state_poll = Arc::clone(self);
        let slot_poll = Arc::clone(&slot);
        let poller = tokio::spawn(async move {
            state_poll.run_session_poller(slot_poll, my_gen).await;
        });
        *slot.poller_task.lock().await = Some(poller);
    }

    async fn run_session_poller(self: Arc<Self>, slot_poll: Arc<SessionSlot>, my_gen: u64) {
        let state_poll = self;
        let mut ticks: u64 = 0;
        let poller_started_at = std::time::Instant::now();
        let mut last_wall = std::time::SystemTime::now();
        let mut last_outbound_ip = if !cfg!(target_os = "android") {
            crate::network::detect_default_outbound_ipv4()
        } else {
            None
        };
        let mut net_change_grace_until: Option<std::time::Instant> = None;
        let mut zero_connectivity_since: Option<std::time::Instant> = None;
        let mut last_outbound_probe_at = std::time::Instant::now();
        loop {
            let is_live = state_poll
                .sessions
                .read()
                .await
                .iter()
                .any(|s| s.session_id == slot_poll.session_id && s.gen == my_gen);
            if !is_live || state_poll.is_shutting_down() {
                break;
            }

            let (exited_msg, rpc_target) = {
                let mut guard = slot_poll.runner.lock().await;
                match guard.as_mut() {
                    Some(r) => (r.try_check_exited(), Some(r.rpc_target())),
                    None => (None, None),
                }
            };

            if let Some(msg) = exited_msg {
                let can_auto_restart = !cfg!(target_os = "android")
                    && !state_poll.is_shutting_down()
                    && !msg.contains("0xc0000135");
                let next_attempt = if can_auto_restart {
                    let mut tracker = state_poll.crash_restarts.lock().await;
                    let now = std::time::Instant::now();
                    tracker.retain(|_, (_, ts)| now.duration_since(*ts) < Duration::from_secs(180));
                    let entry = tracker
                        .entry(slot_poll.session_id.clone())
                        .or_insert((0, now));
                    if now.duration_since(entry.1) > Duration::from_secs(120) {
                        entry.0 = 0;
                    }
                    entry.1 = now;
                    if entry.0 < 3 {
                        entry.0 += 1;
                        Some(entry.0)
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some(attempt) = next_attempt {
                    let backoff_secs = 3u64 * (1u64 << (attempt - 1));
                    state_poll
                        .append_log(
                            "warn",
                            "easytier",
                            format!(
                                "房间「{}」引擎异常退出（{msg}），{backoff_secs} 秒后自动重连（第 {attempt}/3 次）...",
                                slot_poll.label
                            ),
                        )
                        .await;
                    {
                        let mut info = slot_poll.info.write().await;
                        info.status = SessionStatus::Starting;
                        info.error_message = Some(format!(
                            "引擎意外中断，正在自动重连（第 {attempt}/3 次）..."
                        ));
                    }
                    state_poll.broadcast_snapshot().await;

                    let deadline = std::time::Instant::now() + Duration::from_secs(backoff_secs);
                    let mut aborted = false;
                    while std::time::Instant::now() < deadline {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        let still_same = !state_poll.is_shutting_down()
                            && state_poll.sessions.read().await.iter().any(|s| {
                                s.session_id == slot_poll.session_id && s.gen == my_gen
                            });
                        if !still_same {
                            aborted = true;
                            break;
                        }
                    }
                    if aborted {
                        break;
                    }

                    let req = slot_poll.last_req.read().await.clone();
                    let session_id = slot_poll.session_id.clone();
                    let is_ephemeral = slot_poll.is_ephemeral;
                    match state_poll
                        .auto_restart_crashed_slot(session_id, my_gen, req, is_ephemeral)
                        .await
                    {
                        Ok(true) => {
                            state_poll
                                .append_log(
                                    "ok",
                                    "easytier",
                                    format!("房间「{}」自动重连成功", slot_poll.label),
                                )
                                .await;
                            break;
                        }
                        Ok(false) => {
                            // Slot was replaced or manually stopped while acquiring lock
                            break;
                        }
                        Err(restart_err) => {
                            state_poll
                                .append_log(
                                    "error",
                                    "easytier",
                                    format!(
                                        "房间「{}」自动重连失败: {restart_err}",
                                        slot_poll.label
                                    ),
                                )
                                .await;
                            let _op2 = state_poll.session_op_lock.lock().await;
                            let still_same = !state_poll.is_shutting_down()
                                && state_poll.sessions.read().await.iter().any(|s| {
                                    s.session_id == slot_poll.session_id && s.gen == my_gen
                                });
                            if !still_same {
                                break;
                            }
                            let mut err_info = slot_poll.info.read().await.clone();
                            err_info.status = SessionStatus::Error;
                            err_info.error_message = Some(restart_err);
                            state_poll
                                .stop_single_slot_locked(&slot_poll.session_id, false, true, false)
                                .await;
                            if state_poll.sessions.read().await.is_empty() {
                                *state_poll.last_error_session.write().await = Some(err_info);
                            }
                            state_poll.broadcast_snapshot().await;
                            break;
                        }
                    }
                }

                state_poll
                    .append_log(
                        "error",
                        "easytier",
                        format!("房间「{}」引擎异常退出: {msg}", slot_poll.label),
                    )
                    .await;
                let _op = state_poll.session_op_lock.lock().await;
                let still_same = !state_poll.is_shutting_down()
                    && state_poll.sessions.read().await.iter().any(|s| {
                        s.session_id == slot_poll.session_id && s.gen == my_gen
                    });
                if !still_same {
                    break;
                }
                let mut err_info = slot_poll.info.read().await.clone();
                err_info.status = SessionStatus::Error;
                err_info.error_message = Some(msg);
                state_poll
                    .stop_single_slot_locked(&slot_poll.session_id, false, true, false)
                    .await;
                if state_poll.sessions.read().await.is_empty() {
                    *state_poll.last_error_session.write().await = Some(err_info);
                }
                state_poll.broadcast_snapshot().await;
                break;
            }

            let include_routes = cfg!(target_os = "android")
                || (state_poll.persisted.read().await.settings.pro_mode
                    && (ticks == 0 || ticks.is_multiple_of(4)));
            let queried_peers = if let Some(target) = rpc_target {
                query_peers_json_from(&target, include_routes).await
            } else {
                None
            };

            let is_still_live = state_poll
                .sessions
                .read()
                .await
                .iter()
                .any(|s| s.session_id == slot_poll.session_id && s.gen == my_gen);
            if !is_still_live {
                break;
            }

            let query_succeeded = queried_peers.is_some();
            let changed = if let Some(mut peers) = queried_peers {
                // When we skipped the extra `easytier-cli route` spawn this tick, preserve each
                // peer's previously discovered `proxy_cidrs` so Pro-mode routes never flicker.
                if !include_routes {
                    let prev = slot_poll.peers.read().await;
                    for p in &mut peers {
                        if p.proxy_cidrs.is_empty() && !p.virtual_ip.is_empty() {
                            if let Some(old) =
                                prev.iter().find(|o| o.virtual_ip == p.virtual_ip)
                            {
                                p.proxy_cidrs = old.proxy_cidrs.clone();
                            }
                        }
                    }
                }
                state_poll
                    .apply_peers_update_for(&slot_poll, peers, true)
                    .await
            } else {
                false
            };

            // Periodically push snapshot if broadcast/civ6 counters changed or peers changed
            let addons_active = ticks.is_multiple_of(3)
                && (state_poll.broadcast_owner_session_id.read().await.as_deref()
                    == Some(slot_poll.session_id.as_str())
                    || state_poll.civ6_owner_session_id.read().await.as_deref()
                        == Some(slot_poll.session_id.as_str()));
            if changed || addons_active {
                state_poll.broadcast_snapshot().await;
            }

            // Runtime self-healing watchdog (desktop/Linux):
            // 1) Detect OS sleep/hibernation wake-up via wall-clock jump (>25s per 2s tick)
            // 2) Detect outbound IPv4 change (Wi-Fi <-> Ethernet / DHCP renewal) every ~10s
            // 3) Detect dead-relay stall (0 public relays & 0 remote peers for >= 24s) and auto-failover
            if !cfg!(target_os = "android") {
                let now_wall = std::time::SystemTime::now();
                if now_wall
                    .duration_since(last_wall)
                    .unwrap_or_default()
                    > Duration::from_secs(25)
                {
                    crate::network::invalidate_bypass_dns_cache();
                    net_change_grace_until =
                        Some(std::time::Instant::now() + Duration::from_secs(8));
                    state_poll
                        .append_log(
                            "info",
                            "session",
                            format!(
                                "检测到系统休眠唤醒，正在核验房间「{}」隧道连通性...",
                                slot_poll.label
                            ),
                        )
                        .await;
                }
                last_wall = now_wall;

                if last_outbound_probe_at.elapsed() >= Duration::from_secs(10) {
                    last_outbound_probe_at = std::time::Instant::now();
                    if let Ok(Ok(Some(cur_ip))) = tokio::time::timeout(
                        Duration::from_secs(2),
                        tokio::task::spawn_blocking(crate::network::detect_default_outbound_ipv4),
                    )
                    .await
                    {
                        if last_outbound_ip.is_some_and(|prev| prev != cur_ip) {
                            crate::network::invalidate_bypass_dns_cache();
                            net_change_grace_until =
                                Some(std::time::Instant::now() + Duration::from_secs(8));
                            state_poll
                                .append_log(
                                    "info",
                                    "session",
                                    format!(
                                        "检测到本机网络切换 ({cur_ip})，正在核验房间「{}」连通性...",
                                        slot_poll.label
                                    ),
                                )
                                .await;
                        }
                        last_outbound_ip = Some(cur_ip);
                    }
                }

                let (has_relay, has_remote_peer) = {
                    let ps = slot_poll.peers.read().await;
                    (
                        ps.iter().any(|p| p.is_public_server),
                        ps.iter().any(|p| !p.is_self && !p.is_public_server),
                    )
                };
                if !query_succeeded {
                    // Observation unavailable (e.g. missing easytier-cli or transient RPC timeout):
                    // never mistake a query failure for a dead tunnel and disrupt working traffic.
                    zero_connectivity_since = None;
                } else if has_relay || has_remote_peer {
                    zero_connectivity_since = None;
                    net_change_grace_until = None;
                } else {
                    let now_inst = std::time::Instant::now();
                    let zero_since = *zero_connectivity_since.get_or_insert(now_inst);
                    let should_net_recover = match net_change_grace_until {
                        Some(deadline) if now_inst >= deadline => {
                            net_change_grace_until = None;
                            true
                        }
                        _ => false,
                    };
                    let use_pub = {
                        let lr = slot_poll.last_req.read().await;
                        lr.use_public_relays == Some(true)
                            || (lr.use_public_relays.is_none() && lr.peer_uris.is_empty())
                    };
                    let failover_ready = state_poll
                        .failover_cooldowns
                        .lock()
                        .await
                        .get(&slot_poll.session_id)
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(90));
                    let should_relay_failover = !should_net_recover
                        && use_pub
                        && zero_since.elapsed() >= Duration::from_secs(24)
                        && failover_ready;

                    if should_net_recover || should_relay_failover {
                        zero_connectivity_since = None;
                        if should_relay_failover {
                            state_poll
                                .failover_cooldowns
                                .lock()
                                .await
                                .insert(slot_poll.session_id.clone(), std::time::Instant::now());
                            state_poll
                                .append_log(
                                    "warn",
                                    "session",
                                    format!(
                                        "房间「{}」连续 24 秒未连上任何中继或成员，正在自动测速并切换可用节点...",
                                        slot_poll.label
                                    ),
                                )
                                .await;
                            let _ = state_poll.ping_all_relays().await;
                        } else {
                            state_poll
                                .append_log(
                                    "info",
                                    "session",
                                    format!(
                                        "网络切换/唤醒后房间「{}」隧道失联，正在自动重建连接...",
                                        slot_poll.label
                                    ),
                                )
                                .await;
                        }
                        let req = slot_poll.last_req.read().await.clone();
                        let sid = slot_poll.session_id.clone();
                        let eph = slot_poll.is_ephemeral;
                        if let Ok(true) = state_poll
                            .auto_restart_crashed_slot(sid, my_gen, req, eph)
                            .await
                        {
                            break;
                        }
                    }
                }
            }

            ticks = ticks.wrapping_add(1);
            // Fast-poll (800ms) during initial peer discovery (first 16s while no remote peer is visible),
            // 2s for the currently focused room, and 5s for background concurrent rooms (waking within 1s
            // if the user switches focus onto this room) to cut multi-room `easytier-cli` wakeups.
            let fast_discovery = poller_started_at.elapsed() < Duration::from_secs(16)
                && !slot_poll
                    .peers
                    .read()
                    .await
                    .iter()
                    .any(|p| !p.is_self && !p.is_public_server);
            if fast_discovery {
                tokio::time::sleep(Duration::from_millis(800)).await;
            } else {
                let is_focused = state_poll
                    .focused_session_id
                    .read()
                    .await
                    .as_deref()
                    .is_none_or(|fid| fid == slot_poll.session_id);
                if is_focused {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                } else {
                    for _ in 0..5 {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        if state_poll.is_shutting_down()
                            || state_poll
                                .focused_session_id
                                .read()
                                .await
                                .as_deref()
                                == Some(slot_poll.session_id.as_str())
                        {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Apply fresh EasyTier peer list to a specific session slot.
    pub(super) async fn apply_peers_update_for(
        self: &Arc<Self>,
        slot: &Arc<SessionSlot>,
        peers: Vec<PeerInfo>,
        allow_auto_reload: bool,
    ) -> bool {
        let (total_rx, total_tx) = slot.traffic_tracker.write().await.update(&peers);

        let (my_vip, is_tun_mode) = {
            let s = slot.info.read().await;
            (s.virtual_ip.clone(), s.mode == NetworkMode::Tun)
        };
        let my_v4 = my_vip.parse::<Ipv4Addr>().ok();
        let my_subnet = my_v4.map(|ip| {
            let o = ip.octets();
            (o[0], o[1], o[2])
        });

        let remote_vips: Vec<Ipv4Addr> = peers
            .iter()
            .filter(|p| !p.is_self && !p.is_public_server)
            .filter_map(|p| p.virtual_ip.parse::<Ipv4Addr>().ok())
            .filter(|ip| {
                let o = ip.octets();
                if o[3] == 0 || o[3] == 255 || my_v4 == Some(*ip) {
                    return false;
                }
                my_subnet.is_none_or(|(a, b, c)| (o[0], o[1], o[2]) == (a, b, c))
            })
            .collect();
        *slot.peer_vips_shared.write().await = remote_vips;

        let pub_srv = peers
            .iter()
            .filter(|p| p.is_public_server)
            .min_by(|a, b| {
                a.latency_ms
                    .unwrap_or(9999.0)
                    .partial_cmp(&b.latency_ms.unwrap_or(9999.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

        let mut conflict_warning: Option<String> = peers
            .iter()
            .find(|p| {
                !p.is_self && !p.is_public_server && !my_vip.is_empty() && p.virtual_ip == my_vip
            })
            .map(|other| {
                format!(
                    "检测到虚拟 IP 冲突 ({my_vip})：你与成员「{}」分配了相同 IP（通常是因为双方均以「房主」身份启动了同名房）。请其中一方切换为「加入者」重连！",
                    other.hostname
                )
            });

        if conflict_warning.is_none() {
            let mut seen_remote: HashMap<&str, &str> = HashMap::new();
            for p in peers.iter().filter(|p| {
                !p.is_self && !p.is_public_server && !p.virtual_ip.is_empty()
            }) {
                if let Some(&first_name) = seen_remote.get(p.virtual_ip.as_str()) {
                    conflict_warning = Some(format!(
                        "检测到房间内虚拟 IP 冲突 ({})：成员「{}」与「{}」使用了相同 IP（可能同时以房主启动），请其中一方切换为「加入者」！",
                        p.virtual_ip, first_name, p.hostname
                    ));
                    break;
                }
                seen_remote.insert(p.virtual_ip.as_str(), p.hostname.as_str());
            }
        }

        let mut detected_next_host_vip: Option<String> = None;
        let mut session_changed = false;
        {
            let mut s = slot.info.write().await;
            let next_relay_name = pub_srv.map(|p| p.hostname.clone());
            let next_relay_rtt = pub_srv.and_then(|p| p.latency_ms);
            if s.connected_relay_name != next_relay_name
                || s.connected_relay_rtt_ms != next_relay_rtt
                || s.total_rx_bytes != total_rx
                || s.total_tx_bytes != total_tx
                || s.ip_conflict_warning != conflict_warning
            {
                session_changed = true;
            }
            s.connected_relay_name = next_relay_name;
            s.connected_relay_rtt_ms = next_relay_rtt;
            s.total_rx_bytes = total_rx;
            s.total_tx_bytes = total_tx;
            s.ip_conflict_warning = conflict_warning;
            let expected_host_visible = peers
                .iter()
                .any(|p| !p.is_self && !p.is_public_server && p.virtual_ip == s.host_virtual_ip);
            if expected_host_visible {
                slot.seen_expected_host.store(true, Ordering::SeqCst);
            }
            if allow_auto_reload
                && s.role == RoomRole::Client
                && !expected_host_visible
                && !slot.seen_expected_host.load(Ordering::SeqCst)
            {
                let dot1_remotes: Vec<&PeerInfo> = peers
                    .iter()
                    .filter(|p| {
                        !p.is_self
                            && !p.is_public_server
                            && p.virtual_ip.ends_with(".1")
                            && p.virtual_ip
                                .parse::<Ipv4Addr>()
                                .is_ok_and(|ip| ip.is_private())
                    })
                    .collect();
                if dot1_remotes.len() == 1 {
                    let next_vip = dot1_remotes[0].virtual_ip.clone();
                    if next_vip != s.host_virtual_ip {
                        detected_next_host_vip = Some(next_vip);
                    }
                }
            }
        }

        if let Some(ref next_vip) = detected_next_host_vip {
            let need_tun_subnet_align = is_tun_mode
                && (my_vip.is_empty()
                    || parse_subnet_prefix(&my_vip) != parse_subnet_prefix(next_vip));
            if !is_tun_mode || need_tun_subnet_align {
                // Pass ONLY the minimal delta (`SyncHostVip`) so the latest `slot.last_req`
                // is read INSIDE `session_op_lock` and concurrent same-generation user toggles
                // (e.g. TUN Civ6 / broadcast relay) are never overwritten!
                let state_reload = Arc::clone(self);
                let sid = slot.session_id.clone();
                let expected_gen = slot.gen;
                let next_vip_owned = next_vip.clone();
                let only_notun = !need_tun_subnet_align;
                tokio::spawn(async move {
                    let _ = state_reload
                        .hot_reload_session_slot_with_adjustment(
                            &sid,
                            expected_gen,
                            super::lifecycle::SessionAutoAdjustment::SyncHostVip(
                                next_vip_owned.clone(),
                            ),
                            &format!("自动同步房主避让网段 ({next_vip_owned})"),
                            only_notun,
                        )
                        .await;
                });
            } else {
                // Same-subnet TUN update: safe to apply in place without engine reload.
                slot.info.write().await.host_virtual_ip = next_vip.clone();
                let has_civ6_override = {
                    let mut lr = slot.last_req.write().await;
                    lr.host_virtual_ip_override = Some(next_vip.clone());
                    lr.auto_virtual_ip = None;
                    lr.civ6_host_ip_override
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
                };
                session_changed = true;
                // Only update Civ6 target when no explicit independent `civ6_host_ip_override` is set.
                if !has_civ6_override {
                    let mut civ6 = self.civ6.lock().await;
                    if civ6.is_enabled()
                        && civ6.owner_session_id() == Some(slot.session_id.as_str())
                    {
                        civ6.set_target_host_ip(next_vip.clone());
                    }
                }
            }
        }

        // Automatic Client Virtual IP Collision Avoidance:
        // If an unpinned Client happens to hash to the same `.2..=249` IP as another member,
        // pick a free octet in the same `/24` and smoothly hot-reload instead of stranding the user.
        if allow_auto_reload
            && detected_next_host_vip.is_none()
            && !my_vip.is_empty()
            && !my_vip.ends_with(".1")
            && peers.iter().any(|p| !p.is_self && !p.is_public_server && p.virtual_ip == my_vip)
        {
            // Read `info` and `last_req` in separate scopes (never nest locks).
            let is_client = slot.info.read().await.role == RoomRole::Client;
            let has_override = slot.last_req.read().await.virtual_ip_override.is_some();
            if is_client && !has_override {
                let (a, b, c) = parse_subnet_prefix(&my_vip);
                let used: std::collections::HashSet<String> = peers
                    .iter()
                    .filter(|p| !p.is_public_server && !p.virtual_ip.is_empty())
                    .map(|p| p.virtual_ip.clone())
                    .collect();
                let start_octet = 2 + (rand::random::<u8>() % 248);
                let picked = (0..248u16).find_map(|offset| {
                    let oct = 2 + (((start_octet as u16 - 2) + offset) % 248) as u8;
                    let cand = format!("{a}.{b}.{c}.{oct}");
                    (cand != my_vip && !used.contains(&cand)).then_some(cand)
                });
                if let Some(new_vip) = picked {
                    let state_reload = Arc::clone(self);
                    let sid = slot.session_id.clone();
                    let expected_gen = slot.gen;
                    tokio::spawn(async move {
                        let _ = state_reload
                            .hot_reload_session_slot_with_adjustment(
                                &sid,
                                expected_gen,
                                super::lifecycle::SessionAutoAdjustment::AvoidClientVipConflict(
                                    new_vip.clone(),
                                ),
                                &format!("客户端虚拟 IP 冲突，自动避让至 {new_vip}"),
                                false,
                            )
                            .await;
                    });
                }
            }
        }

        // Automatic Direct-UDP Packet Loss Guard:
        // EasyTier defaults to hop-count routing (`cost = 1` P2P always beats `cost = 2` relay),
        // so when ISP QoS throttles direct UDP P2P (sustained >= 8% loss for ~10s) while a relay
        // node is online, automatically switch this session to reliable TCP relay (`disable_p2p` +
        // `disable_udp_hole_punching`). Triggered at most once per session; user can restore P2P anytime.
        if allow_auto_reload
            && !slot.auto_relay_fallback_triggered.load(Ordering::SeqCst)
        {
            let has_connected_relay = peers.iter().any(|p| p.is_public_server)
                || slot.info.read().await.connected_relay_name.is_some();
            let worst_lossy_udp_peer = peers
                .iter()
                .filter(|p| {
                    if p.is_self || p.is_public_server || !p.route_type.eq_ignore_ascii_case("p2p") {
                        return false;
                    }
                    let proto = p.tunnel_proto.to_ascii_lowercase();
                    let is_udp_family =
                        proto.contains("udp") || proto.contains("wg") || proto.contains("quic");
                    is_udp_family && p.loss_rate.is_some_and(|lr| lr >= 8.0)
                })
                .max_by(|a, b| {
                    a.loss_rate
                        .unwrap_or(0.0)
                        .partial_cmp(&b.loss_rate.unwrap_or(0.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            let loss_key = (slot.session_id.clone(), slot.gen);
            if has_connected_relay {
                if let Some(bad_peer) = worst_lossy_udp_peer {
                    let _streak = slot.udp_p2p_loss_streak.fetch_add(1, Ordering::SeqCst);
                    let now = std::time::Instant::now();
                    let sustained = {
                        let mut since_map = self.udp_p2p_loss_since.lock().await;
                        let first = *since_map.entry(loss_key.clone()).or_insert(now);
                        now.duration_since(first) >= Duration::from_secs(10)
                    };
                    if sustained
                        && !slot
                            .auto_relay_fallback_triggered
                            .swap(true, Ordering::SeqCst)
                    {
                        let loss_pct = bad_peer.loss_rate.unwrap_or(8.0).round() as u32;
                        let peer_name = bad_peer.hostname.clone();
                        let reason = format!(
                            "检测到与「{peer_name}」UDP 直连持续高丢包 ({loss_pct}%)，已自动回退至稳定中继"
                        );
                        let state_fb = Arc::clone(self);
                        let slot_fb = Arc::clone(slot);
                        let sid = slot.session_id.clone();
                        let expected_gen = slot.gen;
                        let loss_key_fb = loss_key.clone();
                        tokio::spawn(async move {
                            match state_fb
                                .set_session_force_relay_for_gen(
                                    true,
                                    Some(&sid),
                                    Some(expected_gen),
                                    Some(reason),
                                )
                                .await
                            {
                                Ok(()) => {
                                    state_fb
                                        .udp_p2p_loss_since
                                        .lock()
                                        .await
                                        .remove(&loss_key_fb);
                                }
                                Err(err) => {
                                    slot_fb
                                        .auto_relay_fallback_triggered
                                        .store(false, Ordering::SeqCst);
                                    slot_fb
                                        .udp_p2p_loss_streak
                                        .store(0, Ordering::SeqCst);
                                    state_fb
                                        .udp_p2p_loss_since
                                        .lock()
                                        .await
                                        .remove(&loss_key_fb);
                                    state_fb
                                        .append_log(
                                            "warn",
                                            "session",
                                            format!("UDP 丢包自动切换稳定中继失败：{err}"),
                                        )
                                        .await;
                                }
                            }
                        });
                    }
                } else {
                    slot.udp_p2p_loss_streak.store(0, Ordering::SeqCst);
                    self.udp_p2p_loss_since.lock().await.remove(&loss_key);
                }
            } else {
                slot.udp_p2p_loss_streak.store(0, Ordering::SeqCst);
                self.udp_p2p_loss_since.lock().await.remove(&loss_key);
            }
        }

        // Emit concise Chinese lifecycle logs ONLY when a remote player joins, leaves, or upgrades to P2P
        let (prev_players, peers_changed): (HashMap<String, (String, String, String)>, bool) = {
            let prev = slot.peers.read().await;
            let same_peers = prev.len() == peers.len()
                && prev.iter().zip(peers.iter()).all(|(a, b)| {
                    a.id == b.id
                        && a.hostname == b.hostname
                        && a.virtual_ip == b.virtual_ip
                        && a.route_type == b.route_type
                        && a.tunnel_proto == b.tunnel_proto
                        && a.latency_ms == b.latency_ms
                        && a.loss_rate == b.loss_rate
                        && a.rx_bytes == b.rx_bytes
                        && a.tx_bytes == b.tx_bytes
                        && a.nat_type == b.nat_type
                        && a.is_self == b.is_self
                        && a.is_public_server == b.is_public_server
                        && a.proxy_cidrs == b.proxy_cidrs
                });
            let map = prev
                .iter()
                .filter(|p| !p.is_self && !p.is_public_server && !p.virtual_ip.is_empty())
                .map(|p| {
                    (
                        format!("{}|{}", p.hostname.to_ascii_lowercase(), p.virtual_ip),
                        (p.hostname.clone(), p.virtual_ip.clone(), p.route_type.clone()),
                    )
                })
                .collect();
            (map, !same_peers)
        };
        let next_players: HashMap<String, &PeerInfo> = peers
            .iter()
            .filter(|p| !p.is_self && !p.is_public_server && !p.virtual_ip.is_empty())
            .map(|p| (format!("{}|{}", p.hostname.to_ascii_lowercase(), p.virtual_ip), p))
            .collect();

        let mut peer_events: Vec<(&'static str, String)> = Vec::new();
        for (key, p) in &next_players {
            let lat_desc = p
                .latency_ms
                .map(|ms| format!(" {:.0}ms", ms))
                .unwrap_or_default();
            match prev_players.get(key) {
                None => {
                    let route_label = if p.route_type == "p2p" {
                        format!("P2P 直连{lat_desc}")
                    } else {
                        format!("中继转发{lat_desc}")
                    };
                    peer_events.push((
                        "ok",
                        format!(
                            "成员「{}」({}) 已进入「{}」（{}）",
                            p.hostname, p.virtual_ip, slot.label, route_label
                        ),
                    ));
                }
                Some((_, _, prev_route)) if prev_route != "p2p" && p.route_type == "p2p" => {
                    peer_events.push((
                        "ok",
                        format!("与「{}」已升级为 P2P 直连{}", p.hostname, lat_desc),
                    ));
                }
                _ => {}
            }
        }
        for (key, (name, vip, _)) in &prev_players {
            if !next_players.contains_key(key) {
                peer_events.push((
                    "info",
                    format!("成员「{}」({}) 已离开「{}」", name, vip, slot.label),
                ));
            }
        }

        if peers_changed {
            // Recompute remote advertised private subnets / `/32` single devices for 1-click acceptance in Pro mode.
            let pro_mode = self.persisted.read().await.settings.pro_mode;
            let next_discovered = if pro_mode {
                let live_tun_nets = self.live_tun_subnets().await;
                let (accepted_list, local_vip) = {
                    let s = slot.info.read().await;
                    (s.accept_routes.clone(), s.virtual_ip.parse::<Ipv4Addr>().ok())
                };
                let mut seen_cidrs: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut found: Vec<DiscoveredRoute> = Vec::new();
                for p in peers.iter().filter(|p| !p.is_self && !p.is_public_server) {
                    for cidr in &p.proxy_cidrs {
                        if let Ok((net, prefix, norm)) =
                            crate::network::validate_private_cidr_or_host_ip(cidr, 12, 32)
                        {
                            if local_vip.is_some_and(|vip| {
                                let o = vip.octets();
                                let vnet_addr = Ipv4Addr::new(o[0], o[1], o[2], 0);
                                crate::network::cidrs_overlap(net, prefix, vnet_addr, 24)
                            }) {
                                continue;
                            }
                            if seen_cidrs.insert(norm.clone()) {
                                let conflicts_local =
                                    crate::network::cidr_overlaps_local_physical_lan_excluding(
                                        &norm,
                                        &live_tun_nets,
                                    );
                                let accepted = accepted_list.contains(&norm);
                                found.push(DiscoveredRoute {
                                    cidr: norm,
                                    peer_hostname: p.hostname.clone(),
                                    peer_ip: p.virtual_ip.clone(),
                                    conflicts_local,
                                    accepted,
                                });
                            }
                        }
                    }
                }
                found
            } else {
                Vec::new()
            };
            {
                let mut info = slot.info.write().await;
                if info.discovered_routes != next_discovered {
                    info.discovered_routes = next_discovered;
                    session_changed = true;
                }
            }
            *slot.peers.write().await = peers;
        }
        let has_events = !peer_events.is_empty();
        for (lvl, msg) in peer_events {
            self.append_log(lvl, "room", msg).await;
        }
        session_changed || peers_changed || has_events
    }
}
