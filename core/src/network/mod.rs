mod cidr;
mod firewall;
mod probe;
mod stun_dns;

use std::collections::BTreeSet;
use std::net::Ipv4Addr;

use chrono::Utc;

use crate::easytier::discover_easytier_binaries;
use crate::models::DiagnosticReport;

pub use cidr::{
    cidr_contains_ipv4, cidr_overlaps_local_physical_lan,
    cidr_overlaps_local_physical_lan_excluding, cidr_overlaps_occupied_networks, cidrs_overlap,
    detect_arp_neighbors,
    detect_occupied_ipv4_networks, detect_occupied_ipv4_networks_excluding,
    detect_physical_broadcast_addrs, detect_physical_private_lan_cidrs, detect_proxy_tun_from_ips,
    enumerate_local_ipv4_addrs, enumerate_local_ipv4_networks, has_linux_tun_capability,
    is_elevated_admin, is_lanlink_virtual_ipv4, pick_non_conflicting_host_vip_cidr,
    sanitize_private_virtual_subnet_cidr, suggest_room_host_vip,
    validate_and_normalize_private_cidr, validate_private_cidr_or_host_ip, Ipv4Network,
};
#[cfg(test)]
pub use cidr::pick_non_conflicting_host_vip;
pub use firewall::{
    cleanup_windows_virtual_lan_firewall_rule, cleanup_windows_virtual_lan_firewall_rule_for,
    fix_windows_firewall_for_lanlink, fix_windows_firewall_for_lanlink_adapter,
    set_lanlink_adapter_metric_win32, set_lanlink_adapter_metric_win32_for,
};
pub use probe::{run_continuous_ping, test_remote_port};
pub use stun_dns::{
    build_dns_a_query, build_quic_version_probe, build_stun_binding_request,
    classify_stun_observations, detect_default_outbound_ipv4, detect_local_ips,
    detect_router_fake_ip_dns, enumerate_global_ipv6_addrs, invalidate_bypass_dns_cache,
    is_proxy_fake_ipv4, is_public_global_ipv6, is_valid_quic_version_negotiation,
    parse_dns_a_response, parse_doh_json_a_records, parse_doh_json_aaaa_records,
    parse_stun_binding_response, ping_relay_uri, pre_resolve_fake_ip_peer_uris, probe_stun_nat,
    resolve_ipv4_bypass_fake_ip, resolve_ipv6_via_doh,
};

