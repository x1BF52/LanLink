import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/l10n/strings.dart';
import 'package:lanlink_app/models/app_models.dart';
import 'package:lanlink_app/services/core_client.dart';
import 'package:lanlink_app/state/app_controller.dart';
import 'package:lanlink_app/theme/md3_theme.dart';
import 'package:lanlink_app/utils/crypto_util.dart';

void main() {
  test('AppSnapshot parses v0.2 Rust core JSON with rooms and public relays', () {
    final json = <String, dynamic>{
      'core_version': '0.2.0',
      'session': {
        'status': 'connected',
        'role': 'host',
        'mode': 'no_tun',
        'nickname': 'HostPC',
        'room_name': 'friday-night',
        'virtual_ip': '10.144.144.1',
        'host_virtual_ip': '10.144.144.1',
        'peer_uris': ['tcp://183.66.27.22:39409'],
        'enable_kcp': true,
        'connected_relay_name': 'PublicServer_Zkitefly-Easytier',
        'connected_relay_rtt_ms': 13.3,
        'total_rx_bytes': 4096,
        'total_tx_bytes': 2048,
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
          'is_public_server': false,
        },
        {
          'id': '2',
          'hostname': 'PublicServer_Zkitefly-Easytier',
          'virtual_ip': '',
          'route_type': 'p2p',
          'tunnel_proto': 'tcp',
          'latency_ms': 13.3,
          'loss_rate': 0.0,
          'rx_bytes': 512,
          'tx_bytes': 512,
          'nat_type': 'PortRestricted',
          'is_self': false,
          'is_public_server': true,
        },
      ],
      'relays': [
        {
          'id': 'pub-zkitefly',
          'name': '公益 · 重庆电信 (Zkitefly)',
          'uri': 'tcp://183.66.27.22:39409',
          'notes': 'verified',
          'is_public': true,
          'is_builtin': true,
          'last_rtt_ms': 13.3,
          'reachable': true,
        },
      ],
      'rooms': [
        {
          'id': 'r-1',
          'label': '我的开黑房间',
          'role': 'host',
          'mode': 'no_tun',
          'room_name': 'friday-night',
          'room_secret': 'abcd-1234',
          'peer_uris': [],
          'use_public_relays': true,
          'civ6_addon': false,
          'updated_at': '2026-12-03T00:00:00Z',
        },
      ],
      'active_room_id': 'r-1',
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
        'preferred_mode': 'no_tun',
        'enable_kcp': true,
        'theme_mode': 'dark',
        'seed_color_hex': '#006E5F',
        'language': 'zh',
      },
      'recent_logs': [],
    };

    final snap = AppSnapshot.fromJson(json);
    expect(snap.session.isConnected, isTrue);
    expect(snap.session.connectedRelayName, 'PublicServer_Zkitefly-Easytier');
    expect(snap.playerPeers.length, 1);
    expect(snap.peers.where((p) => p.isPublicServer).length, 1);
    expect(snap.activeRoom?.label, '我的开黑房间');
    expect(snap.relays.single.isPublic, isTrue);
    expect(snap.relays.single.enabled, isTrue);
    expect(formatBytes(4096), '4.0 KB');
  });

  test('MD3 theme builder produces valid light and dark schemes', () {
    final seed = parseSeedColor('#6750A4');
    final light = buildLanLinkTheme(seedColor: seed, brightness: Brightness.light);
    final dark = buildLanLinkTheme(seedColor: seed, brightness: Brightness.dark);
    expect(light.useMaterial3, isTrue);
    expect(dark.colorScheme.brightness, Brightness.dark);
    expect(const S('zh').navConnect, '联机');
    expect(const S('en').navConnect, 'Connect');
  });

  test('Dart model default modes align with Rust NetworkMode::Tun default', () {
    expect(const ActiveSessionInfo().mode, 'tun');
    expect(ActiveSessionInfo.fromJson(const {}).mode, 'tun');
    expect(RoomProfile.fromJson(const {}).mode, 'tun');
    expect(UserSettings.fromJson(const {}).preferredMode, 'tun');
    expect(UserSettings.fromJson(const {}).broadcastRelayEnabled, isFalse);
    expect(
      UserSettings.fromJson(const {'broadcast_relay_enabled': true})
          .broadcastRelayEnabled,
      isTrue,
    );
    expect(const InvitePayload(roomName: 'r').recommendedMode, 'tun');
    expect(InvitePayload.fromJson(const {'room_name': 'r'}).recommendedMode, 'tun');
    final richInvite = InvitePayload.fromJson(const {
      'room_name': 'lan-1234',
      'label': '周末开黑',
      'use_public_relays': false,
      'custom_port_forwards': [
        {
          'name': 'RDP',
          'protocol': 'tcp',
          'local_port': 13389,
          'remote_port': 3389,
        },
      ],
    });
    expect(richInvite.displayLabel, '周末开黑');
    expect(richInvite.usePublicRelays, isFalse);
    expect(richInvite.customPortForwards.length, 1);
    expect(richInvite.customPortForwards.single.localPort, 13389);

    final autoStart = AutoStartStatus.fromJson(const {
      'supported': true,
      'enabled': true,
      'mode': 'task_scheduler',
      'headless': true,
      'path_mismatch': false,
      'needs_elevation_for_tun': false,
    });
    expect(autoStart.supported, isTrue);
    expect(autoStart.isTaskScheduler, isTrue);
    expect(autoStart.headless, isTrue);

    final svc = WindowsServiceStatus.fromJson(const {
      'supported': true,
      'installed': true,
      'running': true,
      'active_in_this_core': true,
      'run_mode': 'service',
      'installed_version': '0.9.1',
      'version_mismatch': false,
    });
    expect(svc.isServiceActive, isTrue);
    expect(svc.runMode, 'service');

    final pinnedRoom = RoomProfile.fromJson(const {
      'id': 'r1',
      'label': 'Home',
      'room_name': 'home-lan',
      'local_virtual_ip': '10.144.144.10',
      'proxy_networks': [
        {'cidr': '192.168.1.0/24', 'mapped_cidr': '10.200.1.0/24'},
        {'cidr': '192.168.2.50/32', 'mapped_cidr': '10.200.2.50/32'},
      ],
      'accept_routes': ['10.200.2.0/24', '10.200.3.10/32'],
      'allow_wol_relay': true,
      'wol_whitelist_only': true,
      'wol_devices': [
        {
          'id': 'w1',
          'name': '书房主机',
          'mac': 'AA:BB:CC:DD:EE:FF',
          'relay_ip': '10.144.144.1',
        },
      ],
    });
    expect(pinnedRoom.localVirtualIp, '10.144.144.10');
    expect(pinnedRoom.proxyNetworks.first.cidr, '192.168.1.0/24');
    expect(pinnedRoom.proxyNetworks.first.mappedCidr, '10.200.1.0/24');
    expect(pinnedRoom.proxyNetworks.last.cidr, '192.168.2.50/32');
    expect(pinnedRoom.acceptRoutes, ['10.200.2.0/24', '10.200.3.10/32']);
    expect(pinnedRoom.allowWolRelay, isTrue);
    expect(pinnedRoom.wolWhitelistOnly, isTrue);
    expect(pinnedRoom.wolDevices.single.mac, 'AA:BB:CC:DD:EE:FF');

    final proSettings = UserSettings.fromJson(const {
      'pro_mode': true,
      'enable_quic_proxy': true,
      'latency_first': true,
      'use_smoltcp': true,
      'listen_port': 11010,
    });
    expect(proSettings.proMode, isTrue);
    expect(proSettings.enableQuicProxy, isTrue);
    expect(proSettings.latencyFirst, isTrue);
    expect(proSettings.useSmoltcp, isTrue);
    expect(proSettings.listenPort, 11010);
    expect(proSettings.copyWith(clearListenPort: true).listenPort, isNull);
    expect(UserSettings.fromJson(const {}).proMode, isFalse);

    final liveSession = ActiveSessionInfo.fromJson(const {
      'status': 'connected',
      'proxy_networks': [
        {'cidr': '192.168.1.0/24'},
      ],
      'accept_routes': ['10.200.1.0/24'],
      'allow_wol_relay': true,
      'discovered_routes': [
        {
          'cidr': '10.200.2.50/32',
          'peer_hostname': 'Router',
          'peer_ip': '10.144.144.1',
          'conflicts_local': false,
          'accepted': false,
        },
      ],
    });
    expect(liveSession.proxyNetworks.single.cidr, '192.168.1.0/24');
    expect(liveSession.acceptRoutes, ['10.200.1.0/24']);
    expect(liveSession.allowWolRelay, isTrue);
    expect(liveSession.discoveredRoutes.single.isSingleHost, isTrue);
    expect(liveSession.discoveredRoutes.single.displayTarget, '10.200.2.50');

    final pf = PortForwardRule.fromJson(const {
      'id': 'p1',
      'name': 'NAS',
      'protocol': 'tcp',
      'local_port': 15000,
      'remote_port': 5000,
      'remote_ip': '10.144.144.20',
    });
    expect(pf.remoteIp, '10.144.144.20');

    final pingRep = ContinuousPingReport.fromJson(const {
      'target_ip': '10.144.144.1',
      'method': 'ICMP Ping',
      'samples_ms': [12.3, 14.1, null],
      'sent': 3,
      'received': 2,
      'loss_pct': 33.3,
      'avg_ms': 13.2,
      'jitter_ms': 1.8,
      'route_type': 'p2p',
      'tunnel_proto': 'udp',
    });
    expect(pingRep.samplesMs.length, 3);
    expect(pingRep.jitterMs, 1.8);

    final br = BroadcastRelayStatus.fromJson(const {
      'enabled': true,
      'ports': [4445, 19132],
      'bound_ports': [4445],
      'failed_ports': [19132],
      'forwarded_packets': 7,
      'last_activity': 'ok',
      'detected_games': [
        {
          'game': 'Minecraft Java',
          'motd': 'Survival World',
          'host_ip': '10.144.144.1',
          'remote_port': 54321,
          'local_proxy_port': 49812,
          'is_local': false,
        },
      ],
    });
    expect(br.boundPorts, [4445]);
    expect(br.failedPorts, [19132]);
    expect(br.detectedGames.length, 1);
    expect(br.detectedGames.single.remotePort, 54321);
    expect(br.detectedGames.single.localProxyPort, 49812);

    final snap = AppSnapshot.fromJson(const {
      'core_version': '0.6.0',
      'update_info': {
        'current_version': '0.6.0',
        'latest_version': '0.7.0',
        'has_update': true,
        'release_notes': 'New features',
        'download_url': 'https://github.com/x1BF52/LanLink/releases/download/v0.7.0/LanLink.exe',
        'release_url': 'https://github.com/x1BF52/LanLink/releases/tag/v0.7.0',
        'checked_via': 'gh-proxy.com',
      },
    });
    expect(snap.updateInfo?.hasUpdate, isTrue);
    expect(snap.updateInfo?.latestVersion, '0.7.0');
    expect(snap.updateInfo?.checkedVia, 'gh-proxy.com');
  });

  test('Diagnostic log sanitization masks secrets/public IPs while preserving virtual LAN', () {
    const raw =
        '2026-12-05T21:21:25+08:00 19:14:02 easytier::peers::foreign_network_client :: '
        'Peer 114.222.88.99 -> 10.144.144.1 (FlClash 198.18.0.1, LAN 192.168.1.5) '
        'relay tcp://my-private-vps.example.com:11010 local tcp://127.0.0.1:15888 '
        'IPv6 240e:3b4:1234::88 bracket [240e:3b4:1234::99]:11010 ula fd12:3456:789a::1 '
        'loop ::1 linklocal fe80::1 '
        'path C:\\Users\\Alice\\AppData\\Local\\LanLink '
        'invite lanlink://v1/eyJyb29tIjoidGVzdCJ9 room=MySecretRoom pass=SuperPass123';
    final clean = AppController.sanitizeDiagnosticText(
      raw,
      sensitiveLiterals: const ['MySecretRoom', 'SuperPass123'],
    );
    expect(clean, contains('2026-12-05T21:21:25+08:00'));
    expect(clean, contains('19:14:02'));
    expect(clean, contains('easytier::peers::foreign_network_client'));
    expect(clean, contains(' :: '));
    expect(clean, contains('::1'));
    expect(clean, contains('fe80::1'));
    expect(clean, isNot(contains('114.222.88.99')));
    expect(clean, contains('114.222.*.*'));
    expect(clean, contains('10.144.144.1'));
    expect(clean, contains('198.18.0.1'));
    expect(clean, contains('192.168.1.5'));
    expect(clean, isNot(contains('my-private-vps.example.com')));
    expect(clean, contains('tcp://[REDACTED_HOST]:11010'));
    expect(clean, contains('tcp://127.0.0.1:15888'));
    expect(clean, isNot(contains('240e:3b4:1234::88')));
    expect(clean, isNot(contains('240e:3b4:1234::99')));
    expect(clean, isNot(contains('fd12:3456:789a::1')));
    expect(clean, contains('[IPv6]'));
    expect(clean, isNot(contains('Alice')));
    expect(clean, contains('C:\\Users\\***\\AppData'));
    expect(clean, contains('lanlink://[REDACTED]'));
    expect(clean, isNot(contains('MySecretRoom')));
    expect(clean, isNot(contains('SuperPass123')));

    final entry = LogEntry.fromJson(const {
      'id': 7,
      'timestamp': '2026-12-05T10:00:00Z',
      'level': 'warn',
      'source': 'easytier',
      'message': 'peer timeout',
      'repeat_count': 12,
    });
    expect(entry.repeatCount, 12);

    final controller = AppController(
      initialSnapshot: AppSnapshot(
        coreVersion: '0.9.1',
        session: const ActiveSessionInfo(
          status: 'error',
          roomName: 'MySecretRoom',
          virtualIp: '10.144.144.1',
          errorMessage: 'connect 114.222.88.99 failed',
        ),
        recentLogs: [entry],
      ),
      initialCoreConnected: false,
    );
    controller.addLocalClientLog('error', 'core stderr at C:\\Users\\Alice\\bin');
    final report = controller.buildSanitizedDiagnosticLog();
    expect(report, contains('关键错误与警告 (2 条)'));
    expect(report, contains('(×12)'));
    expect(report, isNot(contains('MySecretRoom')));
    expect(report, isNot(contains('114.222.88.99')));
    expect(report, isNot(contains('Alice')));
  });

  test('BackupExportResult and BackupImportResult parse cleanly', () {
    final bakExp = BackupExportResult.fromJson(const {
      'format': 'lanlink-backup-v1',
      'filename': 'LanLink-backup-20261208.llbak',
      'blob': 'LLBAK1:abcdef',
      'rooms_count': 2,
      'custom_relays_count': 1,
      'port_forwards_count': 3,
    });
    expect(bakExp.blob, 'LLBAK1:abcdef');
    expect(bakExp.roomsCount, 2);
    expect(bakExp.customRelaysCount, 1);
    expect(bakExp.portForwardsCount, 3);

    final bakImp = BackupImportResult.fromJson(const {
      'mode': 'merge',
      'imported_rooms': 2,
      'skipped_rooms': 1,
      'imported_relays': 1,
      'imported_forwards': 3,
      'settings_applied': true,
    });
    expect(bakImp.mode, 'merge');
    expect(bakImp.importedRooms, 2);
    expect(bakImp.skippedRooms, 1);
    expect(bakImp.settingsApplied, isTrue);

    final sess = ActiveSessionInfo.fromJson(const {
      'status': 'connected',
      'force_relay': true,
      'force_relay_reason': 'UDP 直连高丢包自动回退',
    });
    expect(sess.forceRelay, isTrue);
    expect(sess.forceRelayReason, 'UDP 直连高丢包自动回退');

    final diag = DiagnosticReport.fromJson(const {
      'router_fake_ip_detected': true,
      'proxy_tun_detected': false,
    });
    expect(diag.routerFakeIpDetected, isTrue);
    expect(diag.proxyTunDetected, isFalse);
  });

  test('LanLinkCrypto SHA-256 & HMAC-SHA256 match RFC 6234 / RFC 4231 vectors', () {
    String shaHex(String s) => LanLinkCrypto.sha256Bytes(
          Uint8List.fromList(utf8.encode(s)),
        ).map((b) => b.toRadixString(16).padLeft(2, '0')).join();

    // RFC 6234 / FIPS 180-4 empty, short, and 55/56/64-byte padding boundary vectors
    expect(
      shaHex(''),
      'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
    );
    expect(
      shaHex('abc'),
      'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
    );
    expect(
      shaHex('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq'),
      '248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1',
    );

    expect(
      LanLinkCrypto.hmacSha256Hex('Jefe', 'what do ya want for nothing?'),
      '5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843',
    );
    expect(LanLinkCrypto.constantTimeEquals('abcd', 'abcd'), isTrue);
    expect(LanLinkCrypto.constantTimeEquals('abcd', 'abce'), isFalse);
    expect(LanLinkCrypto.constantTimeEquals('abcd', 'abc'), isFalse);
  });

  test('CoreClient.verifyCoreIdentityProof and quoteWindowsArg edge cases', () {
    const token = '0123456789abcdef0123456789abcdef';
    const bootNonce = 'boot-nonce-42';
    const challenge = 'fedcba9876543210fedcba9876543210';
    final proof = LanLinkCrypto.hmacSha256Hex(
      token,
      'LanLink-Core-Identity-v1\n$bootNonce\n$challenge',
    );
    final validInfo = CoreHealthInfo(
      version: CoreClient.expectedCoreVersion,
      isElevatedAdmin: false,
      bootNonce: bootNonce,
      challenge: challenge,
      authProof: proof.toUpperCase(),
    );
    expect(CoreClient.verifyCoreIdentityProof(validInfo, token), isTrue);
    expect(
      CoreClient.verifyCoreIdentityProof(validInfo, 'ffffffffffffffffffffffffffffffff'),
      isFalse,
    );
    expect(
      CoreClient.verifyCoreIdentityProof(
        CoreHealthInfo(
          version: CoreClient.expectedCoreVersion,
          isElevatedAdmin: false,
          bootNonce: '',
          challenge: challenge,
          authProof: proof,
        ),
        token,
      ),
      isFalse,
    );

    expect(CoreClient.quoteWindowsArg(''), '""');
    expect(CoreClient.quoteWindowsArg('plain'), 'plain');
    expect(CoreClient.quoteWindowsArg('C:\\Program Files\\LanLink\\'),
        '"C:\\Program Files\\LanLink\\\\"');
    expect(CoreClient.quoteWindowsArg('a"b'), '"a\\"b"');
  });

  test('AppController offline settings diff preserves untouched server fields', () {
    const baseline = UserSettings(nickname: 'Old', listenPort: 11010);
    const server = UserSettings(nickname: 'ServerNick', proMode: true, listenPort: 11010);
    const edited = UserSettings(nickname: 'Old');
    final merged = AppController.mergeOfflineSettingsDiffForTest(
      server,
      baseline,
      edited,
    );
    expect(merged.nickname, 'ServerNick');
    expect(merged.proMode, isTrue);
    expect(merged.listenPort, isNull);
  });
}
