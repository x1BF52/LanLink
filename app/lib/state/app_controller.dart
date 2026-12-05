import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../l10n/strings.dart';
import '../models/app_models.dart';
import '../services/core_client.dart';

/// Central reactive state controller syncing with `lanlink-core` over WebSocket.
class AppController extends ChangeNotifier {
  AppController({
    CoreClient? client,
    AppSnapshot? initialSnapshot,
    List<GamePreset>? initialPresets,
    bool initialCoreConnected = false,
  })  : _client = client ?? CoreClient(),
        _snapshot = initialSnapshot ?? const AppSnapshot(),
        _presets = initialPresets ?? const [],
        _coreConnected = initialCoreConnected;

  final CoreClient _client;

  AppSnapshot _snapshot;
  List<GamePreset> _presets;
  List<LogEntry> _logs = const [];

  bool _coreConnected;
  bool _busy = false;
  bool _checkingUpdate = false;
  bool _applyingUpdate = false;
  String? _connectionBannerError;
  Timer? _reconnectTimer;
  StreamSubscription<dynamic>? _wsSub;
  int _wsGeneration = 0;
  bool _disposed = false;

  /// Tracks invite links copied by THIS user so the auto-clipboard detector
  /// never prompts about your own copied links.
  final Set<String> _selfCopiedInvites = <String>{};
  String? lastSelfGeneratedInvite;

  void markInviteCopied(String code) {
    lastSelfGeneratedInvite = code;
    _selfCopiedInvites.add(code);
    if (_selfCopiedInvites.length > 32) {
      _selfCopiedInvites.remove(_selfCopiedInvites.first);
    }
  }

  bool isSelfCopiedInvite(String code) =>
      code == lastSelfGeneratedInvite || _selfCopiedInvites.contains(code);

  /// Optional UI hook fired when a remote teammate joins or leaves an active room.
  void Function(String message, {required bool isJoin})? onPeerNotification;

  bool _peerBaselineReady = false;
  DateTime? _connectedAtUtc;
  Map<String, String> _knownRemotePeers = const {};

  AppSnapshot get snapshot => _snapshot;
  List<GamePreset> get presets => _presets;
  List<LogEntry> get logs => _logs;
  bool get coreConnected => _coreConnected;
  bool get busy => _busy;
  bool get checkingUpdate => _checkingUpdate;
  bool get applyingUpdate => _applyingUpdate;
  String? get connectionBannerError => _connectionBannerError;
  UserSettings get settings => _snapshot.settings;
  RoomProfile? get activeRoom => _snapshot.activeRoom;
  S get strings => S(_snapshot.settings.language);

  /// Whether the active session (if running) or active room is configured for TUN mode.
  bool get isTunEnabled {
    if (_snapshot.session.isActive) {
      return _snapshot.session.mode == 'tun';
    }
    return (_snapshot.activeRoom?.mode ?? _snapshot.settings.preferredMode) ==
        'tun';
  }

  /// Whether a built-in game preset's linked rules are currently active.
  bool isPresetEnabled(GamePreset preset) {
    if (preset.ports.isEmpty) return false;
    return preset.ports.every(
      (p) => _snapshot.portForwards.any(
        (r) =>
            r.presetId == preset.id &&
            r.remotePort == p.port &&
            r.protocol == p.protocol,
      ),
    );
  }

  /// Whether a nickname still looks like an auto-generated Windows hostname (`DESKTOP-XXX`, etc.).
  static bool isDefaultMachineNickname(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return true;
    final upper = trimmed.toUpperCase();
    return upper == 'PLAYER' ||
        upper.startsWith('DESKTOP-') ||
        upper.startsWith('LAPTOP-') ||
        upper.startsWith('WIN-') ||
        upper.startsWith('PC-');
  }

  /// Gently prompt the user to choose a friendly nickname if it's still an ugly machine hostname.
  bool get shouldPromptNickname =>
      _coreConnected &&
      !settings.nicknameCustomized &&
      isDefaultMachineNickname(settings.nickname);

  /// List of currently active generic game presets.
  List<GamePreset> get activeGenericPresets => _presets
      .where((p) => !p.requiresSpecialAdapter && isPresetEnabled(p))
      .toList();

