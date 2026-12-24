mod actions;
pub(crate) mod lifecycle;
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

/// Collect enabled custom relays plus up to 3 fastest reachable/untested public relays.
/// - Caps default public relays at 3 to reduce EasyTier multi-relay OSPF route flapping while
///   keeping cross-ISP/cross-region overlap between friends.
/// - Excludes high-latency (`>= 150ms`) cross-region/overseas relays whenever at least 2 fast
///   (`< 120ms`) reachable relays are available, preventing overseas nodes from causing sudden
///   latency spikes on domestic sessions.
/// - Never starves EasyTier down to 0~1 nodes when a transient router-proxy DNS hiccup marks public
///   relays temporarily unreachable during background ping: pads up to 3 nodes (raw IPv4 first).
pub(super) fn collect_default_relay_uris(cfg: &PersistedConfig, use_public: bool) -> Vec<String> {
    const MAX_DEFAULT_PUBLIC_RELAYS: usize = 3;
    const FAST_RELAY_RTT_MS: f64 = 120.0;
    const SLOW_RELAY_EXCLUDE_RTT_MS: f64 = 150.0;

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
        let rtt_key = |r: &RelayNode| match r.last_rtt_ms {
            Some(v) if v.is_finite() => v,
            Some(_) => f64::INFINITY,
            None => 500.0,
        };
        pub_relays.sort_by(|a, b| rtt_key(a).total_cmp(&rtt_key(b)));
        let mut seen_pub_uris = std::collections::HashSet::new();
        pub_relays.retain(|r| seen_pub_uris.insert(r.uri.clone()));
        let fast_reachable_count = pub_relays
            .iter()
            .filter(|r| {
                r.reachable == Some(true)
                    && r.last_rtt_ms.is_some_and(|ms| ms < FAST_RELAY_RTT_MS)
            })
            .count();
        let fast_uris: std::collections::HashSet<&str> = pub_relays
            .iter()
            .filter(|r| {
                r.reachable == Some(true)
                    && r.last_rtt_ms.is_some_and(|ms| ms < FAST_RELAY_RTT_MS)
            })
            .map(|r| r.uri.as_str())
            .collect();
        let mut selected_fast_count = relay_uris
            .iter()
            .filter(|u| fast_uris.contains(u.as_str()))
            .count();
        let mut added_pub = 0usize;
        for r in &pub_relays {
            if added_pub >= MAX_DEFAULT_PUBLIC_RELAYS {
                break;
            }
            if fast_reachable_count >= 2
                && r.last_rtt_ms
                    .is_some_and(|ms| ms >= SLOW_RELAY_EXCLUDE_RTT_MS)
            {
                continue;
            }
            if !relay_uris.contains(&r.uri) {
                relay_uris.push(r.uri.clone());
                added_pub += 1;
                if r.reachable == Some(true)
                    && r.last_rtt_ms.is_some_and(|ms| ms < FAST_RELAY_RTT_MS)
                {
                    selected_fast_count += 1;
                }
            }
        }
        // Fallback padding: ONLY pull in slow (>=150ms) or unreachable relays when fewer than 2
        // unique fast reachable relays are selected (including fast public relays already present
        // as custom relays). When >= 2 fast (<120ms) relays are already selected, never pollute the
        // room with slow overseas nodes or unreachable peers.
        if selected_fast_count < 2 {
            for r in &pub_relays {
                if added_pub >= MAX_DEFAULT_PUBLIC_RELAYS {
                    break;
                }
                if !relay_uris.contains(&r.uri) {
                    relay_uris.push(r.uri.clone());
                    added_pub += 1;
                    if r.reachable == Some(true)
                        && r.last_rtt_ms.is_some_and(|ms| ms < FAST_RELAY_RTT_MS)
                    {
                        selected_fast_count += 1;
                    }
                }
            }
        }
        if selected_fast_count < 2 && added_pub < 2 {
            let mut fallback: Vec<&RelayNode> = cfg
                .relays
                .iter()
                .filter(|r| r.is_public && r.enabled && r.reachable == Some(false))
                .collect();
            fallback.sort_by_key(|r| if uri_uses_raw_ipv4(&r.uri) { 0u8 } else { 1u8 });
            for r in fallback {
                if added_pub >= MAX_DEFAULT_PUBLIC_RELAYS {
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

/// Allocate the first unused TUN device name (`LanLink`, `LanLink-2`, `LanLink-3`, `LanLink-4`, ...).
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn make_pub_relay(id: &str, uri: &str, reachable: Option<bool>, rtt: Option<f64>) -> RelayNode {
        RelayNode {
            id: id.into(),
            name: id.into(),
            uri: uri.into(),
            notes: String::new(),
            is_public: true,
            is_builtin: true,
            enabled: true,
            last_rtt_ms: rtt,
            reachable,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn test_collect_default_relay_uris_caps_at_3_and_excludes_slow_overseas() {
        let mut cfg = PersistedConfig {
            relays: vec![
                make_pub_relay("sh", "tcp://sh.example:11010", Some(true), Some(25.0)),
                make_pub_relay("hz", "tcp://hz.example:11010", Some(true), Some(38.0)),
                make_pub_relay("us", "tcp://us.example:11010", Some(true), Some(210.0)),
                make_pub_relay("gz", "tcp://gz.example:11010", Some(true), Some(48.0)),
                make_pub_relay("hk", "tcp://hk.example:11010", Some(true), Some(95.0)),
            ],
            ..Default::default()
        };
        let picked = collect_default_relay_uris(&cfg, true);
        assert_eq!(
            picked,
            vec![
                "tcp://sh.example:11010",
                "tcp://hz.example:11010",
                "tcp://gz.example:11010",
            ]
        );

        // When 2 fast (<120ms) relays exist alongside a slow (210ms) overseas relay, keep ONLY
        // the 2 fast relays so the slow overseas node never pollutes OSPF routing.
        cfg.relays = vec![
            make_pub_relay("sh", "tcp://sh.example:11010", Some(true), Some(25.0)),
            make_pub_relay("hz", "tcp://hz.example:11010", Some(true), Some(42.0)),
            make_pub_relay("us", "tcp://us.example:11010", Some(true), Some(210.0)),
        ];
        let two_fast = collect_default_relay_uris(&cfg, true);
        assert_eq!(
            two_fast,
            vec!["tcp://sh.example:11010", "tcp://hz.example:11010"]
        );

        // Overseas users with NO fast (<120ms) relays still receive reachable high-latency nodes.
        cfg.relays = vec![
            make_pub_relay("us1", "tcp://us1.example:11010", Some(true), Some(180.0)),
            make_pub_relay("us2", "tcp://us2.example:11010", Some(true), Some(220.0)),
        ];
        let overseas = collect_default_relay_uris(&cfg, true);
        assert_eq!(
            overseas,
            vec!["tcp://us1.example:11010", "tcp://us2.example:11010"]
        );
    }
}