/// Run a complete network & environment self-check.
pub async fn run_diagnostics(custom_easytier_dir: Option<&std::path::Path>) -> DiagnosticReport {
    let (local_ipv4s, local_ipv6s, has_public_ipv6) = detect_local_ips().await;
    let all_nets = detect_occupied_ipv4_networks();
    let all_v4: Vec<Ipv4Addr> = all_nets.iter().map(|n| n.ip).collect();
    let proxy_tun_detected = detect_proxy_tun_from_ips(&all_v4);
    let router_fake_ip_detected = if proxy_tun_detected {
        false
    } else {
        detect_router_fake_ip_dns().await
    };
    let occupied_subnets: Vec<String> = all_nets
        .iter()
        .copied()
        .map(Ipv4Network::to_cidr_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (stun_public_addr, nat_hint) = probe_stun_nat().await;
    let bins = discover_easytier_binaries(custom_easytier_dir);
    let admin = is_elevated_admin();
    let tun_ready = admin
        || bins
            .core_path
            .as_deref()
            .is_some_and(has_linux_tun_capability);

    let mut notes = Vec::new();
    if bins.core_path.is_none() {
        let bin_hint = if cfg!(windows) {
            "easytier-core.exe"
        } else {
            "easytier-core"
        };
        notes.push(format!(
            "未检测到 easytier-core 二进制文件，请将 {bin_hint} 放入 bin/ 目录。"
        ));
    }
    if !tun_ready {
        notes.push("当前未授权 TUN 权限：免权限模式可直接使用；如需虚拟局域网模式，打开 TUN 开关并完成授权即可。".to_string());
    }
    if proxy_tun_detected {
        notes.push("检测到本机代理虚拟网卡，LanLink 已自动预解析中继地址绕过分流。若仍延迟偏高，可切换规则模式或临时关闭代理。".to_string());
    } else if router_fake_ip_detected {
        notes.push("检测到路由器透明代理，LanLink 已自动预解析中继地址。如需最佳直连，请在路由器分流规则中放行 11010/3478 端口。".to_string());
    }
    if has_public_ipv6 {
        notes.push("检测到公网 IPv6，将优先尝试低延迟 IPv6 直连。".to_string());
    }

    DiagnosticReport {
        checked_at: Some(Utc::now()),
        has_public_ipv6,
        local_ipv4s,
        local_ipv6s,
        stun_public_addr,
        nat_hint,
        easytier_found: bins.core_path.is_some(),
        easytier_path: bins.core_path.map(|p| p.display().to_string()),
        easytier_cli_found: bins.cli_path.is_some(),
        is_elevated_admin: tun_ready,
        proxy_tun_detected,
        router_fake_ip_detected,
        occupied_subnets,
        log_file_path: None,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::cidr::{parse_proc_net_arp, parse_windows_arp_output};
    use super::probe::parse_ping_time_ms;
    use super::stun_dns::{dns_response_has_fake_ipv4, STUN_MAGIC_COOKIE};
    use super::*;

    use crate::models::PortProtocol;

    #[test]
    fn test_stun_xor_mapped_ipv4_parsing() {
        let tx_id = [1u8; 12];
        let mut resp = vec![0u8; 32];
        resp[0..2].copy_from_slice(&0x0101u16.to_be_bytes()); // Binding Success
        resp[2..4].copy_from_slice(&12u16.to_be_bytes()); // 12 bytes payload
        resp[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        resp[8..20].copy_from_slice(&tx_id);

        // Attribute: XOR-MAPPED-ADDRESS (0x0020), len 8
        resp[20..22].copy_from_slice(&0x0020u16.to_be_bytes());
        resp[22..24].copy_from_slice(&8u16.to_be_bytes());
        resp[24] = 0;
        resp[25] = 0x01; // IPv4
        let port: u16 = 54321;
        let xport = port ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
        resp[26..28].copy_from_slice(&xport.to_be_bytes());
        let ip = u32::from(Ipv4Addr::new(114, 114, 114, 114));
        let xip = ip ^ STUN_MAGIC_COOKIE;
        resp[28..32].copy_from_slice(&xip.to_be_bytes());

        let parsed = parse_stun_binding_response(&resp, &tx_id).unwrap();
        assert_eq!(parsed, "114.114.114.114:54321".parse().unwrap());
    }

    #[test]
    fn test_sanitize_private_virtual_subnet_cidr() {
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("10.145.144.1/24")),
            "10.145.144.0/24"
        );
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("172.24.144.0/24")),
            "172.24.144.0/24"
        );
        // Public IP or non-/24 prefix must fall back safely to default private /24
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("8.8.8.0/24")),
            "10.144.144.0/24"
        );
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(Some("10.0.0.0/8")),
            "10.144.144.0/24"
        );
        assert_eq!(
            sanitize_private_virtual_subnet_cidr(None),
            "10.144.144.0/24"
        );
    }

    #[test]
    fn test_subnet_conflict_avoidance_and_proxy_tun_detection() {
        let occupied = vec![(192, 168, 1), (10, 144, 144), (10, 145, 144)];
        let (vip, avoided) = pick_non_conflicting_host_vip(None, &occupied);
        assert!(avoided);
        assert_eq!(vip, "10.146.144.1");

        let clean = vec![(192, 168, 1)];
        let (vip2, avoided2) = pick_non_conflicting_host_vip(None, &clean);
        assert!(!avoided2);
        assert_eq!(vip2, "10.144.144.1");

        assert!(detect_proxy_tun_from_ips(&[Ipv4Addr::new(198, 18, 0, 1)]));
        assert!(!detect_proxy_tun_from_ips(&[Ipv4Addr::new(192, 168, 1, 5)]));
    }

    #[test]
    fn test_cidr_slash8_and_slash16_conflict_avoidance() {
        // /16 ZeroTier on 10.144.0.0/16 must force avoidance out of 10.144.144.0/24
        let zt16 = vec![Ipv4Network::from_prefix(Ipv4Addr::new(10, 144, 5, 9), 16)];
        let (vip1, avoided1) = pick_non_conflicting_host_vip_cidr(None, &zt16);
        assert!(avoided1);
        assert_eq!(vip1, "10.145.144.1");

        // Corporate VPN on 10.0.0.0/8 must fall back into 172.24.144.1
        let corp8 = vec![Ipv4Network::from_prefix(Ipv4Addr::new(10, 1, 2, 3), 8)];
        let (vip2, avoided2) = pick_non_conflicting_host_vip_cidr(None, &corp8);
        assert!(avoided2);
        assert_eq!(vip2, "172.24.144.1");
    }

    #[tokio::test]
    async fn test_port_tester_rejects_public_ips() {
        let resp = test_remote_port("8.8.8.8", 53, PortProtocol::Tcp).await;
        assert!(!resp.reachable);
        assert_eq!(resp.status, "unreachable");
        assert!(resp.detail.contains("拒绝公网地址"));

        // Silent UDP listener (does not echo empty probe) must report `unknown`, not `unreachable`.
        let silent_udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = silent_udp.local_addr().unwrap().port();
        let udp_resp = test_remote_port("127.0.0.1", port, PortProtocol::Udp).await;
        assert!(!udp_resp.reachable);
        assert_eq!(udp_resp.status, "unknown");
        drop(silent_udp);
    }

    #[test]
    fn test_public_ipv6_fake_ip_and_direct_dns_codec() {
        assert!(is_public_global_ipv6("240e:3b4:1234::88".parse().unwrap()));
        assert!(!is_public_global_ipv6("fdfe:dcba:9876::1".parse().unwrap())); // Clash ULA
        assert!(!is_public_global_ipv6("fe80::1".parse().unwrap())); // Link-local
        assert!(!is_public_global_ipv6("2001:db8::1".parse().unwrap())); // Documentation
        assert!(!is_public_global_ipv6("2001::1".parse().unwrap())); // Teredo

        assert!(is_proxy_fake_ipv4(Ipv4Addr::new(198, 18, 0, 42)));
        assert!(is_proxy_fake_ipv4(Ipv4Addr::new(198, 19, 255, 1)));
        assert!(!is_proxy_fake_ipv4(Ipv4Addr::new(183, 66, 27, 22)));

        let query = build_dns_a_query("public.easytier.cn", 0x1234).unwrap();
        assert_eq!(&query[0..2], &[0x12, 0x34]);

        // Craft a minimal valid DNS A response with pointer compression (0xC0, 0x0C) -> 183.66.27.22
        let mut resp = query.clone();
        resp[2] = 0x81; // QR=1, RD=1
        resp[3] = 0x80; // RA=1, RCODE=0
        resp[7] = 0x01; // ANCOUNT=1
        resp.extend_from_slice(&[
            0xC0, 0x0C, // Pointer to QNAME at offset 12
            0x00, 0x01, // TYPE A
            0x00, 0x01, // CLASS IN
            0x00, 0x00, 0x00, 0x3C, // TTL 60s
            0x00, 0x04, // RDLENGTH 4
            183, 66, 27, 22,
        ]);
        assert_eq!(
            parse_dns_a_response(&resp, 0x1234),
            vec![Ipv4Addr::new(183, 66, 27, 22)]
        );
        assert!(!dns_response_has_fake_ipv4(&resp, 0x1234));
        assert!(parse_dns_a_response(&resp, 0x9999).is_empty());

        // Fake-IP response (e.g. 198.19.128.52 from router UDP:53 hijack) must be rejected by
        // parse_dns_a_response and immediately flagged by dns_response_has_fake_ipv4.
        let mut fake_resp = resp.clone();
        let tail = fake_resp.len() - 4;
        fake_resp[tail..].copy_from_slice(&[198, 19, 128, 52]);
        assert!(parse_dns_a_response(&fake_resp, 0x1234).is_empty());
        assert!(dns_response_has_fake_ipv4(&fake_resp, 0x1234));
    }

    #[test]
    fn test_validate_and_normalize_private_cidr() {
        assert_eq!(
            validate_and_normalize_private_cidr("192.168.1.55/24", 16, 30)
                .unwrap()
                .2,
            "192.168.1.0/24"
        );
        assert_eq!(
            validate_and_normalize_private_cidr("10.200.1.9/24", 12, 30)
                .unwrap()
                .2,
            "10.200.1.0/24"
        );
        assert_eq!(
            validate_and_normalize_private_cidr("172.16.5.1/16", 12, 30)
                .unwrap()
                .2,
            "172.16.0.0/16"
        );
        // Must strictly reject 0.0.0.0/0, public ranges, proxy TUN 198.18.0.0/15, and overflow across RFC1918
        assert!(validate_and_normalize_private_cidr("0.0.0.0/0", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("8.8.8.0/24", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("198.18.0.0/16", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("192.168.0.0/15", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("172.16.0.0/11", 12, 30).is_err());
        assert!(validate_and_normalize_private_cidr("127.0.0.0/24", 12, 30).is_err());

        // /32 single-device host route & bare IP normalization
        assert_eq!(
            validate_private_cidr_or_host_ip("192.168.1.50", 16, 32)
                .unwrap()
                .2,
            "192.168.1.50/32"
        );
        assert_eq!(
            validate_private_cidr_or_host_ip("10.200.1.50/32", 12, 32)
                .unwrap()
                .2,
            "10.200.1.50/32"
        );
        assert!(validate_private_cidr_or_host_ip("8.8.8.8", 16, 32).is_err());
        assert!(cidrs_overlap(
            Ipv4Addr::new(192, 168, 1, 0),
            24,
            Ipv4Addr::new(192, 168, 1, 50),
            32
        ));
        assert!(!cidrs_overlap(
            Ipv4Addr::new(192, 168, 1, 0),
            24,
            Ipv4Addr::new(10, 200, 1, 50),
            32
        ));
        assert_eq!(parse_ping_time_ms("64 bytes from 10.144.144.1: icmp_seq=1 ttl=64 time=12.4 ms"), Some(12.4));
        assert_eq!(parse_ping_time_ms("来自 10.144.144.1 的回复: 字节=32 时间<1ms TTL=128"), Some(1.0));
        let mut arp_out = Vec::new();
        let mut arp_seen = std::collections::HashSet::new();
        parse_proc_net_arp(
            "IP address HW type Flags HW address Mask Device\n192.168.1.50 0x1 0x2 aa:bb:cc:dd:ee:ff * br-lan\n192.168.1.51 0x1 0x0 00:00:00:00:00:00 * br-lan\n",
            &mut arp_out,
            &mut arp_seen,
        );
        assert_eq!(arp_out.len(), 1);
        assert_eq!(arp_out[0].ip, "192.168.1.50");
        assert_eq!(arp_out[0].mac, "AA:BB:CC:DD:EE:FF");

        let mut win_out = Vec::new();
        let mut win_seen = std::collections::HashSet::new();
        parse_windows_arp_output(
            "接口: 192.168.1.10 --- 0x5\n  Internet 地址         物理地址              类型\n  192.168.1.60          aa-bb-cc-dd-ee-02     动态\n  224.0.0.22            01-00-5e-00-00-16     静态\n",
            &mut win_out,
            &mut win_seen,
        );
        assert_eq!(win_out.len(), 1);
        assert_eq!(win_out[0].ip, "192.168.1.60");
        assert_eq!(win_out[0].mac, "AA:BB:CC:DD:EE:02");
    }

    #[test]
    fn test_doh_json_parser_and_stun_multi_exit_classification() {
        let json = r#"{"Status":0,"Answer":[{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"198.18.0.99"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"169.254.169.254"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"10.0.0.1"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"100.64.0.1"},{"name":"et1.fuis.top.","type":1,"TTL":300,"data":"47.103.35.100"},{"name":"et1.fuis.top.","type":28,"TTL":300,"data":"::1"},{"name":"et1.fuis.top.","type":28,"TTL":300,"data":"fe80::1"},{"name":"et1.fuis.top.","type":28,"TTL":300,"data":"2408:4005:100::1"}]}"#;
        let ips = parse_doh_json_a_records(json);
        assert_eq!(ips, vec![Ipv4Addr::new(47, 103, 35, 100)]);
        let ip6s = parse_doh_json_aaaa_records(json);
        assert_eq!(
            ip6s,
            vec!["2408:4005:100::1".parse::<Ipv6Addr>().unwrap()]
        );

        // QUIC Version Negotiation probe codec verification
        let dcid = [1, 2, 3, 4, 5, 6, 7, 8];
        let scid = [9, 10, 11, 12, 13, 14, 15, 16];
        let probe = build_quic_version_probe(dcid, scid);
        assert_eq!(probe.len(), 1200);
        assert_eq!(&probe[1..5], &[0x0a, 0x0a, 0x0a, 0x0a]);
        let mut vn = vec![0x80, 0, 0, 0, 0, 8];
        vn.extend_from_slice(&scid);
        vn.push(8);
        vn.extend_from_slice(&dcid);
        vn.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]); // QUIC v1
        assert!(is_valid_quic_version_negotiation(&vn, dcid, scid));
        assert!(!is_valid_quic_version_negotiation(&vn, scid, dcid));

        let cone = classify_stun_observations(&[
            "114.1.2.3:50000".parse().unwrap(),
            "114.1.2.3:50000".parse().unwrap(),
        ]);
        assert!(cone.contains("锥型"));

        let sym = classify_stun_observations(&[
            "114.1.2.3:50000".parse().unwrap(),
            "114.1.2.3:50001".parse().unwrap(),
        ]);
        assert!(sym.contains("对称型"));

        let proxy_split = classify_stun_observations(&[
            "114.1.2.3:50000".parse().unwrap(),
            "192.238.204.45:12345".parse().unwrap(),
        ]);
        assert!(proxy_split.contains("路由代理分流"));
    }
}
