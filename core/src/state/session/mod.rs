mod actions;
mod lifecycle;
mod poller;

use std::net::Ipv4Addr;

use crate::config::PersistedConfig;
use crate::models::{PortProtocol, RelayNode};

/// Returns true if an EasyTier URI host is already a raw IPv4 address (immune to router Fake-IP DNS).
pub(super) fn uri_uses_raw_ipv4(uri: &str) -> bool {
    let Some((_, rest)) = uri.split_once("://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or(rest);
    let host = host_port
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(host_port);
    host.parse::<Ipv4Addr>().is_ok()
}

/// Collect enabled custom relays plus up to 4 fastest reachable/untested public relays.
/// Never starves EasyTier down to 0~1 nodes when a transient router-proxy DNS hiccup marks public
/// relays temporarily unreachable during background ping: pads up to 4 nodes (raw IPv4 first).
pub(super) fn collect_default_relay_uris(cfg: &PersistedConfig, use_public: bool) -> Vec<String> {
    let mut relay_uris: Vec<String> = Vec::new();
    for r in cfg.relays.iter().filter(|r| !r.is_public && r.enabled) {
        if !relay_uris.contains(&r.uri) {
            relay_uris.push(r.uri.clone());
        }
    }
    if use_public {
        let mut pub_relays: Vec<&RelayNode> = cfg
            .relays
            .iter()
            .filter(|r| r.is_public && r.enabled && r.reachable != Some(false))
            .collect();
        pub_relays.sort_by(|a, b| {
            a.last_rtt_ms
                .unwrap_or(500.0)
                .partial_cmp(&b.last_rtt_ms.unwrap_or(500.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut added_pub = 0usize;
        for r in pub_relays {
            if added_pub >= 4 {
                break;
            }
            if !relay_uris.contains(&r.uri) {
                relay_uris.push(r.uri.clone());
                added_pub += 1;
            }
        }
        // Fallback padding: if fewer than 4 public relays survived ping (e.g. router Fake-IP timed
        // out domain probes), pad from remaining enabled public relays (preferring raw IPv4 first)
        // so EasyTier always has multiple failover relays instead of looping on a single peer.
        if added_pub < 4 {
            let mut fallback: Vec<&RelayNode> = cfg
                .relays
                .iter()
                .filter(|r| r.is_public && r.enabled && r.reachable == Some(false))
                .collect();
            fallback.sort_by_key(|r| if uri_uses_raw_ipv4(&r.uri) { 0u8 } else { 1u8 });
            for r in fallback {
                if added_pub >= 4 {
                    break;
                }
                if !relay_uris.contains(&r.uri) {
                    relay_uris.push(r.uri.clone());
                    added_pub += 1;
                }
            }
        }
    }
    relay_uris
}

pub(super) fn expand_protocols(p: PortProtocol) -> &'static [PortProtocol] {
    match p {
        PortProtocol::Tcp => &[PortProtocol::Tcp],
        PortProtocol::Udp => &[PortProtocol::Udp],
        PortProtocol::Both => &[PortProtocol::Tcp, PortProtocol::Udp],
    }
}

/// Allocate the first unused Wintun device name (`LanLink`, `LanLink-2`, `LanLink-3`, `LanLink-4`, ...).
pub(super) fn pick_free_dev_name(used: &[String]) -> String {
    if cfg!(target_os = "android") {
        return "LanLink".to_string();
    }
    const CANDIDATES: &[&str] = &["LanLink", "LanLink-2", "LanLink-3", "LanLink-4"];
    for cand in CANDIDATES {
        if !used.iter().any(|u| u.eq_ignore_ascii_case(cand)) {
            return (*cand).to_string();
        }
    }
    for idx in 5u32..=64u32 {
        let cand = format!("LanLink-{idx}");
        if !used.iter().any(|u| u.eq_ignore_ascii_case(&cand)) {
            return cand;
        }
    }
    format!("LanLink-{}", &uuid::Uuid::new_v4().simple().to_string()[..6])
}
