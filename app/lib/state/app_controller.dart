import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../l10n/strings.dart';
import '../models/app_models.dart';
import '../services/core_client.dart';

/// Central reactive state controller syncing with `lanlink-core` over WebSocket.
class AppController extends ChangeNotifier {
  AppController({CoreClient? client}) : _client = client ?? CoreClient();

  final CoreClient _client;

  AppSnapshot _snapshot = const AppSnapshot();
  List<GamePreset> _presets = const [];
  List<LogEntry> _logs = const [];

  bool _coreConnected = false;
  bool _busy = false;
  String? _connectionBannerError;
  Timer? _reconnectTimer;
  StreamSubscription<dynamic>? _wsSub;
  bool _disposed = false;

  AppSnapshot get snapshot => _snapshot;
  List<GamePreset> get presets => _presets;
  List<LogEntry> get logs => _logs;
  bool get coreConnected => _coreConnected;
  bool get busy => _busy;
  String? get connectionBannerError => _connectionBannerError;
  UserSettings get settings => _snapshot.settings;
  RoomProfile? get activeRoom => _snapshot.activeRoom;
  S get strings => S(_snapshot.settings.language);

  Future<void> init() async {
    _busy = true;
    notifyListeners();

    final ok = await _client.ensureDaemonRunning();
    if (ok) {
      await _syncInitialData();
      _connectWsLoop();
    } else {
      _coreConnected = false;
      _connectionBannerError =
          '未连接到本地引擎 (127.0.0.1:17890)。请确认 lanlink-core.exe 在程序目录中，或点击重试。';
      _scheduleReconnect();
    }

    _busy = false;
    notifyListeners();
  }

  Future<void> retryConnect() async {
    _reconnectTimer?.cancel();
    await init();
  }

  Future<void> shutdownCleanly() async {
    _disposed = true;
    _reconnectTimer?.cancel();
    await _wsSub?.cancel();
    await _client.shutdownDaemonCleanly();
  }

  Future<bool> elevateAndRestartWindows() => _client.elevateAndRestartWindows();

  Future<void> _syncInitialData() async {
    try {
      final snap = await _client.fetchSnapshot();
      final presetList = await _client.fetchGamePresets();
      _snapshot = snap;
      _logs = snap.recentLogs;
      _presets = presetList;
      _coreConnected = true;
      _connectionBannerError = null;
      notifyListeners();
    } catch (e) {
      _coreConnected = false;
      _connectionBannerError = '连接核心引擎失败: $e';
      notifyListeners();
    }
  }

  void _connectWsLoop() async {
    if (_disposed) return;
    try {
      final WebSocket ws = await _client.connectWebSocket();
      _coreConnected = true;
      _connectionBannerError = null;
      notifyListeners();

      await _wsSub?.cancel();
      _wsSub = ws.listen(
        (dynamic raw) {
          if (raw is! String) return;
          try {
            final msg = jsonDecode(raw) as Map<String, dynamic>;
            final type = msg['type'] as String?;
            if (type == 'snapshot' && msg['data'] is Map<String, dynamic>) {
              final snap =
                  AppSnapshot.fromJson(msg['data'] as Map<String, dynamic>);
              _snapshot = snap;
              _logs = snap.recentLogs;
              notifyListeners();
            } else if (type == 'log' && msg['entry'] is Map<String, dynamic>) {
              final entry =
                  LogEntry.fromJson(msg['entry'] as Map<String, dynamic>);
              _logs = [..._logs, entry];
              if (_logs.length > 200) {
                _logs = _logs.sublist(_logs.length - 200);
              }
              notifyListeners();
            }
          } catch (_) {}
        },
        onError: (_) => _onWsClosed(),
        onDone: _onWsClosed,
      );
    } catch (_) {
      _onWsClosed();
    }
  }

  void _onWsClosed() {
    if (_disposed) return;
    _coreConnected = false;
    notifyListeners();
    _scheduleReconnect();
  }

  void _scheduleReconnect() {
    if (_disposed) return;
    _reconnectTimer?.cancel();
    _reconnectTimer = Timer(const Duration(seconds: 3), () async {
      if (_disposed) return;
      if (await _client.checkHealth()) {
        await _syncInitialData();
        _connectWsLoop();
      } else {
        _scheduleReconnect();
      }
    });
  }

  // ==================== Primary FAB Toggle ====================

  Future<void> toggleConnection() async {
    if (_snapshot.session.isActive) {
      await stopSession();
    } else {
      await startActiveRoom();
    }
  }

  Future<void> startActiveRoom({String? roomId}) async {
    _busy = true;
    notifyListeners();
    try {
      await _client.startActiveRoom(roomId: roomId);
    } finally {
      _busy = false;
      notifyListeners();
    }
  }

  Future<void> stopSession() async {
    _busy = true;
    notifyListeners();
    try {
      await _client.stopSession();
    } finally {
      _busy = false;
      notifyListeners();
    }
  }

  // ==================== Rooms (FlClash Profiles) ====================

  Future<RoomProfile> createQuickRoom({String? label, String? mode}) =>
      _client.createQuickRoom(
        label: label,
        mode: mode ??
            (_snapshot.diagnostics.isElevatedAdmin ? 'tun' : 'no_tun'),
      );

