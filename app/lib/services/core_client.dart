import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../models/app_models.dart';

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

  /// Check if `lanlink-core` is already listening on localhost.
  Future<bool> checkHealth() async {
    try {
      final req = await _http.getUrl(Uri.parse('$baseUrl/api/v1/health'));
      final resp = await req.close().timeout(const Duration(seconds: 2));
      await resp.drain<void>();
      return resp.statusCode == 200;
    } catch (_) {
      return false;
    }
  }

  /// Auto-launch the bundled `lanlink-core.exe` (or `lanlink-core`) if not already running.
  Future<bool> ensureDaemonRunning() async {
    if (await checkHealth()) {
      return true;
    }
    final exePath = _findCoreExecutable();
    if (exePath == null) {
      return false;
    }
    try {
      _daemonProcess = await Process.start(
        exePath,
        ['--port', '$port'],
        runInShell: false,
      );
      // Wait up to 4 seconds for HTTP server to come up
      for (var i = 0; i < 20; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 200));
        if (await checkHealth()) {
          return true;
        }
      }
    } catch (_) {
      return false;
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
      '${Directory.current.path}${sep}..${sep}core${sep}target${sep}release$sep$name',
      '${Directory.current.path}${sep}..${sep}core${sep}target${sep}debug$sep$name',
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

  void dispose() {
    closeWebSocket();
    _daemonProcess?.kill();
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
    final resp = await req.close().timeout(const Duration(seconds: 15));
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

  Future<void> startSession({
    required String role,
    required String nickname,
    required String roomName,
    required String roomSecret,
    required String mode,
    required List<String> peerUris,
    required bool enableKcp,
  }) async {
    await _request('POST', '/api/v1/session/start', body: {
      'role': role,
      'nickname': nickname,
      'room_name': roomName,
      'room_secret': roomSecret,
      'mode': mode,
      'peer_uris': peerUris,
      'enable_kcp': enableKcp,
    });
  }

  Future<void> stopSession() async {
    await _request('POST', '/api/v1/session/stop');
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