  Future<void> init() async {
    _busy = true;
    notifyListeners();

    final ok = await _client.ensureDaemonRunning();
    if (ok) {
      await _syncInitialData();
      unawaited(_connectWsLoop());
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
    _wsGeneration++;
    _reconnectTimer?.cancel();
    await _wsSub?.cancel();
    await _client.shutdownDaemonCleanly();
  }

  /// In-place UAC elevation for `lanlink-core.exe` on Windows (GUI stays open, zero flicker).
  Future<bool> elevateCoreInPlaceWindows() async {
    if (!Platform.isWindows) return false;
    _busy = true;
    notifyListeners();
    try {
      _wsGeneration++;
      await _wsSub?.cancel();
      final ok = await _client.elevateCoreInPlaceWindows();
      await _syncInitialData();
      unawaited(_connectWsLoop());
      return ok && _snapshot.diagnostics.isElevatedAdmin;
    } finally {
      _busy = false;
      notifyListeners();
    }
  }

  Future<void> _syncInitialData() async {
    try {
      final snap = await _client.fetchSnapshot();
      final presetList = await _client.fetchGamePresets();
      _applyIncomingSnapshot(snap, allowNotifications: false);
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

  Future<void> _connectWsLoop() async {
    if (_disposed) return;
    final gen = ++_wsGeneration;
    try {
      final WebSocket ws = await _client.connectWebSocket();
      if (_disposed || gen != _wsGeneration) {
        await ws.close();
        return;
      }
      _coreConnected = true;
      _connectionBannerError = null;
      notifyListeners();

      await _wsSub?.cancel();
      _wsSub = ws.listen(
        (dynamic raw) {
          if (raw is! String || _disposed || gen != _wsGeneration) return;
          try {
            final msg = jsonDecode(raw) as Map<String, dynamic>;
            final type = msg['type'] as String?;
            if (type == 'snapshot' && msg['data'] is Map<String, dynamic>) {
              final snap =
                  AppSnapshot.fromJson(msg['data'] as Map<String, dynamic>);
              _applyIncomingSnapshot(snap, allowNotifications: true);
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
        onError: (_) => _onWsClosed(gen),
        onDone: () => _onWsClosed(gen),
      );
    } catch (_) {
      _onWsClosed(gen);
    }
  }

  void _applyIncomingSnapshot(
    AppSnapshot snap, {
    required bool allowNotifications,
  }) {
    final wasConnected = _snapshot.session.isConnected;
    _snapshot = snap;
    _logs = snap.recentLogs;

    if (!snap.session.isConnected) {
      _peerBaselineReady = false;
      _connectedAtUtc = null;
      _knownRemotePeers = const {};
      return;
    }

    final currentRemote = <String, String>{};
    for (final p in snap.playerPeers) {
      if (p.isSelf) continue;
      final key = p.virtualIp.isNotEmpty ? p.virtualIp : p.id;
      currentRemote[key] = p.hostname.isNotEmpty ? p.hostname : key;
    }

    if (!wasConnected || _connectedAtUtc == null) {
      _connectedAtUtc = DateTime.now().toUtc();
      _knownRemotePeers = currentRemote;
      _peerBaselineReady = currentRemote.isNotEmpty;
      return;
    }

    // Brief 3.5s grace window after joining so pre-existing squadmates don't spam join toasts.
    if (!_peerBaselineReady) {
      final elapsed = DateTime.now().toUtc().difference(_connectedAtUtc!);
      if (elapsed < const Duration(milliseconds: 3500)) {
        _knownRemotePeers = currentRemote;
        if (currentRemote.isNotEmpty) {
          _peerBaselineReady = true;
        }
        return;
      }
      _peerBaselineReady = true;
    }

    if (allowNotifications && onPeerNotification != null) {
      final s = strings;
      for (final entry in currentRemote.entries) {
        if (!_knownRemotePeers.containsKey(entry.key)) {
          onPeerNotification!(
            s.t('好友「${entry.value}」已加入房间', '${entry.value} joined the room'),
            isJoin: true,
          );
        }
      }
      for (final entry in _knownRemotePeers.entries) {
        if (!currentRemote.containsKey(entry.key)) {
          onPeerNotification!(
            s.t('好友「${entry.value}」已离开房间', '${entry.value} left the room'),
            isJoin: false,
          );
        }
      }
    }

    _knownRemotePeers = currentRemote;
  }

  void _onWsClosed(int gen) {
    if (_disposed || gen != _wsGeneration) return;
    _coreConnected = false;
    notifyListeners();
    _scheduleReconnect();
  }

  void _scheduleReconnect() {
    if (_disposed) return;
    _reconnectTimer?.cancel();
    _reconnectTimer = Timer(const Duration(seconds: 3), () async {
      if (_disposed) return;
      final healthy = await _client.ensureDaemonRunning();
      if (_disposed) return;
      if (healthy) {
        await _syncInitialData();
        if (_coreConnected) {
          unawaited(_connectWsLoop());
        } else {
          _scheduleReconnect();
        }
      } else {
        _scheduleReconnect();
      }
    });
  }

  // ==================== Primary FAB & Mode Switching ====================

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

  /// Switch between `tun` and `no_tun`, automatically restarting EasyTier if running.
  Future<bool> switchNetworkMode(String mode) async {
    _busy = true;
    notifyListeners();
    try {
      return await _client.switchNetworkMode(mode);
    } finally {
      _busy = false;
      notifyListeners();
    }
  }

  // ==================== Rooms & Rich Invites ====================

  Future<RoomProfile> createQuickRoom({String? label, String? mode}) =>
      _client.createQuickRoom(
        label: label,
        mode: mode ?? 'tun',
      );

  Future<void> switchActiveRoleToClient() async {
    _busy = true;
    notifyListeners();
    try {
      await _client.switchActiveRoleToClient();
    } finally {
      _busy = false;
      notifyListeners();
    }
  }

  Future<void> toggleAdapter(
    String adapterId,
    bool enable, {
    String? targetHostIp,
  }) =>
      _client.toggleAdapter(
        adapterId: adapterId,
        enable: enable,
        targetHostIp: targetHostIp,
      );

  Future<String> runAdapterAction(
    String adapterId,
    String action, {
    String? targetHostIp,
  }) =>
      _client.runAdapterAction(
        adapterId: adapterId,
        action: action,
        targetHostIp: targetHostIp,
      );

  /// Opens `<data_dir>/plugins` in the OS file manager so users can drop JSON game preset plugins.
  Future<String> openPluginsDirectory() async {
    final path = await _client.fetchPluginsDir();
    if (path.isNotEmpty) {
      await _openDirectoryInOs(path);
    }
    return path;
  }

  /// Opens the rolling log file directory in the OS file manager.
  Future<void> openLogsDirectory() async {
    final logFile = _snapshot.diagnostics.logFilePath;
    if (logFile == null || logFile.isEmpty) return;
    final dir = File(logFile).parent.path;
    await _openDirectoryInOs(dir);
  }

  Future<void> _openDirectoryInOs(String dirPath) async {
    try {
      if (Platform.isWindows) {
        await Process.start('explorer.exe', [dirPath], runInShell: false);
      } else if (Platform.isMacOS) {
        await Process.start('open', [dirPath], runInShell: false);
      } else if (Platform.isLinux) {
        await Process.start('xdg-open', [dirPath], runInShell: false);
      }
    } catch (_) {}
  }

  Future<RoomProfile> saveRoom({
    String? id,
    required String label,
    required String role,
    required String mode,
    required String roomName,
    required String roomSecret,
    required List<String> peerUris,
    required bool usePublicRelays,
    bool civ6Addon = false,
    List<String> gamePresets = const [],
    String? hostVirtualIp,
  }) async {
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
        gamePresets: gamePresets,
        hostVirtualIp: hostVirtualIp,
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
      gamePresets: gamePresets,
      hostVirtualIp: hostVirtualIp,
    );
  }

  /// Downgrades a room profile to driver-free `no_tun` mode (used when Windows UAC is unavailable/cancelled).
  Future<void> downgradeRoomToNoTun({String? roomId}) async {
    RoomProfile? target = activeRoom;
    if (roomId != null) {
      for (final r in _snapshot.rooms) {
        if (r.id == roomId) {
          target = r;
          break;
        }
      }
    }
    if (target == null) {
      await switchNetworkMode('no_tun');
      return;
    }
    await _client.updateRoom(
      id: target.id,
      label: target.label,
      role: target.role,
      mode: 'no_tun',
      roomName: target.roomName,
      roomSecret: target.roomSecret,
      peerUris: target.peerUris,
      usePublicRelays: target.usePublicRelays,
      civ6Addon: target.civ6Addon,
      gamePresets: target.gamePresets,
      hostVirtualIp: target.hostVirtualIp,
    );
  }

  Future<void> selectRoom(String id) => _client.selectRoom(id);

  Future<void> deleteRoom(String id) => _client.deleteRoom(id);

  Future<String> generateInvite({
    required bool includeSecret,
    required bool includeRelays,
    String? roomId,
  }) async {
    return _client.generateInvite(
      includeSecret: includeSecret,
      includeRelays: includeRelays,
      roomId: roomId,
    );
  }

  Future<InvitePayload> parseInvite(String code) => _client.parseInvite(code);

  /// Syncs bundled game presets, broadcast relay, and Civ6 add-on from an invite payload.
  Future<void> syncInviteAddons(InvitePayload payload) async {
    for (final presetId in payload.gamePresets) {
      try {
        await _client.toggleGamePreset(presetId: presetId, enable: true);
      } catch (_) {}
    }

    if (payload.broadcastRelay && !_snapshot.broadcastRelay.enabled) {
      try {
        await _client.toggleBroadcastRelay(enable: true);
      } catch (_) {}
    }

    if (payload.civ6AddonSuggested && !_snapshot.civ6.enabled) {
      try {
        await _client.toggleCiv6Addon(
          enable: true,
          targetHostIp: payload.hostVirtualIp,
        );
      } catch (_) {}
    }
  }

  /// Imports a rich invite link: deduplicates by `roomName` (updating existing client room
  /// instead of piling up duplicates) and optionally syncs bundled add-ons.
  Future<RoomProfile> importInviteAsRoom(
    InvitePayload payload, {
    required String secretOverride,
    bool syncAddons = true,
  }) async {
    final secret = (payload.roomSecret?.isNotEmpty ?? false)
        ? payload.roomSecret!
        : secretOverride;

    // Deduplicate: reuse existing saved client room with the same roomName
    RoomProfile? existing;
    for (final r in _snapshot.rooms) {
      if (r.roomName == payload.roomName && r.role == 'client') {
        existing = r;
        break;
      }
    }

    final RoomProfile room;
    if (existing != null) {
      room = await _client.updateRoom(
        id: existing.id,
        label: existing.label,
        role: 'client',
        mode: payload.recommendedMode,
        roomName: payload.roomName,
        roomSecret: secret,
        peerUris: payload.peerUris,
        usePublicRelays: payload.peerUris.isEmpty,
        civ6Addon: payload.civ6AddonSuggested,
        gamePresets: payload.gamePresets,
        hostVirtualIp: payload.hostVirtualIp,
      );
    } else {
      room = await _client.createRoom(
        label: '加入 · ${payload.roomName}',
        role: 'client',
        mode: payload.recommendedMode,
        roomName: payload.roomName,
        roomSecret: secret,
        peerUris: payload.peerUris,
        usePublicRelays: payload.peerUris.isEmpty,
        civ6Addon: payload.civ6AddonSuggested,
        gamePresets: payload.gamePresets,
        hostVirtualIp: payload.hostVirtualIp,
      );
    }

    if (syncAddons) {
      await syncInviteAddons(payload);
    }

    return room;
  }

  /// Restarts an ephemeral (temporary) session directly — used to preserve temporary rooms
  /// seamlessly across in-place Windows UAC elevation when switching No-TUN -> TUN mid-session.
  Future<void> startTemporarySession({
    required String role,
    required String roomName,
    required String roomSecret,
    required String mode,
    List<String> peerUris = const [],
    String? hostVirtualIp,
  }) async {
    await _client.startSession(
      role: role,
      nickname: settings.nickname,
      roomName: roomName,
      roomSecret: roomSecret,
      mode: mode,
      peerUris: peerUris,
      enableKcp: settings.enableKcp,
      hostVirtualIpOverride: hostVirtualIp,
    );
  }

  /// Joins an invite link directly as a temporary (ephemeral) session WITHOUT cluttering Saved Rooms.
  Future<void> joinInviteTemporary(
    InvitePayload payload, {
    required String secretOverride,
    String? modeOverride,
  }) async {
    final secret = (payload.roomSecret?.isNotEmpty ?? false)
        ? payload.roomSecret!
        : secretOverride;
    final effectiveMode = modeOverride ?? payload.recommendedMode;

    await syncInviteAddons(payload);

    await startTemporarySession(
      role: 'client',
      roomName: payload.roomName,
      roomSecret: secret,
      mode: effectiveMode,
      peerUris: payload.peerUris,
      hostVirtualIp: payload.hostVirtualIp,
    );
  }

  /// Starts a throwaway random Host room without saving it to Saved Rooms.
  Future<void> startQuickTemporaryHost({String? mode}) async {
    await _client.startQuickTemporaryHost(mode: mode);
  }

  /// Bookmarks the currently running temporary session into Saved Rooms.
  Future<RoomProfile> saveCurrentSessionAsRoom({String? label}) async {
    return _client.saveCurrentSessionAsRoom(label: label);
  }

  // ==================== Relays ====================

  Future<void> addRelay({
    required String name,
    required String uri,
    String notes = '',
  }) =>
      _client.addRelay(name: name, uri: uri, notes: notes);

  Future<void> removeRelay(String id) => _client.removeRelay(id);

  Future<RelayNode> toggleRelay(String id, bool enabled) =>
      _client.toggleRelay(id, enabled);

  Future<RelayNode> pingRelay(String id) => _client.pingRelay(id);

  Future<void> pingAllRelays() => _client.pingAllRelays();

  Future<void> syncPublicRelays() => _client.syncPublicRelays();

  // ==================== Games & Add-ons ====================

  Future<void> toggleGamePreset(GamePreset preset, bool enable) async {
    await _client.toggleGamePreset(presetId: preset.id, enable: enable);
  }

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

  Future<String> fixWindowsFirewall() => _client.fixWindowsFirewall();

  Future<PortTestResult> testRemotePort({
    required String targetIp,
    required int port,
    String protocol = 'tcp',
  }) =>
      _client.testRemotePort(
        targetIp: targetIp,
        port: port,
        protocol: protocol,
      );

  Future<UpdateInfo> checkUpdate() async {
    _checkingUpdate = true;
    notifyListeners();
    try {
      final info = await _client.checkUpdate();
      _snapshot = _snapshot.copyWith(updateInfo: info, recentLogs: _logs);
      notifyListeners();
      return info;
    } finally {
      _checkingUpdate = false;
      notifyListeners();
    }
  }

  Future<ApplyUpdateResponse> applyUpdate() async {
    _applyingUpdate = true;
    notifyListeners();
    try {
      return await _client.applyUpdate();
    } finally {
      _applyingUpdate = false;
      notifyListeners();
    }
  }

  Future<void> openExternalUrl(String url) async {
    final trimmed = url.trim();
    if (!trimmed.startsWith('https://') && !trimmed.startsWith('http://')) {
      return;
    }
    try {
      if (Platform.isWindows) {
        await Process.start(
          'rundll32',
          ['url.dll,FileProtocolHandler', trimmed],
          runInShell: false,
        );
      } else if (Platform.isMacOS) {
        await Process.start('open', [trimmed], runInShell: false);
      } else if (Platform.isLinux) {
        await Process.start('xdg-open', [trimmed], runInShell: false);
      }
    } catch (_) {}
  }

  Future<void> reloadGamePresets() async {
    if (!_coreConnected) return;
    _presets = await _client.fetchGamePresets();
    notifyListeners();
  }

  Future<void> toggleQuickBrightness(bool currentlyDark) async {
    final nextMode = currentlyDark ? 'light' : 'dark';
    try {
      await updateSettings(settings.copyWith(themeMode: nextMode));
    } catch (_) {
      // Failure already rolled back inside updateSettings
    }
  }

  Future<void> updateSettings(UserSettings next) async {
    final previous = _snapshot.settings;
    _snapshot = _snapshot.copyWith(settings: next, recentLogs: _logs);
    notifyListeners();
    if (_coreConnected) {
      try {
        await _client.updateSettings(next);
      } catch (_) {
        _snapshot = _snapshot.copyWith(settings: previous, recentLogs: _logs);
        notifyListeners();
        rethrow;
      }
    }
  }

  /// Build a sanitized plain-text diagnostics report for quick troubleshooting.
  String buildSanitizedDiagnosticLog() {
    final diag = _snapshot.diagnostics;
    final sess = _snapshot.session;
    final buf = StringBuffer()
      ..writeln('=== LanLink v${_snapshot.coreVersion} 诊断报告 ===')
      ..writeln(
        '模式: ${sess.mode} | 状态: ${sess.status} | 角色: ${sess.role} | 管理员权限: ${diag.isElevatedAdmin}',
      )
      ..writeln(
        'EasyTier: ${diag.easytierFound} | IPv6: ${diag.hasPublicIpv6} | NAT: ${diag.natHint}',
      )
      ..writeln(
        '启用节点数: ${_snapshot.relays.where((r) => r.enabled).length}/${_snapshot.relays.length}',
      )
      ..writeln('--- 最近日志 (${_logs.length} 条) ---');
    for (final l in _logs.reversed.take(60).toList().reversed) {
      buf.writeln('[${l.level.toUpperCase()}][${l.source}] ${l.message}');
    }
    return buf.toString();
  }

  @override
  void notifyListeners() {
    if (_disposed) return;
    super.notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    _wsGeneration++;
    _reconnectTimer?.cancel();
    _wsSub?.cancel();
    _client.dispose();
    super.dispose();
  }
}