  Future<RoomProfile> saveRoom({
    String? id,
    required String label,
    required String role,
    required String mode,
    required String roomName,
    required String roomSecret,
    required List<String> peerUris,
    required bool usePublicRelays,
    required bool civ6Addon,
  }) {
    if (id != null && id.isNotEmpty) {
      return _client.updateRoom(
        id: id,
        label: label,
        role: role,
        mode: mode,
        roomName: roomName,
        roomSecret: roomSecret,
        peerUris: peerUris,
        usePublicRelays: usePublicRelays,
        civ6Addon: civ6Addon,
      );
    }
    return _client.createRoom(
      label: label,
      role: role,
      mode: mode,
      roomName: roomName,
      roomSecret: roomSecret,
      peerUris: peerUris,
      usePublicRelays: usePublicRelays,
      civ6Addon: civ6Addon,
    );
  }

  Future<void> selectRoom(String id) => _client.selectRoom(id);

  Future<void> deleteRoom(String id) => _client.deleteRoom(id);

  Future<String> generateInvite({
    required bool includeSecret,
    required bool includeRelays,
  }) =>
      _client.generateInvite(
        includeSecret: includeSecret,
        includeRelays: includeRelays,
      );

  Future<InvitePayload> parseInvite(String code) => _client.parseInvite(code);

  Future<RoomProfile> importInviteAsRoom(
    InvitePayload payload, {
    required String secretOverride,
    bool autoConnect = false,
  }) async {
    final secret = (payload.roomSecret?.isNotEmpty ?? false)
        ? payload.roomSecret!
        : secretOverride;
    final room = await _client.createRoom(
      label: '加入 · ${payload.roomName}',
      role: 'client',
      mode: payload.recommendedMode,
      roomName: payload.roomName,
      roomSecret: secret,
      peerUris: payload.peerUris,
      usePublicRelays: payload.peerUris.isEmpty,
      civ6Addon: payload.civ6AddonSuggested,
    );
    if (autoConnect) {
      await startActiveRoom(roomId: room.id);
    }
    return room;
  }

  // ==================== Relays ====================

  Future<void> addRelay({
    required String name,
    required String uri,
    String notes = '',
  }) =>
      _client.addRelay(name: name, uri: uri, notes: notes);

  Future<void> removeRelay(String id) => _client.removeRelay(id);

  Future<RelayNode> pingRelay(String id) => _client.pingRelay(id);

  Future<void> pingAllRelays() => _client.pingAllRelays();

  Future<void> syncPublicRelays() => _client.syncPublicRelays();

  // ==================== Games & Add-ons ====================

  Future<void> addPortForward({
    required String name,
    required String protocol,
    required int localPort,
    required int remotePort,
    String? presetId,
  }) =>
      _client.addPortForward(
        name: name,
        protocol: protocol,
        localPort: localPort,
        remotePort: remotePort,
        presetId: presetId,
      );

  Future<void> applyGamePreset(GamePreset preset) async {
    for (final p in preset.ports) {
      final exists = _snapshot.portForwards.any(
        (r) => r.remotePort == p.port && r.protocol == p.protocol,
      );
      if (!exists) {
        await _client.addPortForward(
          name: '${preset.nameZh} (${p.label})',
          protocol: p.protocol,
          localPort: p.port,
          remotePort: p.port,
          presetId: preset.id,
        );
      }
    }
    if (preset.broadcastPort != null && !_snapshot.broadcastRelay.enabled) {
      final ports = {..._snapshot.broadcastRelay.ports, preset.broadcastPort!}
          .toList();
      await _client.toggleBroadcastRelay(enable: true, ports: ports);
    }
  }

  Future<void> removePortForward(String id) => _client.removePortForward(id);

  Future<void> toggleBroadcastRelay(bool enable, {List<int>? ports}) =>
      _client.toggleBroadcastRelay(enable: enable, ports: ports);

  Future<void> toggleCiv6Addon(bool enable, {String? targetHostIp}) =>
      _client.toggleCiv6Addon(enable: enable, targetHostIp: targetHostIp);

  Future<String> probeCiv6({String? targetHostIp}) =>
      _client.probeCiv6(targetHostIp: targetHostIp);

  Future<void> runDiagnostics() async {
    _busy = true;
    notifyListeners();
    try {
      await _client.runDiagnostics();
    } finally {
      _busy = false;
      notifyListeners();
    }
  }

  Future<void> toggleQuickBrightness(bool currentlyDark) async {
    final nextMode = currentlyDark ? 'light' : 'dark';
    await updateSettings(settings.copyWith(themeMode: nextMode));
  }

  Future<void> updateSettings(UserSettings next) async {
    _snapshot = AppSnapshot(
      coreVersion: _snapshot.coreVersion,
      session: _snapshot.session,
      peers: _snapshot.peers,
      relays: _snapshot.relays,
      rooms: _snapshot.rooms,
      activeRoomId: _snapshot.activeRoomId,
      portForwards: _snapshot.portForwards,
      broadcastRelay: _snapshot.broadcastRelay,
      civ6: _snapshot.civ6,
      diagnostics: _snapshot.diagnostics,
      settings: next,
      recentLogs: _logs,
    );
    notifyListeners();
    if (_coreConnected) {
      await _client.updateSettings(next);
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _reconnectTimer?.cancel();
    _wsSub?.cancel();
    _client.dispose();
    super.dispose();
  }
}
