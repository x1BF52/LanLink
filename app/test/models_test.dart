import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/l10n/strings.dart';
import 'package:lanlink_app/models/app_models.dart';
import 'package:lanlink_app/theme/md3_theme.dart';

void main() {
  test('AppSnapshot parses Rust core JSON payload cleanly', () {
    final json = <String, dynamic>{
      'core_version': '0.1.0',
      'session': {
        'status': 'connected',
        'role': 'host',
        'mode': 'tun',
        'nickname': 'HostPC',
        'room_name': 'friday-night',
        'virtual_ip': '10.144.144.1',
        'host_virtual_ip': '10.144.144.1',
        'peer_uris': ['tcp://1.2.3.4:11010'],
        'enable_kcp': true,
      },
      'peers': [
        {
          'id': '1',
          'hostname': 'FriendPC',
          'virtual_ip': '10.144.144.18',
          'route_type': 'p2p',
          'tunnel_proto': 'udp',
          'latency_ms': 14.5,
          'loss_rate': 0.0,
          'rx_bytes': 1024,
          'tx_bytes': 2048,
          'nat_type': 'FullCone',
          'is_self': false,
        },
      ],
      'relays': [
        {
          'id': 'r1',
          'name': 'Tokyo VPS',
          'uri': 'tcp://1.2.3.4:11010',
          'notes': '1Gbps',
          'last_rtt_ms': 42.0,
          'reachable': true,
        },
      ],
      'port_forwards': [],
      'broadcast_relay': {
        'enabled': true,
        'ports': [4445, 19132],
        'forwarded_packets': 12,
        'last_activity': 'ok',
      },
      'civ6': {
        'enabled': false,
        'active_mode': 'inactive',
        'game_running': false,
        'processes': [],
        'room_port_62900_ready': false,
        'session_port_62056_ready': false,
        'ephemeral_port_count': 0,
        'target_host_ip': '10.144.144.1',
        'fake_host_ip': '127.0.127.1',
        'discovery_requests': 0,
        'discovery_responses': 0,
        'session_tx_packets': 0,
        'session_rx_packets': 0,
        'last_activity': 'off',
      },
      'diagnostics': {
        'has_public_ipv6': true,
        'local_ipv4s': ['192.168.1.10'],
        'local_ipv6s': ['240e::1'],
        'easytier_found': true,
        'easytier_cli_found': true,
        'is_elevated_admin': true,
        'notes': [],
      },
      'settings': {
        'nickname': 'HostPC',
        'preferred_mode': 'tun',
        'enable_kcp': true,
        'theme_mode': 'dark',
        'seed_color_hex': '#006E5F',
        'language': 'zh',
      },
      'recent_logs': [],
    };

    final snap = AppSnapshot.fromJson(json);
    expect(snap.session.isConnected, isTrue);
    expect(snap.session.virtualIp, '10.144.144.1');
    expect(snap.peers.single.routeType, 'p2p');
    expect(snap.peers.single.latencyMs, 14.5);
    expect(snap.civ6.enabled, isFalse);
    expect(snap.broadcastRelay.enabled, isTrue);
    expect(snap.settings.seedColorHex, '#006E5F');
  });

  test('MD3 theme builder produces valid light and dark schemes', () {
    final seed = parseSeedColor('#6750A4');
    final light = buildLanLinkTheme(seedColor: seed, brightness: Brightness.light);
    final dark = buildLanLinkTheme(seedColor: seed, brightness: Brightness.dark);
    expect(light.useMaterial3, isTrue);
    expect(dark.colorScheme.brightness, Brightness.dark);
    expect(const S('zh').navLobby, '联机大厅');
    expect(const S('en').navLobby, 'Lobby');
  });
}
