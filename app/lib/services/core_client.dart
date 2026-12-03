import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../models/app_models.dart';
import '../utils/win_titlebar.dart';

class CoreApiException implements Exception {
  CoreApiException(this.message);
  final String message;

  @override
  String toString() => message;
}

/// Manages the bundled `lanlink-core` daemon process and communicates over localhost REST + WebSocket.
class CoreClient {
  CoreClient({this.host = '127.0.0.1', this.port = 17890});

  final String host;
  final int port;

  final HttpClient _http = HttpClient()
    ..connectionTimeout = const Duration(seconds: 5);

  Process? _daemonProcess;
  WebSocket? _ws;

  String get baseUrl => 'http://$host:$port';
  String get wsUrl => 'ws://$host:$port/api/v1/ws';

  static const String expectedCoreVersion = '0.2.2';

  /// Check if `lanlink-core` is already listening on localhost, returning its version if healthy.
  Future<String?> fetchHealthVersion() async {
    try {
      final req = await _http.getUrl(Uri.parse('$baseUrl/api/v1/health'));
      final resp = await req.close().timeout(const Duration(seconds: 2));
      final raw = await utf8.decodeStream(resp);
      if (resp.statusCode != 200) return null;
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        return (decoded['version'] as String?) ?? '';
      }
      return '';
    } catch (_) {
      return null;
    }
  }

  /// Check if `lanlink-core` is already listening on localhost.
  Future<bool> checkHealth() async => (await fetchHealthVersion()) != null;

  String? _resolveDataDir() {
    if (Platform.isWindows) {
      final localAppData = Platform.environment['LOCALAPPDATA'];
      if (localAppData != null && localAppData.isNotEmpty) {
        return '$localAppData\\LanLink';
      }
    }
    return null;
  }

  List<String> _buildCoreArgs(String coreExePath) {
    final sep = Platform.pathSeparator;
    final coreDir = File(coreExePath).parent.path;
    final binDir = '$coreDir${sep}bin';
    final dataDir = _resolveDataDir();
    return <String>[
      '--port',
      '$port',
      '--parent-pid',
      '$pid',
      if (dataDir != null) ...['--data-dir', dataDir],
      if (Directory(binDir).existsSync()) ...['--easytier-dir', binDir],
    ];
  }

  /// Auto-launch the bundled `lanlink-core.exe` (or `lanlink-core`) with `--parent-pid`
  /// so the daemon automatically stops and frees all file handles when the GUI exits.
  /// If an outdated daemon version is occupying the port, automatically shut it down first.
  Future<bool> ensureDaemonRunning() async {
    final runningVer = await fetchHealthVersion();
    if (runningVer != null) {
      if (runningVer == expectedCoreVersion) {
        return true;
      }
      await shutdownDaemonCleanly();
      await _waitUntilDown();
    }
    final exePath = _findCoreExecutable();
    if (exePath == null) {
      return await checkHealth();
    }
    try {
      _daemonProcess = await Process.start(
        exePath,
        _buildCoreArgs(exePath),
        workingDirectory: File(exePath).parent.path,
        runInShell: false,
      );
      return await _waitUntilHealthy();
    } catch (_) {
      return false;
    }
  }

  /// FlClash-style in-place core elevation on Windows:
  /// Keeps the Flutter window open while restarting ONLY `lanlink-core.exe` with UAC ("runas").
  /// Bound to `--parent-pid`, so closing the window still cleans up everything with zero file locks!
  Future<bool> elevateCoreInPlaceWindows() async {
    if (!Platform.isWindows) return false;
    final exePath = _findCoreExecutable();
    if (exePath == null) {
      throw CoreApiException('未找到核心程序 lanlink-core.exe，无法提权');
    }

    final coreDir = File(exePath).parent.path;
    final args = _buildCoreArgs(exePath);
    final quotedArgs = args.map((a) {
      if (a.contains(' ') || a.contains('"')) {
        return '"${a.replaceAll('"', '\\"')}"';
      }
      return a;
    }).join(' ');

    await shutdownDaemonCleanly();
    await _waitUntilDown();

    final launched = launchElevatedProcessWindows(
      executablePath: exePath,
      arguments: quotedArgs,
      workingDirectory: coreDir,
    );

    if (!launched) {
      // User cancelled UAC prompt -> seamlessly restore normal non-admin core!
      await ensureDaemonRunning();
      return false;
    }

    final healthy = await _waitUntilHealthy(maxAttempts: 35);
    if (!healthy) {
      await ensureDaemonRunning();
      return false;
    }
    return true;
  }

  Future<void> _waitUntilDown() async {
    for (var i = 0; i < 12; i++) {
      if (!await checkHealth()) return;
      await Future<void>.delayed(const Duration(milliseconds: 180));
    }
  }

  Future<bool> _waitUntilHealthy({int maxAttempts = 25}) async {
    for (var i = 0; i < maxAttempts; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 200));
      if (await checkHealth()) {
        return true;
      }
    }
    return false;
  }

  String? _findCoreExecutable() {
    final name = Platform.isWindows ? 'lanlink-core.exe' : 'lanlink-core';
    final appDir = File(Platform.resolvedExecutable).parent.path;
    final sep = Platform.pathSeparator;
    final candidates = <String>[
      '$appDir$sep$name',
      '$appDir${sep}bin$sep$name',
      '${Directory.current.path}${sep}bin$sep$name',
      '${Directory.current.path}${sep}core${sep}target${sep}release$sep$name',
      '${Directory.current.path}${sep}core${sep}target${sep}debug$sep$name',
      '${Directory.current.path}$sep..${sep}core${sep}target${sep}release$sep$name',
      '${Directory.current.path}$sep..${sep}core${sep}target${sep}debug$sep$name',
    ];
    for (final path in candidates) {
      if (File(path).existsSync()) {
        return path;
      }
    }
    return null;
  }

  Future<WebSocket> connectWebSocket() async {
    await closeWebSocket();
    final ws = await WebSocket.connect(wsUrl);
    _ws = ws;
    return ws;
  }

  Future<void> closeWebSocket() async {
    try {
      await _ws?.close();
    } catch (_) {}
    _ws = null;
  }

  /// Ask `lanlink-core` to stop EasyTier and exit cleanly before GUI closes.
  Future<void> shutdownDaemonCleanly() async {
    try {
      final req = await _http
          .postUrl(Uri.parse('$baseUrl/api/v1/shutdown'))
          .timeout(const Duration(milliseconds: 600));
      final resp = await req.close().timeout(const Duration(milliseconds: 800));
      await resp.drain<void>();
    } catch (_) {}
    await closeWebSocket();
    try {
      _daemonProcess?.kill();
    } catch (_) {}
    _daemonProcess = null;
  }

  void dispose() {
    closeWebSocket();
    try {
      _daemonProcess?.kill();
    } catch (_) {}
    _daemonProcess = null;
    _http.close(force: true);
  }

  Future<dynamic> _request(
    String method,
    String path, {
    Map<String, dynamic>? body,
  }) async {
    final uri = Uri.parse('$baseUrl$path');
    final HttpClientRequest req;
    switch (method) {
      case 'GET':
        req = await _http.getUrl(uri);
        break;
      case 'POST':
        req = await _http.postUrl(uri);
        break;
      case 'PUT':
        req = await _http.putUrl(uri);
        break;
      case 'DELETE':
        req = await _http.deleteUrl(uri);
        break;
      default:
        throw CoreApiException('Unsupported HTTP method: $method');
    }

    req.headers.contentType = ContentType.json;
    if (body != null) {
      req.write(jsonEncode(body));
    }
    final resp = await req.close().timeout(const Duration(seconds: 20));
    final raw = await utf8.decodeStream(resp);
    final decoded = raw.isEmpty ? <String, dynamic>{} : jsonDecode(raw);

    if (resp.statusCode >= 400) {
      if (decoded is Map<String, dynamic> && decoded['error'] != null) {
        throw CoreApiException(decoded['error'].toString());
      }
      throw CoreApiException('HTTP ${resp.statusCode}: $raw');
    }
    return decoded;
  }

  Future<AppSnapshot> fetchSnapshot() async {
    final data = await _request('GET', '/api/v1/snapshot');
    return AppSnapshot.fromJson(data as Map<String, dynamic>);
  }

  Future<List<GamePreset>> fetchGamePresets() async {
    final data = await _request('GET', '/api/v1/games/presets');
    return (data as List)
        .whereType<Map<String, dynamic>>()
        .map(GamePreset.fromJson)
        .toList();
  }

  // ==================== Rooms ====================

  Future<RoomProfile> createQuickRoom({String? label, String? mode}) async {
    final data = await _request('POST', '/api/v1/rooms/quick', body: {
      if (label != null && label.isNotEmpty) 'label': label,
      if (mode != null && mode.isNotEmpty) 'mode': mode,
    }) as Map<String, dynamic>;
    return RoomProfile.fromJson(data);
  }

  Future<RoomProfile> createRoom({
    required String label,
    required String role,
    required String mode,
    required String roomName,
    required String roomSecret,
    required List<String> peerUris,
    required bool usePublicRelays,
    required bool civ6Addon,
  }) async {
    final data = await _request('POST', '/api/v1/rooms', body: {
      'label': label,
      'role': role,
      'mode': mode,
      'room_name': roomName,
      'room_secret': roomSecret,
      'peer_uris': peerUris,
      'use_public_relays': usePublicRelays,
      'civ6_addon': civ6Addon,
    }) as Map<String, dynamic>;
    return RoomProfile.fromJson(data);
  }

  Future<RoomProfile> updateRoom({
    required String id,
    required String label,
    required String role,
    required String mode,
    required String roomName,
    required String roomSecret,
    required List<String> peerUris,
    required bool usePublicRelays,
    required bool civ6Addon,
  }) async {
    final data = await _request('PUT', '/api/v1/rooms/$id', body: {
      'label': label,
      'role': role,
      'mode': mode,
      'room_name': roomName,
      'room_secret': roomSecret,
      'peer_uris': peerUris,
      'use_public_relays': usePublicRelays,
      'civ6_addon': civ6Addon,
    }) as Map<String, dynamic>;
    return RoomProfile.fromJson(data);
  }

  Future<void> deleteRoom(String id) async {
    await _request('DELETE', '/api/v1/rooms/$id');
  }

  Future<void> selectRoom(String id) async {
    await _request('POST', '/api/v1/rooms/$id/select');
  }

  Future<void> startActiveRoom({String? roomId}) async {
    await _request('POST', '/api/v1/rooms/start-active', body: {
      if (roomId != null) 'room_id': roomId,
    });
  }

  // ==================== Session ====================

  Future<void> stopSession() async {
    await _request('POST', '/api/v1/session/stop');
  }

  /// Switch active room mode (`tun` / `no_tun`), auto-restarting EasyTier if currently connected.
  Future<bool> switchNetworkMode(String mode) async {
    final data = await _request('POST', '/api/v1/session/mode', body: {
      'mode': mode,
    }) as Map<String, dynamic>;
    return (data['restarted'] as bool?) ?? false;
  }

  Future<String> generateInvite({
    required bool includeSecret,
    required bool includeRelays,
  }) async {
    final data = await _request('POST', '/api/v1/invite/generate', body: {
      'include_secret': includeSecret,
      'include_relays': includeRelays,
    }) as Map<String, dynamic>;
    return (data['invite_code'] as String?) ?? '';
  }

  Future<InvitePayload> parseInvite(String code) async {
    final data = await _request('POST', '/api/v1/invite/parse', body: {
      'invite_code': code,
    }) as Map<String, dynamic>;
    return InvitePayload.fromJson(data);
  }

  // ==================== Relays ====================

  Future<void> addRelay({
    required String name,
    required String uri,
    String notes = '',
  }) async {
    await _request('POST', '/api/v1/relays', body: {
      'name': name,
      'uri': uri,
      'notes': notes,
    });
  }

  Future<void> removeRelay(String id) async {
    await _request('DELETE', '/api/v1/relays/$id');
  }

  Future<RelayNode> pingRelay(String id) async {
    final data = await _request('POST', '/api/v1/relays/$id/ping')
        as Map<String, dynamic>;
    return RelayNode.fromJson(data);
  }

  Future<void> pingAllRelays() async {
    await _request('POST', '/api/v1/relays/ping-all');
  }

  Future<void> syncPublicRelays() async {
    await _request('POST', '/api/v1/relays/sync-public');
  }

  // ==================== Games & Add-ons ====================

  Future<void> toggleGamePreset({
    required String presetId,
    required bool enable,
  }) async {
    await _request('POST', '/api/v1/games/presets/toggle', body: {
      'preset_id': presetId,
      'enable': enable,
    });
  }

  Future<void> addPortForward({
    required String name,
    required String protocol,
    required int localPort,
    required int remotePort,
    String? presetId,
  }) async {
    await _request('POST', '/api/v1/games/forwards', body: {
      'name': name,
      'protocol': protocol,
      'local_port': localPort,
      'remote_port': remotePort,
      'preset_id': presetId,
    });
  }

  Future<void> removePortForward(String id) async {
    await _request('DELETE', '/api/v1/games/forwards/$id');
  }

  Future<void> toggleBroadcastRelay({
    required bool enable,
    List<int>? ports,
  }) async {
    await _request('POST', '/api/v1/games/broadcast/toggle', body: {
      'enable': enable,
      if (ports != null) 'ports': ports,
    });
  }

  Future<void> toggleCiv6Addon({
    required bool enable,
    String? targetHostIp,
  }) async {
    await _request('POST', '/api/v1/adapters/civ6/toggle', body: {
      'enable': enable,
      if (targetHostIp != null && targetHostIp.isNotEmpty)
        'target_host_ip': targetHostIp,
    });
  }

  Future<String> probeCiv6({String? targetHostIp}) async {
    final data = await _request('POST', '/api/v1/adapters/civ6/probe', body: {
      if (targetHostIp != null && targetHostIp.isNotEmpty)
        'target_host_ip': targetHostIp,
    }) as Map<String, dynamic>;
    return (data['message'] as String?) ?? 'OK';
  }

  Future<void> runDiagnostics() async {
    await _request('POST', '/api/v1/diagnostics/run');
  }

  Future<void> updateSettings(UserSettings settings) async {
    await _request('PUT', '/api/v1/settings', body: settings.toJson());
  }
}
