import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../l10n/strings.dart';
import '../models/app_models.dart';
import '../services/android_bridge.dart';
import '../services/core_client.dart';
import '../utils/win_titlebar.dart';

/// Tracks which long-running session action is currently in flight so the FAB
/// never mislabels a starting room as "Stopping".
enum BusyAction { none, starting, stopping, switching }

/// Central reactive state controller syncing with `lanlink-core` over WebSocket.
class AppController extends ChangeNotifier {
  AppController({
    CoreClient? client,
    AppSnapshot? initialSnapshot,
    List<GamePreset>? initialPresets,
    bool initialCoreConnected = false,
  })  : _client = client ?? CoreClient(),
        _snapshot = initialSnapshot ?? const AppSnapshot(),
        _lastServerSnapshot = initialSnapshot ?? const AppSnapshot(),
        _presets = initialPresets ?? const [],
        _logs = initialSnapshot?.recentLogs ?? const [],
        _coreConnected = initialCoreConnected {
    _client.onClientLog = addLocalClientLog;
  }

  /// Global process-wide buffer for uncaught Flutter/Platform errors before or after controller init.
  static final List<LogEntry> _globalClientErrors = <LogEntry>[];
  static int _globalClientErrorsVersion = 0;
  static int _localLogSeq = -1;

  static void recordGlobalClientError(String message) {
    final trimmed = message.trim();
    if (trimmed.isEmpty) return;
    _globalClientErrors.add(
      LogEntry(
        id: _localLogSeq--,
        timestamp: DateTime.now().toUtc().toIso8601String(),
        level: 'error',
        source: 'gui',
        message: trimmed,
      ),
    );
    if (_globalClientErrors.length > 30) {
      _globalClientErrors.removeAt(0);
    }
    _globalClientErrorsVersion++;
  }

  final CoreClient _client;

  AppSnapshot _snapshot;
  AppSnapshot _lastServerSnapshot;
  List<GamePreset> _presets;
  List<LogEntry> _logs = const [];
  final List<LogEntry> _localLogs = <LogEntry>[];
  List<LogEntry>? _cachedMergedLogs;
  int _cachedGlobalErrorsVersion = -1;
  UserSettings? _pendingOfflineSettings;
  UserSettings? _offlineSettingsBaseline;
  int _settingsRevision = 0;
  int _settingsWritesInFlight = 0;
  Future<void> _settingsWriteChain = Future<void>.value();

  static const Duration _optimisticConfirmWindow = Duration(milliseconds: 650);

  // Optimistic switch state overlays (0ms UI feedback + anti-bounce against stale WS snapshots)
  final Map<String, bool> _pendingRelayToggles = <String, bool>{};
  final Map<String, int> _relayToggleRev = <String, int>{};
  final Map<String, bool> _pendingPresetToggles = <String, bool>{};
  final Map<String, int> _presetToggleRev = <String, int>{};
  bool? _pendingBroadcastToggle;
  String? _pendingBroadcastSessionId;
  int _broadcastToggleRev = 0;
  final Map<String, bool> _pendingAdapterToggles = <String, bool>{};
  final Map<String, String?> _pendingAdapterSessionIds = <String, String?>{};
  final Map<String, int> _adapterToggleRev = <String, int>{};
  String? _pendingSelectRoomId;
  int _selectRoomRev = 0;
  String? _pendingFocusSessionId;
  int _focusSessionRev = 0;
  final Map<String, DateTime> _confirmedRelayUntil = <String, DateTime>{};
  final Map<String, DateTime> _confirmedPresetUntil = <String, DateTime>{};
  DateTime? _confirmedBroadcastUntil;
  final Map<String, DateTime> _confirmedAdapterUntil = <String, DateTime>{};
  DateTime? _confirmedSelectRoomUntil;
  DateTime? _confirmedFocusSessionUntil;
  DateTime? _confirmedSettingsUntil;

  bool _coreConnected;
  int _busyDepth = 0;
  BusyAction _busyAction = BusyAction.none;
  bool _checkingUpdate = false;
  bool _applyingUpdate = false;
  StreamSubscription<String>? _androidEventSub;
  String? _activeAndroidVpnKey;
  String? _activeAndroidNotifKey;
  String? _androidVpnFailedKey;
  Future<void> _androidVpnOp = Future<void>.value();
  UpdateProgress? _updateProgress;
  String? _connectionBannerError;
  Timer? _reconnectTimer;
  StreamSubscription<dynamic>? _wsSub;
  int _wsGeneration = 0;
  DateTime? _wsParseErrorLoggedAt;
  bool _disposed = false;
  bool _shuttingDown = false;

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

  /// Optional UI hook fired when an authenticated peer poke arrives over the virtual LAN.
  void Function(PokeEvent event)? onPokeReceived;

  String? _peerBaselineSessionKey;
  bool _peerBaselineReady = false;
  DateTime? _connectedAtUtc;
  Map<String, String> _knownRemotePeers = const {};

  AppSnapshot get snapshot => _snapshot;
  bool get isProMode => _snapshot.settings.proMode;
  List<GamePreset> get presets => _presets;

  void _invalidateMergedLogs() {
    _cachedMergedLogs = null;
  }

  /// Unified timeline combining core logs + local GUI/startup logs + uncaught client errors.
  /// Cached between mutations to avoid redundant list copies and sorts during UI rebuilds.
  List<LogEntry> get logs {
    if (_localLogs.isEmpty && _globalClientErrors.isEmpty) {
      return _logs;
    }
    if (_cachedMergedLogs != null &&
        _cachedGlobalErrorsVersion == _globalClientErrorsVersion) {
      return _cachedMergedLogs!;
    }
    final merged = <LogEntry>[
      ..._logs,
      ..._localLogs,
      ..._globalClientErrors,
    ]..sort((a, b) => a.timestamp.compareTo(b.timestamp));
    _cachedMergedLogs = merged;
    _cachedGlobalErrorsVersion = _globalClientErrorsVersion;
    return merged;
  }

  int get errorAndWarningCount => logs
      .where((l) => l.level == 'error' || l.level == 'warn')
      .length;

  void addLocalClientLog(String level, String message) {
    final trimmed = message.trim();
    if (trimmed.isEmpty) return;
    final now = DateTime.now().toUtc().toIso8601String();
    if (_localLogs.isNotEmpty &&
        _localLogs.last.level == level &&
        _localLogs.last.message == trimmed) {
      final prev = _localLogs.last;
      _localLogs[_localLogs.length - 1] = LogEntry(
        id: prev.id,
        timestamp: now,
        level: prev.level,
        source: prev.source,
        message: prev.message,
        repeatCount: prev.repeatCount + 1,
      );
    } else {
      _localLogs.add(
        LogEntry(
          id: _localLogSeq--,
          timestamp: now,
          level: level,
          source: 'gui',
          message: trimmed,
        ),
      );
      if (_localLogs.length > 60) {
        _localLogs.removeAt(0);
      }
    }
    _invalidateMergedLogs();
    if (!_disposed) {
      notifyListeners();
    }
  }
  bool get coreConnected => _coreConnected;
  bool get isAttachedToExternalCore => _client.isAttachedToExternalCore;
  String get attachedCoreMode => _client.attachedCoreMode;
  bool get busy => _busyDepth > 0;
  BusyAction get busyAction => _busyAction;

  void _enterBusy([BusyAction? action]) {
    _busyDepth++;
    if (action != null) _busyAction = action;
  }

  void _leaveBusy() {
    if (_busyDepth > 0) _busyDepth--;
    if (_busyDepth == 0) _busyAction = BusyAction.none;
  }
  bool get checkingUpdate => _checkingUpdate;
  bool get applyingUpdate => _applyingUpdate;
  UpdateProgress? get updateProgress => _updateProgress;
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
            r.enabled &&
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

  /// Gently prompt first-time users to customize their nickname (whether auto-assigned friendly
  /// name or legacy machine hostname) via a non-blocking banner until saved or dismissed.
  bool get shouldPromptNickname =>
      _coreConnected && !settings.nicknameCustomized;

  DateTime? _logsClearedAtUtc;
  bool _pendingRunAutoStart = false;
  bool _initInFlight = false;

  /// List of currently active generic game presets.
  List<GamePreset> get activeGenericPresets => _presets
      .where((p) => !p.requiresSpecialAdapter && isPresetEnabled(p))
      .toList();

  Future<void> init({bool runAutoStart = false, bool silent = false}) async {
    _reconnectTimer?.cancel();
    if (runAutoStart) {
      _pendingRunAutoStart = true;
    }
    if (_initInFlight) return;
    _initInFlight = true;
    if (AndroidBridge.instance.isAndroid && _androidEventSub == null) {
      _androidEventSub = AndroidBridge.instance.events.listen(_onAndroidEvent);
    }
    if (!silent) {
      _enterBusy();
      notifyListeners();
    }

    try {
      final ok = await _client.ensureDaemonRunning();
      if (ok) {
        final synced = await _syncInitialData();
        if (synced) {
          unawaited(_connectWsLoop());
        } else {
          _scheduleReconnect();
        }
      } else {
        _coreConnected = false;
        _clearOptimisticSwitchState();
        _connectionBannerError = Platform.isAndroid
            ? '未连接到本地核心引擎 (127.0.0.1:17890)，请点击重试。'
            : '未连接到本地引擎 (127.0.0.1:17890)。请确认 ${Platform.isWindows ? 'lanlink-core.exe' : 'lanlink-core'} 在程序目录中，或点击重试。';
        _scheduleReconnect();
      }
    } finally {
      _initInFlight = false;
      if (!silent) {
        _leaveBusy();
      }
      notifyListeners();
    }
    if (!_disposed && _coreConnected && _pendingRunAutoStart) {
      _pendingRunAutoStart = false;
      unawaited(_client.runAutoStartRooms().catchError((_) => 0));
    }
  }

  static final RegExp _androidGenEventRe = RegExp(r'^([A-Za-z_]+):(\d+)$');

  void _onAndroidEvent(String rawEvent) {
    if (_disposed) return;
    final trimmed = rawEvent.trim();
    final String event;
    final int eventGen;
    if (trimmed.contains(':')) {
      final m = _androidGenEventRe.firstMatch(trimmed);
      if (m == null) {
        // Malformed generational payload: do NOT degrade eventGen to 0 and risk stopping a newer session.
        addLocalClientLog('warn', '忽略格式异常的 Android 事件: $trimmed');
        return;
      }
      final parsedGen = int.tryParse(m.group(2)!);
      if (parsedGen == null || parsedGen <= 0) {
        addLocalClientLog('warn', '忽略代次无效或溢出的 Android 事件: $trimmed');
        return;
      }
      event = m.group(1)!;
      eventGen = parsedGen;
    } else {
      event = trimmed;
      eventGen = 0;
    }
    if (event == 'vpn_revoked' ||
        event == 'vpn_stopped' ||
        event == 'vpn_failed') {
      final curSession = _snapshot.session;
      final curGen = curSession.engineGeneration;
      // Ignore stale teardown events from an older Android VpnService generation, AND ignore
      // unversioned (`eventGen == 0`) teardown events whenever a versioned session (`curGen > 0`)
      // is already live so an unversioned legacy/stale event can never kill a newer session!
      if (eventGen > 0 && curGen > eventGen) {
        return;
      }
      if (eventGen == 0 && curGen > 0) {
        addLocalClientLog('warn', '忽略无代次 Android 事件 ($event)，当前会话代次=$curGen');
        return;
      }
      final failedKey = _activeAndroidVpnKey;
      _activeAndroidVpnKey = null;
      _activeAndroidNotifKey = null;
      if (event == 'vpn_failed' && failedKey != null) {
        // Latch this failed key so snapshots arriving before stopSession() completes
        // do not re-trigger startVpn() in a tight loop.
        _androidVpnFailedKey = failedKey;
      }
      if (event == 'vpn_failed') {
        addLocalClientLog('error', 'Android VpnService 建立虚拟网卡失败，已停止联机');
      } else if (event == 'vpn_revoked') {
        addLocalClientLog('warn', '系统已撤销 VPN 权限（可能被其他 VPN 应用接管），已断开联机');
      }
      if (curSession.isActive) {
        final targetSid = curSession.sessionId;
        final targetGen = eventGen > 0 ? eventGen : curGen;
        unawaited(
          _stopSessionAfterIdle(
            expectedSessionId: targetSid.isNotEmpty ? targetSid : null,
            expectedEngineGen: targetGen,
          ),
        );
      }
    }
  }

  Future<void> _stopSessionAfterIdle({
    String? expectedSessionId,
    int expectedEngineGen = 0,
  }) async {
    // Wait briefly if another user action holds `busy` so we never race and stomp it.
    for (var i = 0; i < 40 && busy && !_disposed; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    if (_disposed || !_snapshot.session.isActive) return;
    final cur = _snapshot.session;
    if (expectedSessionId != null &&
        cur.sessionId.isNotEmpty &&
        cur.sessionId != expectedSessionId) {
      return;
    }
    if (expectedEngineGen > 0 && cur.engineGeneration > expectedEngineGen) {
      return;
    }
    await stopSession(
      sessionId: expectedSessionId,
      expectedGeneration: expectedEngineGen > 0 ? expectedEngineGen : null,
    );
  }

  ActiveSessionInfo? _selectAndroidVpnSession(AppSnapshot snap) {
    ActiveSessionInfo? fallback;
    for (final entry in snap.sessions) {
      final candidate = entry.session;
      if (!candidate.isConnected) continue;
      if (candidate.mode == 'tun') return candidate;
      fallback ??= candidate;
    }
    if (fallback != null) return fallback;
    if (snap.sessions.isEmpty && snap.session.isConnected) {
      return snap.session;
    }
    return null;
  }

  void _syncAndroidVpnState(AppSnapshot snap) {
    if (!AndroidBridge.instance.isAndroid) return;
    final session = _selectAndroidVpnSession(snap);
    if (session != null) {
      final vip = session.virtualIp.trim();
      final roomCode = session.roomName.trim();
      final isTun = session.mode == 'tun';
      final isHost = session.role == 'host';
      final displayTitle = snap.runningSavedRoom?.label.trim().isNotEmpty == true
          ? snap.runningSavedRoom!.label.trim()
          : (roomCode.isNotEmpty
              ? strings.t('临时房间 ($roomCode)', 'Temp ($roomCode)')
              : '');
      final players = snap.playerPeers.length;
      final hostIp = session.hostVirtualIp.trim().isNotEmpty
          ? session.hostVirtualIp.trim()
          : vip;
      final rolePart = isHost
          ? strings.t('房主', 'Host')
          : strings.t('已加入', 'Joined');
      final addrPart = isTun
          ? (isHost ? vip : '${strings.t('房主', 'Host')} $hostIp')
          : strings.t('免 VPN', 'No-VPN');
      final playersPart = players > 0
          ? strings.t('$players 人在线', '$players online')
          : '';
      final subtitle = [rolePart, addrPart, playersPart]
          .where((e) => e.isNotEmpty)
          .join(' · ');

      final routesKey = session.acceptRoutes.join(',');
      final mtuKey = session.effectiveMtu ?? 1380;
      final vpnKey =
          '$vip|$roomCode|$isTun|$routesKey|${session.engineGeneration}|$mtuKey';
      final targetSid = session.sessionId;
      final notifKey = '$displayTitle|$subtitle|$isTun';
      if (_androidVpnFailedKey == vpnKey) {
        return;
      }
      if (_activeAndroidVpnKey != vpnKey) {
        _activeAndroidVpnKey = vpnKey;
        _activeAndroidNotifKey = notifKey;
        _androidVpnOp = _androidVpnOp.catchError((_) {}).then((_) async {
          if (_disposed || _activeAndroidVpnKey != vpnKey) return;
          try {
            final ok = await AndroidBridge.instance.startVpn(
              virtualIp: vip,
              roomName: displayTitle,
              subtitle: subtitle,
              isTun: isTun,
              acceptRoutes: session.acceptRoutes,
              mtu: session.effectiveMtu,
              engineGeneration: session.engineGeneration,
            );
            if (!ok && !_disposed && _activeAndroidVpnKey == vpnKey) {
              _activeAndroidVpnKey = null;
              _activeAndroidNotifKey = null;
              _androidVpnFailedKey = vpnKey;
              addLocalClientLog(
                'error',
                isTun
                    ? 'Android VPN 服务启动失败（可能缺少 VPN 授权）'
                    : 'Android 后台保活服务启动失败，息屏后联机可能中断',
              );
              if (isTun) {
                try {
                  await stopSession(
                    sessionId: targetSid.isNotEmpty ? targetSid : null,
                    expectedGeneration: session.engineGeneration > 0
                        ? session.engineGeneration
                        : null,
                  );
                } catch (e) {
                  addLocalClientLog('warn', '启动失败后停止会话异常: $e');
                }
              }
            }
          } catch (e) {
            addLocalClientLog('warn', 'Android VPN 启动操作异常: $e');
            if (!_disposed && _activeAndroidVpnKey == vpnKey) {
              _activeAndroidVpnKey = null;
              _activeAndroidNotifKey = null;
              _androidVpnFailedKey = vpnKey;
              if (isTun) {
                try {
                  await stopSession(
                    sessionId: targetSid.isNotEmpty ? targetSid : null,
                    expectedGeneration: session.engineGeneration > 0
                        ? session.engineGeneration
                        : null,
                  );
                } catch (stopErr) {
                  addLocalClientLog('warn', '启动异常后停止会话失败: $stopErr');
                }
              }
            }
          }
        });
      } else if (_activeAndroidNotifKey != notifKey) {
        _activeAndroidNotifKey = notifKey;
        _androidVpnOp = _androidVpnOp.catchError((_) {}).then((_) async {
          if (_disposed || _activeAndroidNotifKey != notifKey) return;
          try {
            await AndroidBridge.instance.updateVpnNotification(
              virtualIp: vip,
              roomName: displayTitle,
              subtitle: subtitle,
              isTun: isTun,
            );
          } catch (e) {
            addLocalClientLog('warn', '更新 Android VPN 通知异常: $e');
          }
        });
      }
    } else if (!snap.sessions.any((e) => e.session.isActive) &&
        !snap.session.isActive) {
      _androidVpnFailedKey = null;
      if (_activeAndroidVpnKey != null) {
        _activeAndroidVpnKey = null;
        _activeAndroidNotifKey = null;
        _androidVpnOp = _androidVpnOp.catchError((_) {}).then((_) async {
          if (_disposed || _activeAndroidVpnKey != null) return;
          try {
            await AndroidBridge.instance.stopVpn();
          } catch (e) {
            addLocalClientLog('warn', '停止 Android VPN 服务异常: $e');
          }
        });
      }
    }
  }

  Future<void> retryConnect() async {
    _reconnectTimer?.cancel();
    await init();
  }

  Future<void> shutdownCleanly({bool forceStopExternal = false}) async {
    if (_disposed || _shuttingDown) return;
    _shuttingDown = true;
    // Give any in-flight settings write a bounded grace window before tearing down transport.
    try {
      await _settingsWriteChain
          .timeout(const Duration(seconds: 2), onTimeout: () {});
    } catch (_) {}
    _wsGeneration++;
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    final wsSub = _wsSub;
    _wsSub = null;
    try {
      await wsSub?.cancel();
      // Stop EasyTier / core BEFORE closing Android's TUN fd so EasyTier never reads a closed/reused fd.
      await _client.shutdownDaemonCleanly(forceStopExternal: forceStopExternal);
    } catch (_) {
      _shuttingDown = false;
      if (!_disposed) {
        unawaited(init(silent: true));
      }
      rethrow;
    }
    _disposed = true;
    final androidSub = _androidEventSub;
    _androidEventSub = null;
    try {
      await androidSub?.cancel();
    } catch (_) {}
    if (AndroidBridge.instance.isAndroid) {
      await _androidVpnOp.catchError((_) {});
      _activeAndroidVpnKey = null;
      _activeAndroidNotifKey = null;
      try {
        await AndroidBridge.instance.stopVpn();
      } catch (e) {
        addLocalClientLog('warn', '停止 Android VPN 服务异常: $e');
      }
    }
  }

  /// One-time `pkexec setcap` grant for `easytier-core` TUN capabilities on Linux.
  Future<bool> grantLinuxTunCapability() async {
    if (!Platform.isLinux) return false;
    _enterBusy(BusyAction.switching);
    notifyListeners();
    try {
      final ok = await _client.grantLinuxTunCapability(
        easytierHintPath: _snapshot.diagnostics.easytierPath,
      );
      if (ok) {
        await runDiagnostics();
      }
      return ok;
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  /// In-place UAC elevation for `lanlink-core.exe` on Windows (GUI stays open, zero flicker).
  Future<bool> elevateCoreInPlaceWindows() async {
    if (!Platform.isWindows) return false;
    _reconnectTimer?.cancel();
    _enterBusy();
    notifyListeners();
    try {
      _wsGeneration++;
      await _wsSub?.cancel();
      final ok = await _client.elevateCoreInPlaceWindows();
      await _syncInitialData();
      if (_coreConnected) {
        unawaited(_connectWsLoop());
      } else {
        _scheduleReconnect();
      }
      return ok && _snapshot.diagnostics.isElevatedAdmin;
    } catch (e) {
      addLocalClientLog('error', '提权流程异常: $e');
      await _syncInitialData();
      if (_coreConnected) {
        unawaited(_connectWsLoop());
      } else {
        _scheduleReconnect();
      }
      rethrow;
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  @visibleForTesting
  static UserSettings mergeOfflineSettingsDiffForTest(
    UserSettings server,
    UserSettings baseline,
    UserSettings edited,
  ) =>
      _mergeOfflineSettingsDiffStatic(server, baseline, edited);

  UserSettings _mergeOfflineSettingsDiff(
    UserSettings server,
    UserSettings baseline,
    UserSettings edited,
  ) =>
      _mergeOfflineSettingsDiffStatic(server, baseline, edited);

  static UserSettings _mergeOfflineSettingsDiffStatic(
    UserSettings server,
    UserSettings baseline,
    UserSettings edited,
  ) {
    return server.copyWith(
      nickname: edited.nickname != baseline.nickname ? edited.nickname : null,
      preferredMode: edited.preferredMode != baseline.preferredMode
          ? edited.preferredMode
          : null,
      enableKcp:
          edited.enableKcp != baseline.enableKcp ? edited.enableKcp : null,
      themeMode:
          edited.themeMode != baseline.themeMode ? edited.themeMode : null,
      seedColorHex: edited.seedColorHex != baseline.seedColorHex
          ? edited.seedColorHex
          : null,
      language: edited.language != baseline.language ? edited.language : null,
      relayFeedUrl: edited.relayFeedUrl != baseline.relayFeedUrl
          ? edited.relayFeedUrl
          : null,
      nicknameCustomized:
          edited.nicknameCustomized != baseline.nicknameCustomized
              ? edited.nicknameCustomized
              : null,
      closeToTray: edited.closeToTray != baseline.closeToTray
          ? edited.closeToTray
          : null,
      uiScale: edited.uiScale != baseline.uiScale ? edited.uiScale : null,
      broadcastRelayEnabled:
          edited.broadcastRelayEnabled != baseline.broadcastRelayEnabled
              ? edited.broadcastRelayEnabled
              : null,
      proMode: edited.proMode != baseline.proMode ? edited.proMode : null,
      enableQuicProxy: edited.enableQuicProxy != baseline.enableQuicProxy
          ? edited.enableQuicProxy
          : null,
      latencyFirst: edited.latencyFirst != baseline.latencyFirst
          ? edited.latencyFirst
          : null,
      useSmoltcp:
          edited.useSmoltcp != baseline.useSmoltcp ? edited.useSmoltcp : null,
      listenPort:
          edited.listenPort != baseline.listenPort ? edited.listenPort : null,
      clearListenPort:
          edited.listenPort != baseline.listenPort && edited.listenPort == null,
      mtu: edited.mtu != baseline.mtu ? edited.mtu : null,
      clearMtu: edited.mtu != baseline.mtu && edited.mtu == null,
      autoStartRoomIds:
          !_listEquals(edited.autoStartRoomIds, baseline.autoStartRoomIds)
              ? edited.autoStartRoomIds
              : null,
    );
  }

  static bool _listEquals(List<String> a, List<String> b) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  Future<void> _flushPendingOfflineSettings() async {
    if (_disposed || _pendingOfflineSettings == null) return;
    // Always serialize offline settings replay through `_settingsWriteChain` so it can NEVER
    // race concurrently with online `updateSettings()` PUT calls or get permanently skipped.
    final op = _settingsWriteChain.then((_) async {
      while (!_disposed && _pendingOfflineSettings != null) {
        final rawPending = _pendingOfflineSettings!;
        final effectiveBase = _lastServerSnapshot.settings;
        final pending = _offlineSettingsBaseline != null
            ? _mergeOfflineSettingsDiff(
                effectiveBase,
                _offlineSettingsBaseline!,
                rawPending,
              )
            : rawPending;
        final replayRev = _settingsRevision;
        _settingsWritesInFlight++;
        try {
          await _client.updateSettings(pending);
          _lastServerSnapshot = _lastServerSnapshot.copyWith(settings: pending);
          if (_settingsRevision == replayRev) {
            _pendingOfflineSettings = null;
            _offlineSettingsBaseline = null;
            _snapshot = _snapshot.copyWith(settings: pending, recentLogs: _logs);
            _confirmedSettingsUntil =
                DateTime.now().add(_optimisticConfirmWindow);
            notifyListeners();
          }
        } catch (e) {
          // Keep the original `_offlineSettingsBaseline` intact on failure so a subsequent retry
          // still merges ONLY the user's edited fields onto the latest server snapshot instead of
          // overwriting concurrent server-side changes (such as `autoStartRoomIds`).
          if (_settingsRevision == replayRev) {
            _snapshot = _snapshot.copyWith(settings: pending, recentLogs: _logs);
            notifyListeners();
          }
          addLocalClientLog('warn', '重连回放离线设置失败: $e');
          break;
        } finally {
          _settingsWritesInFlight =
              _settingsWritesInFlight > 0 ? _settingsWritesInFlight - 1 : 0;
        }
      }
    });
    _settingsWriteChain = op.catchError((Object e) {
      addLocalClientLog('warn', '离线设置写入队列异常: $e');
    });
    await op;
  }

  Future<bool> _syncInitialData() async {
    try {
      // Fetch authoritative server snapshot FIRST so pre-connect offline UI edits (e.g. theme/locale)
      // can merge only changed fields onto real persisted settings instead of clobbering them with defaults.
      final snap = await _client.fetchSnapshot();
      final presetList = await _client.fetchGamePresets();
      _lastServerSnapshot = snap;
      await _flushPendingOfflineSettings();
      final appliedSnap =
          snap.copyWith(settings: _lastServerSnapshot.settings);
      _applyIncomingSnapshot(appliedSnap, allowNotifications: false);
      _presets = presetList;
      _coreConnected = true;
      _connectionBannerError = null;
      notifyListeners();
      // Drain any offline setting edit that occurred while _syncInitialData was awaiting snapshot
      if (_pendingOfflineSettings != null) {
        unawaited(_flushPendingOfflineSettings());
      }
      if (_pendingRunAutoStart) {
        _pendingRunAutoStart = false;
        unawaited(_client.runAutoStartRooms().catchError((_) => 0));
      }
      return true;
    } catch (e) {
      _coreConnected = false;
      _clearOptimisticSwitchState();
      _connectionBannerError = '连接核心引擎失败: $e';
      addLocalClientLog('error', '连接核心引擎失败: $e');
      notifyListeners();
      return false;
    }
  }

  Future<void> _connectWsLoop() async {
    if (_disposed || _shuttingDown) return;
    _reconnectTimer?.cancel();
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
      if (_disposed || gen != _wsGeneration) {
        await ws.close();
        return;
      }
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
              final existingIdx =
                  _logs.lastIndexWhere((e) => e.id == entry.id);
              if (existingIdx >= 0) {
                final updated = [..._logs];
                updated[existingIdx] = entry;
                _logs = updated;
              } else {
                _logs = [..._logs, entry];
                if (_logs.length > 200) {
                  _logs = _logs.sublist(_logs.length - 200);
                }
              }
              _invalidateMergedLogs();
              notifyListeners();
            } else if (type == 'update_progress' &&
                msg['progress'] is Map<String, dynamic>) {
              _updateProgress = UpdateProgress.fromJson(
                msg['progress'] as Map<String, dynamic>,
              );
              notifyListeners();
            } else if (type == 'poke' &&
                msg['event'] is Map<String, dynamic>) {
              final poke = PokeEvent.fromJson(
                msg['event'] as Map<String, dynamic>,
              );
              onPokeReceived?.call(poke);
            }
          } catch (e) {
            final now = DateTime.now();
            final lastLogged = _wsParseErrorLoggedAt;
            if (lastLogged == null ||
                now.difference(lastLogged) >= const Duration(seconds: 30)) {
              _wsParseErrorLoggedAt = now;
              addLocalClientLog('warn', 'WS 快照解析异常: $e');
            }
          }
        },
        onError: (_) => _onWsClosed(gen),
        onDone: () => _onWsClosed(gen),
      );
    } on WebSocketSupersededException {
      return;
    } catch (_) {
      _onWsClosed(gen);
    }
  }

  void _clearOptimisticSwitchState() {
    _pendingRelayToggles.clear();
    _confirmedRelayUntil.clear();
    _pendingPresetToggles.clear();
    _confirmedPresetUntil.clear();
    _pendingBroadcastToggle = null;
    _pendingBroadcastSessionId = null;
    _confirmedBroadcastUntil = null;
    _pendingAdapterToggles.clear();
    _pendingAdapterSessionIds.clear();
    _confirmedAdapterUntil.clear();
    _pendingSelectRoomId = null;
    _confirmedSelectRoomUntil = null;
    _pendingFocusSessionId = null;
    _confirmedFocusSessionUntil = null;
    _confirmedSettingsUntil = null;
  }

  String _presetScopeKey(
    AppSnapshot snap, {
    String? roomId,
    String? sessionId,
  }) {
    if (roomId != null && roomId.isNotEmpty) return 'room:$roomId';
    if (sessionId != null && sessionId.isNotEmpty) {
      for (final entry in snap.sessions) {
        if (entry.sessionId == sessionId) {
          final rid = entry.roomId ?? entry.session.roomId;
          if (rid != null && rid.isNotEmpty) return 'room:$rid';
          return 'sess:$sessionId';
        }
      }
      if (snap.session.isActive && snap.session.sessionId == sessionId) {
        final rid = snap.session.roomId;
        if (rid != null && rid.isNotEmpty) return 'room:$rid';
        return 'sess:$sessionId';
      }
      return 'sess:$sessionId';
    }
    if (snap.session.isActive) {
      if (snap.session.roomId != null && snap.session.roomId!.isNotEmpty) {
        return 'room:${snap.session.roomId!}';
      }
      if (snap.session.sessionId.isNotEmpty) {
        return 'sess:${snap.session.sessionId}';
      }
      return 'ephemeral';
    }
    if (snap.activeRoomId != null && snap.activeRoomId!.isNotEmpty) {
      return 'room:${snap.activeRoomId!}';
    }
    return 'global';
  }

  String _makePresetToggleKey(String scopeKey, String presetId) =>
      '$scopeKey|$presetId';

  bool _presetSnapshotMatches(AppSnapshot snap, String presetId, bool want) {
    final rules =
        snap.portForwards.where((r) => r.presetId == presetId);
    if (!want) {
      return !rules.any((r) => r.enabled);
    }
    GamePreset? preset;
    for (final p in _presets) {
      if (p.id == presetId) {
        preset = p;
        break;
      }
    }
    if (preset != null && preset.ports.isNotEmpty) {
      final portsMatch = preset.ports.every(
        (pp) => snap.portForwards.any(
          (r) =>
              r.enabled &&
              r.presetId == presetId &&
              r.remotePort == pp.port &&
              r.protocol == pp.protocol,
        ),
      );
      if (!portsMatch) return false;
      if (preset.broadcastPort != null && !snap.broadcastRelay.enabled) {
        return false;
      }
      return true;
    }
    return rules.any((r) => r.enabled);
  }

  void _pruneConfirmedOptimistic(AppSnapshot snap) {
    final now = DateTime.now();
    bool expired(DateTime until) => now.isAfter(until);

    if (_confirmedRelayUntil.isNotEmpty) {
      for (final id in _confirmedRelayUntil.keys.toList()) {
        final until = _confirmedRelayUntil[id]!;
        final want = _pendingRelayToggles[id];
        if (want == null) {
          _confirmedRelayUntil.remove(id);
          continue;
        }
        RelayNode? relay;
        for (final r in snap.relays) {
          if (r.id == id) {
            relay = r;
            break;
          }
        }
        final matched = relay != null && relay.enabled == want;
        if (matched || expired(until)) {
          _pendingRelayToggles.remove(id);
          _confirmedRelayUntil.remove(id);
        }
      }
    }

    if (_confirmedPresetUntil.isNotEmpty) {
      final activeScope = _presetScopeKey(snap);
      for (final compoundKey in _confirmedPresetUntil.keys.toList()) {
        final until = _confirmedPresetUntil[compoundKey]!;
        final want = _pendingPresetToggles[compoundKey];
        if (want == null) {
          _confirmedPresetUntil.remove(compoundKey);
          continue;
        }
        final sepIdx = compoundKey.indexOf('|');
        final keyScope = sepIdx >= 0 ? compoundKey.substring(0, sepIdx) : '';
        final pid = sepIdx >= 0 ? compoundKey.substring(sepIdx + 1) : compoundKey;
        final matched =
            keyScope == activeScope && _presetSnapshotMatches(snap, pid, want);
        if (matched || expired(until)) {
          _pendingPresetToggles.remove(compoundKey);
          _confirmedPresetUntil.remove(compoundKey);
        }
      }
    }

    if (_confirmedBroadcastUntil != null) {
      final until = _confirmedBroadcastUntil!;
      final want = _pendingBroadcastToggle;
      if (want == null) {
        _confirmedBroadcastUntil = null;
      } else {
        final bool matched;
        if (snap.session.isActive) {
          final targetSid = _pendingBroadcastSessionId;
          final effectiveTargetSid =
              (targetSid != null && targetSid.isNotEmpty)
                  ? targetSid
                  : (snap.session.sessionId.isNotEmpty
                      ? snap.session.sessionId
                      : null);
          if (want) {
            matched = snap.broadcastRelay.enabled &&
                (effectiveTargetSid == null ||
                    snap.broadcastRelay.ownerSessionId == null ||
                    snap.broadcastRelay.ownerSessionId == effectiveTargetSid);
          } else {
            matched = !snap.broadcastRelay.enabled ||
                (effectiveTargetSid != null &&
                    snap.broadcastRelay.ownerSessionId != null &&
                    snap.broadcastRelay.ownerSessionId != effectiveTargetSid);
          }
        } else {
          final activeRoom = snap.activeRoom;
          matched = activeRoom != null
              ? activeRoom.broadcastRelay == want
              : snap.broadcastRelay.enabled == want;
        }
        if (matched || expired(until)) {
          _pendingBroadcastToggle = null;
          _pendingBroadcastSessionId = null;
          _confirmedBroadcastUntil = null;
        }
      }
    }

    if (_confirmedAdapterUntil.isNotEmpty) {
      for (final id in _confirmedAdapterUntil.keys.toList()) {
        final until = _confirmedAdapterUntil[id]!;
        final want = _pendingAdapterToggles[id];
        if (want == null) {
          _confirmedAdapterUntil.remove(id);
          _pendingAdapterSessionIds.remove(id);
          continue;
        }
        final bool matched;
        if (snap.session.isActive) {
          AdapterSummary? adapter;
          for (final a in snap.adapters) {
            if (a.id == id) {
              adapter = a;
              break;
            }
          }
          final targetSid = _pendingAdapterSessionIds[id] ??
              (snap.session.sessionId.isNotEmpty
                  ? snap.session.sessionId
                  : null);
          if (adapter != null) {
            matched = want
                ? (adapter.enabled &&
                    (targetSid == null ||
                        adapter.ownerSessionId == null ||
                        adapter.ownerSessionId == targetSid))
                : (!adapter.enabled ||
                    (targetSid != null &&
                        adapter.ownerSessionId != null &&
                        adapter.ownerSessionId != targetSid));
          } else if (id == 'civ6') {
            matched = want
                ? (snap.civ6.enabled &&
                    (targetSid == null ||
                        snap.civ6.ownerSessionId == null ||
                        snap.civ6.ownerSessionId == targetSid))
                : (!snap.civ6.enabled ||
                    (targetSid != null &&
                        snap.civ6.ownerSessionId != null &&
                        snap.civ6.ownerSessionId != targetSid));
          } else {
            matched = false;
          }
        } else if (id == 'civ6') {
          final activeRoom = snap.activeRoom;
          matched = activeRoom != null
              ? activeRoom.civ6Addon == want
              : snap.civ6.enabled == want;
        } else {
          matched = false;
        }
        if (matched || expired(until)) {
          _pendingAdapterToggles.remove(id);
          _pendingAdapterSessionIds.remove(id);
          _confirmedAdapterUntil.remove(id);
        }
      }
    }

    if (_confirmedSelectRoomUntil != null) {
      final until = _confirmedSelectRoomUntil!;
      final want = _pendingSelectRoomId;
      if (want == null) {
        _confirmedSelectRoomUntil = null;
      } else if (snap.activeRoomId == want || expired(until)) {
        _pendingSelectRoomId = null;
        _confirmedSelectRoomUntil = null;
      }
    }

    if (_confirmedFocusSessionUntil != null) {
      final until = _confirmedFocusSessionUntil!;
      final want = _pendingFocusSessionId;
      if (want == null) {
        _confirmedFocusSessionUntil = null;
      } else if (snap.focusedSessionId == want || expired(until)) {
        _pendingFocusSessionId = null;
        _confirmedFocusSessionUntil = null;
      }
    }
  }

  AppSnapshot _overlayOptimisticSwitches(AppSnapshot snap) {
    var result = snap;
    final serverScope = _presetScopeKey(snap);
    // Apply pending room/session focus switches FIRST so downstream preset/broadcast/adapter
    // overlays evaluate against the new target scope, and hide stale previous-room port forwards
    // until the server confirms the newly focused room's own rules.
    if (_pendingSelectRoomId != null &&
        result.rooms.any((r) => r.id == _pendingSelectRoomId)) {
      result = result.copyWith(activeRoomId: _pendingSelectRoomId);
    }
    if (_pendingFocusSessionId != null) {
      for (final e in result.sessions) {
        if (e.sessionId == _pendingFocusSessionId) {
          final hasRoomId = e.roomId != null && e.roomId!.isNotEmpty;
          result = result.copyWith(
            focusedSessionId: e.sessionId,
            session: e.session,
            peers: e.peers,
            activeRoomId:
                (_pendingSelectRoomId == null && hasRoomId) ? e.roomId : null,
            clearActiveRoomId: _pendingSelectRoomId == null && !hasRoomId,
          );
          break;
        }
      }
    }
    if (_presetScopeKey(result) != serverScope) {
      result = result.copyWith(portForwards: const []);
    }
    if (_pendingRelayToggles.isNotEmpty) {
      result = result.copyWith(
        relays: result.relays
            .map(
              (r) => _pendingRelayToggles.containsKey(r.id)
                  ? r.copyWith(enabled: _pendingRelayToggles[r.id])
                  : r,
            )
            .toList(),
      );
    }
    if (_pendingPresetToggles.isNotEmpty) {
      final activeScope = _presetScopeKey(result);
      final nextForwards = [...result.portForwards];
      for (final entry in _pendingPresetToggles.entries) {
        final sepIdx = entry.key.indexOf('|');
        final keyScope = sepIdx >= 0 ? entry.key.substring(0, sepIdx) : '';
        if (keyScope != activeScope) continue;
        final pid = sepIdx >= 0 ? entry.key.substring(sepIdx + 1) : entry.key;
        final desired = entry.value;
        if (!desired) {
          nextForwards.removeWhere((r) => r.presetId == pid);
        } else if (!nextForwards.any((r) => r.enabled && r.presetId == pid)) {
          GamePreset? preset;
          for (final p in _presets) {
            if (p.id == pid) {
              preset = p;
              break;
            }
          }
          if (preset != null) {
            for (final pp in preset.ports) {
              nextForwards.add(
                PortForwardRule(
                  id: 'opt-$pid-${pp.protocol}-${pp.port}',
                  name: '${preset.nameZh} (${pp.label})',
                  protocol: pp.protocol,
                  localPort: pp.port,
                  remotePort: pp.port,
                  enabled: true,
                  presetId: pid,
                ),
              );
            }
          }
        }
      }
      result = result.copyWith(portForwards: nextForwards);
    }
    if (_pendingBroadcastToggle != null) {
      final wantEnable = _pendingBroadcastToggle!;
      final targetSid = _pendingBroadcastSessionId;
      if (result.session.isActive) {
        final effectiveTargetSid =
            (targetSid != null && targetSid.isNotEmpty)
                ? targetSid
                : (result.session.sessionId.isNotEmpty
                    ? result.session.sessionId
                    : null);
        if (wantEnable) {
          result = result.copyWith(
            broadcastRelay: result.broadcastRelay.copyWith(
              enabled: true,
              ownerSessionId: effectiveTargetSid,
            ),
          );
        } else if (effectiveTargetSid == null ||
            result.broadcastRelay.ownerSessionId == null ||
            result.broadcastRelay.ownerSessionId == effectiveTargetSid) {
          result = result.copyWith(
            broadcastRelay: result.broadcastRelay.copyWith(
              enabled: false,
              clearOwnerSessionId: true,
            ),
          );
        }
      } else {
        final activeId = result.activeRoom?.id;
        result = result.copyWith(
          broadcastRelay: result.broadcastRelay.copyWith(
            enabled: wantEnable,
            clearOwnerSessionId: !wantEnable,
          ),
          rooms: activeId == null
              ? result.rooms
              : result.rooms
                  .map(
                    (r) => r.id == activeId
                        ? r.copyWith(broadcastRelay: wantEnable)
                        : r,
                  )
                  .toList(),
        );
      }
    }
    if (_pendingAdapterToggles.isNotEmpty) {
      final wantCiv6 = _pendingAdapterToggles['civ6'];
      final civ6TargetSid = _pendingAdapterSessionIds['civ6'] ??
          (result.session.sessionId.isNotEmpty
              ? result.session.sessionId
              : null);
      if (result.session.isActive) {
        result = result.copyWith(
          adapters: result.adapters.map((a) {
            if (!_pendingAdapterToggles.containsKey(a.id)) return a;
            final want = _pendingAdapterToggles[a.id]!;
            final sid = _pendingAdapterSessionIds[a.id] ?? civ6TargetSid;
            if (want) {
              return a.copyWith(enabled: true, ownerSessionId: sid);
            }
            if (sid == null ||
                a.ownerSessionId == null ||
                a.ownerSessionId == sid) {
              return a.copyWith(enabled: false, clearOwnerSessionId: true);
            }
            return a;
          }).toList(),
          civ6: wantCiv6 == null
              ? result.civ6
              : (wantCiv6
                  ? result.civ6.copyWith(
                      enabled: true,
                      ownerSessionId: civ6TargetSid,
                    )
                  : ((civ6TargetSid == null ||
                          result.civ6.ownerSessionId == null ||
                          result.civ6.ownerSessionId == civ6TargetSid)
                      ? result.civ6.copyWith(
                          enabled: false,
                          clearOwnerSessionId: true,
                        )
                      : result.civ6)),
        );
      } else if (wantCiv6 != null) {
        final activeId = result.activeRoom?.id;
        result = result.copyWith(
          rooms: activeId == null
              ? result.rooms
              : result.rooms
                  .map(
                    (r) => r.id == activeId
                        ? r.copyWith(civ6Addon: wantCiv6)
                        : r,
                  )
                  .toList(),
        );
      }
    }
    return result;
  }

  void _reapplyOptimisticFromServer() {
    _pruneConfirmedOptimistic(_lastServerSnapshot);
    final now = DateTime.now();
    if (_confirmedSettingsUntil != null &&
        now.isAfter(_confirmedSettingsUntil!)) {
      _confirmedSettingsUntil = null;
    }
    final settingsConfirmed =
        _confirmedSettingsUntil != null &&
        !now.isAfter(_confirmedSettingsUntil!);
    final preservedSettings =
        (_pendingOfflineSettings != null ||
                _settingsWritesInFlight > 0 ||
                settingsConfirmed)
            ? _snapshot.settings
            : _lastServerSnapshot.settings;
    final preservedUpdateInfo =
        _lastServerSnapshot.updateInfo ?? _snapshot.updateInfo;
    _snapshot = _overlayOptimisticSwitches(
      _lastServerSnapshot.copyWith(
        settings: preservedSettings,
        updateInfo: preservedUpdateInfo,
        recentLogs: _logs.isEmpty ? _lastServerSnapshot.recentLogs : _logs,
      ),
    );
  }

  void _applyIncomingSnapshot(
    AppSnapshot snap, {
    required bool allowNotifications,
  }) {
    final wasConnected = _snapshot.session.isConnected;
    _lastServerSnapshot = snap;
    _pruneConfirmedOptimistic(snap);
    _reapplyOptimisticFromServer();
    // Avoid letting an already-in-flight snapshot repopulate logs immediately after clearLogs()
    final recentlyCleared = _logsClearedAtUtc != null &&
        DateTime.now().toUtc().difference(_logsClearedAtUtc!) <
            const Duration(milliseconds: 1200);
    if (!recentlyCleared || snap.recentLogs.isEmpty) {
      if (snap.recentLogs.isEmpty) {
        _logs = const [];
      } else {
        final mergedById = <int, LogEntry>{
          for (final e in snap.recentLogs) e.id: e,
        };
        var maxServerLogId = snap.recentLogs.first.id;
        for (final e in snap.recentLogs) {
          if (e.id > maxServerLogId) maxServerLogId = e.id;
        }
        for (final e in _logs) {
          if (e.id > maxServerLogId) {
            mergedById[e.id] = e;
          }
        }
        final mergedList = mergedById.values.toList()
          ..sort((a, b) => a.id.compareTo(b.id));
        _logs = mergedList.length > 200
            ? mergedList.sublist(mergedList.length - 200)
            : mergedList;
      }
      _invalidateMergedLogs();
    }

    _syncAndroidVpnState(snap);

    if (!snap.session.isConnected) {
      _peerBaselineSessionKey = null;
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

    // Scope peer diff baseline to the focused session (`sessionId:engineGeneration`) so switching
    // focus between two live rooms never triggers false join/leave toasts or chimes!
    final sessionKey =
        '${snap.session.sessionId}:${snap.session.engineGeneration}';
    if (!wasConnected ||
        _connectedAtUtc == null ||
        _peerBaselineSessionKey != sessionKey) {
      _peerBaselineSessionKey = sessionKey;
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
    _wsGeneration++;
    final sub = _wsSub;
    _wsSub = null;
    if (sub != null) {
      unawaited(sub.cancel());
    }
    _coreConnected = false;
    _clearOptimisticSwitchState();
    _reapplyOptimisticFromServer();
    notifyListeners();
    _scheduleReconnect();
  }

  void _scheduleReconnect() {
    if (_disposed || _shuttingDown) return;
    _reconnectTimer?.cancel();
    _reconnectTimer = Timer(const Duration(seconds: 3), () {
      if (_disposed || _shuttingDown) return;
      // Always route auto-reconnect through guarded `init(silent: true)` so manual retries and
      // timer callbacks never race, without flashing the primary FAB busy every 3 seconds.
      unawaited(init(silent: true));
    });
  }

  // ==================== Primary FAB & Mode Switching ====================

  Future<void> toggleConnection() async {
    if (_snapshot.session.isActive) {
      final sid = _snapshot.session.sessionId;
      await stopSession(sessionId: sid.isNotEmpty ? sid : null);
    } else if (_snapshot.activeRoom != null) {
      // Always pass the visible selected roomId explicitly so clicking FAB right after an
      // optimistic `selectRoom(B)` can never start the previous room A.
      await startActiveRoom(roomId: _snapshot.activeRoom!.id);
    } else {
      await startQuickTemporaryHost();
    }
  }

  Future<void> startActiveRoom({String? roomId, bool concurrent = false}) async {
    _enterBusy(BusyAction.starting);
    notifyListeners();
    try {
      await _client.startActiveRoom(roomId: roomId, concurrent: concurrent);
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  Future<void> stopSession({
    String? sessionId,
    bool stopAll = false,
    int? expectedGeneration,
  }) async {
    _enterBusy(BusyAction.stopping);
    notifyListeners();
    try {
      await _client.stopSession(
        sessionId: sessionId,
        stopAll: stopAll,
        expectedGeneration: expectedGeneration,
      );
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  Future<void> focusSession(String sessionId) async {
    final myRev = ++_focusSessionRev;
    _pendingFocusSessionId = sessionId;
    _confirmedFocusSessionUntil = null;
    _reapplyOptimisticFromServer();
    notifyListeners();
    try {
      await _client.focusSession(sessionId);
      if (_focusSessionRev == myRev) {
        _confirmedFocusSessionUntil =
            DateTime.now().add(_optimisticConfirmWindow);
        _pruneConfirmedOptimistic(_lastServerSnapshot);
      }
    } catch (_) {
      if (_focusSessionRev == myRev) {
        _pendingFocusSessionId = null;
        _confirmedFocusSessionUntil = null;
        _reapplyOptimisticFromServer();
        notifyListeners();
      }
      rethrow;
    }
  }

  /// Switch between `tun` and `no_tun`, automatically restarting EasyTier if running.
  Future<bool> switchNetworkMode(String mode, {String? sessionId}) async {
    _enterBusy(BusyAction.switching);
    notifyListeners();
    try {
      return await _client.switchNetworkMode(mode, sessionId: sessionId);
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  /// Hot-reload one specific live session without disturbing sibling concurrent rooms.
  Future<void> restartSession(
    String sessionId, {
    int? expectedGeneration,
  }) async {
    _enterBusy(BusyAction.switching);
    notifyListeners();
    try {
      await _client.restartSession(
        sessionId,
        expectedGeneration: expectedGeneration,
      );
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  // ==================== Rooms & Rich Invites ====================

  Future<RoomProfile> createQuickRoom({String? label, String? mode}) =>
      _client.createQuickRoom(
        label: label,
        mode: mode ?? 'tun',
      );

  Future<void> switchActiveRoleToClient({String? sessionId}) async {
    _enterBusy(BusyAction.switching);
    notifyListeners();
    try {
      await _client.switchActiveRoleToClient(sessionId: sessionId);
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  Future<void> setSessionForceRelay(
    bool forceRelay, {
    String? sessionId,
  }) async {
    _enterBusy(BusyAction.switching);
    notifyListeners();
    try {
      await _client.setSessionForceRelay(forceRelay, sessionId: sessionId);
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  Future<void> toggleAdapter(
    String adapterId,
    bool enable, {
    String? targetHostIp,
    String? sessionId,
  }) async {
    final myRev = (_adapterToggleRev[adapterId] ?? 0) + 1;
    _adapterToggleRev[adapterId] = myRev;
    _pendingAdapterToggles[adapterId] = enable;
    _pendingAdapterSessionIds[adapterId] = sessionId ??
        (_snapshot.session.sessionId.isNotEmpty
            ? _snapshot.session.sessionId
            : null);
    _confirmedAdapterUntil.remove(adapterId);
    _reapplyOptimisticFromServer();
    notifyListeners();
    try {
      await _client.toggleAdapter(
        adapterId: adapterId,
        enable: enable,
        targetHostIp: targetHostIp,
        sessionId: sessionId,
      );
      if (_adapterToggleRev[adapterId] == myRev) {
        _confirmedAdapterUntil[adapterId] =
            DateTime.now().add(_optimisticConfirmWindow);
        _pruneConfirmedOptimistic(_lastServerSnapshot);
      }
    } catch (_) {
      if (_adapterToggleRev[adapterId] == myRev) {
        _pendingAdapterToggles.remove(adapterId);
        _pendingAdapterSessionIds.remove(adapterId);
        _confirmedAdapterUntil.remove(adapterId);
        _reapplyOptimisticFromServer();
        notifyListeners();
      }
      rethrow;
    }
  }

  Future<String> runAdapterAction(
    String adapterId,
    String action, {
    String? targetHostIp,
    String? sessionId,
  }) =>
      _client.runAdapterAction(
        adapterId: adapterId,
        action: action,
        targetHostIp: targetHostIp,
        sessionId: sessionId,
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
    } catch (e) {
      addLocalClientLog('warn', '打开目录失败 ($dirPath): $e');
    }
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
    bool broadcastRelay = false,
    List<int> broadcastPorts = const [],
    List<String> gamePresets = const [],
    String? hostVirtualIp,
    String? localVirtualIp,
    List<ProxyNetworkRule> proxyNetworks = const [],
    List<String> acceptRoutes = const [],
    bool allowWolRelay = false,
    bool wolWhitelistOnly = false,
    List<WolDevice> wolDevices = const [],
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
        broadcastRelay: broadcastRelay,
        broadcastPorts: broadcastPorts,
        gamePresets: gamePresets,
        hostVirtualIp: hostVirtualIp,
        localVirtualIp: localVirtualIp,
        proxyNetworks: proxyNetworks,
        acceptRoutes: acceptRoutes,
        allowWolRelay: allowWolRelay,
        wolWhitelistOnly: wolWhitelistOnly,
        wolDevices: wolDevices,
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
      broadcastRelay: broadcastRelay,
      broadcastPorts: broadcastPorts,
      gamePresets: gamePresets,
      hostVirtualIp: hostVirtualIp,
      localVirtualIp: localVirtualIp,
      proxyNetworks: proxyNetworks,
      acceptRoutes: acceptRoutes,
      allowWolRelay: allowWolRelay,
      wolWhitelistOnly: wolWhitelistOnly,
      wolDevices: wolDevices,
    );
  }

  Future<RoomProfile> updateRoomWolDevices({
    required String id,
    required List<WolDevice> wolDevices,
  }) async {
    return _client.updateRoomWolDevices(id: id, wolDevices: wolDevices);
  }

  /// Downgrades a room profile to driver-free `no_tun` mode (used when Windows UAC is unavailable/cancelled).
  Future<void> downgradeRoomToNoTun({String? roomId}) async {
    RoomProfile? target;
    if (roomId != null) {
      for (final r in _snapshot.rooms) {
        if (r.id == roomId) {
          target = r;
          break;
        }
      }
      if (target == null) {
        // Newly created room may not have arrived over WS yet; refresh snapshot once before giving up.
        try {
          final fresh = await _client.fetchSnapshot();
          for (final r in fresh.rooms) {
            if (r.id == roomId) {
              target = r;
              break;
            }
          }
        } catch (e) {
          addLocalClientLog('warn', '刷新快照以查找目标房间失败: $e');
        }
      }
      // Never silently fall back to an unrelated `activeRoom` when an explicit `roomId` was requested.
      if (target == null) {
        throw Exception('未找到目标房间配置，已取消降级以防误改其他房间');
      }
    } else {
      target = activeRoom;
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
      broadcastRelay: target.broadcastRelay,
      broadcastPorts: target.broadcastPorts,
      gamePresets: target.gamePresets,
      hostVirtualIp: target.hostVirtualIp,
      localVirtualIp: target.localVirtualIp,
      proxyNetworks: target.proxyNetworks,
      acceptRoutes: target.acceptRoutes,
      allowWolRelay: target.allowWolRelay,
      wolWhitelistOnly: target.wolWhitelistOnly,
      wolDevices: target.wolDevices,
    );
  }

  Future<void> selectRoom(String id) async {
    final myRev = ++_selectRoomRev;
    _pendingSelectRoomId = id;
    _confirmedSelectRoomUntil = null;
    _reapplyOptimisticFromServer();
    notifyListeners();
    try {
      await _client.selectRoom(id);
      if (_selectRoomRev == myRev) {
        _confirmedSelectRoomUntil =
            DateTime.now().add(_optimisticConfirmWindow);
        _pruneConfirmedOptimistic(_lastServerSnapshot);
      }
    } catch (_) {
      if (_selectRoomRev == myRev) {
        _pendingSelectRoomId = null;
        _confirmedSelectRoomUntil = null;
        _reapplyOptimisticFromServer();
        notifyListeners();
      }
      rethrow;
    }
  }

  Future<void> deleteRoom(String id) => _client.deleteRoom(id);

  Future<RotateRoomSecretResult> rotateRoomSecret(String id) async {
    _enterBusy(BusyAction.switching);
    notifyListeners();
    try {
      return await _client.rotateRoomSecret(id);
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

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

  /// Imports a rich invite link: deduplicates by `roomName` (updating existing client room
  /// instead of piling up duplicates). Presets, broadcast relay, and Civ6 are stored
  /// directly on the imported room so they NEVER leak onto unrelated active rooms.
  Future<RoomProfile> importInviteAsRoom(
    InvitePayload payload, {
    required String secretOverride,
  }) async {
    final secret = (payload.roomSecret?.isNotEmpty ?? false)
        ? payload.roomSecret!
        : secretOverride;

    // Deduplicate ONLY when both roomName AND non-empty roomSecret match so an untrusted invite
    // sharing a room name can never inherit local Pro authorizations (subnet routing / WoL / VIP).
    RoomProfile? existing;
    if (secret.isNotEmpty) {
      for (final r in _snapshot.rooms) {
        if (r.roomName == payload.roomName &&
            r.role == 'client' &&
            r.roomSecret == secret) {
          existing = r;
          break;
        }
      }
    }

    final RoomProfile room;
    final importedLabel =
        (payload.label != null && payload.label!.trim().isNotEmpty)
            ? payload.label!.trim()
            : '加入 · ${payload.roomName}';
    if (existing != null) {
      room = await _client.updateRoom(
        id: existing.id,
        label: (payload.label != null && payload.label!.trim().isNotEmpty)
            ? payload.label!.trim()
            : existing.label,
        role: 'client',
        mode: payload.recommendedMode,
        roomName: payload.roomName,
        roomSecret: secret,
        peerUris:
            payload.peerUris.isEmpty ? existing.peerUris : payload.peerUris,
        usePublicRelays: payload.usePublicRelays,
        civ6Addon: payload.civ6AddonSuggested,
        broadcastRelay: payload.broadcastRelay,
        broadcastPorts: payload.broadcastPorts,
        gamePresets: payload.gamePresets,
        hostVirtualIp: payload.hostVirtualIp,
        localVirtualIp: existing.localVirtualIp,
        proxyNetworks: existing.proxyNetworks,
        acceptRoutes: existing.acceptRoutes,
        allowWolRelay: existing.allowWolRelay,
        wolWhitelistOnly: existing.wolWhitelistOnly,
        wolDevices: existing.wolDevices,
      );
    } else {
      room = await _client.createRoom(
        label: importedLabel,
        role: 'client',
        mode: payload.recommendedMode,
        roomName: payload.roomName,
        roomSecret: secret,
        peerUris: payload.peerUris,
        usePublicRelays: payload.usePublicRelays,
        civ6Addon: payload.civ6AddonSuggested,
        broadcastRelay: payload.broadcastRelay,
        broadcastPorts: payload.broadcastPorts,
        gamePresets: payload.gamePresets,
        hostVirtualIp: payload.hostVirtualIp,
      );
    }

    // Also import any custom (non-preset) port forwards embedded in the invite link onto this room.
    for (final cf in payload.customPortForwards) {
      try {
        await _client.addPortForward(
          name: cf.name,
          protocol: cf.protocol,
          localPort: cf.localPort,
          remotePort: cf.remotePort,
          roomId: room.id,
        );
      } catch (e) {
        addLocalClientLog(
          'warn',
          '导入邀请端口转发失败 (${cf.name}): $e',
        );
      }
    }

    // Preset port forwards are now bound strictly per-room on the backend via `gamePresets`
    // inside `createRoom`/`updateRoom` — never mutate unrelated active rooms here.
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
    bool broadcastRelay = false,
    List<int> broadcastPorts = const [],
    bool civ6Addon = false,
    bool concurrent = false,
    List<String> gamePresets = const [],
    String? label,
    bool? usePublicRelays,
    List<InvitePortForward> customPortForwards = const [],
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
      broadcastRelay: broadcastRelay,
      broadcastPorts: broadcastPorts,
      civ6Addon: civ6Addon,
      concurrent: concurrent,
      label: label,
      gamePresets: gamePresets,
      usePublicRelays: usePublicRelays,
      customPortForwards: customPortForwards,
    );
  }

  Future<String> pokePeer({
    required String targetIp,
    String? sessionId,
  }) {
    return _client.pokePeer(targetIp: targetIp, sessionId: sessionId);
  }

  Future<String> wakeWolDevice({
    required String mac,
    String? relayIp,
    String? sessionId,
  }) {
    return _client.wakeWolDevice(
      mac: mac,
      relayIp: relayIp,
      sessionId: sessionId,
    );
  }

  Future<List<String>> fetchLocalSubnets() => _client.fetchLocalSubnets();

  Future<List<ArpNeighbor>> fetchArpNeighbors() => _client.fetchArpNeighbors();

  Future<void> toggleAcceptRoute({
    required String cidr,
    required bool accept,
    String? sessionId,
  }) =>
      _client.toggleAcceptRoute(
        cidr: cidr,
        accept: accept,
        sessionId: sessionId,
      );

  Future<ContinuousPingReport> runContinuousPing({
    required String targetIp,
    int? port,
    int count = 5,
    String? sessionId,
  }) =>
      _client.runContinuousPing(
        targetIp: targetIp,
        port: port,
        count: count,
        sessionId: sessionId,
      );

  /// Joins an invite link directly as a temporary (ephemeral) session WITHOUT cluttering Saved Rooms.
  Future<void> joinInviteTemporary(
    InvitePayload payload, {
    required String secretOverride,
    String? modeOverride,
    bool concurrent = false,
  }) async {
    final secret = (payload.roomSecret?.isNotEmpty ?? false)
        ? payload.roomSecret!
        : secretOverride;
    final effectiveMode = modeOverride ?? payload.recommendedMode;

    // Temporary session presets/port-forwards are scoped strictly inside `startTemporarySession`
    // via `gamePresets` so joining an invite never pollutes saved rooms' port forwards.
    _enterBusy(BusyAction.starting);
    notifyListeners();
    try {
      await startTemporarySession(
        role: 'client',
        roomName: payload.roomName,
        roomSecret: secret,
        mode: effectiveMode,
        peerUris: payload.peerUris,
        hostVirtualIp: payload.hostVirtualIp,
        broadcastRelay: payload.broadcastRelay,
        broadcastPorts: payload.broadcastPorts,
        civ6Addon: payload.civ6AddonSuggested,
        concurrent: concurrent,
        gamePresets: payload.gamePresets,
        label: payload.label,
        usePublicRelays: payload.usePublicRelays,
        customPortForwards: payload.customPortForwards,
      );
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  /// Starts a throwaway random Host room without saving it to Saved Rooms.
  Future<void> startQuickTemporaryHost({
    String? mode,
    bool concurrent = false,
  }) async {
    _enterBusy(BusyAction.starting);
    notifyListeners();
    try {
      await _client.startQuickTemporaryHost(mode: mode, concurrent: concurrent);
    } finally {
      _leaveBusy();
      notifyListeners();
    }
  }

  /// Bookmarks the currently running temporary session into Saved Rooms.
  Future<RoomProfile> saveCurrentSessionAsRoom({
    String? label,
    String? sessionId,
  }) async {
    return _client.saveCurrentSessionAsRoom(
      label: label,
      sessionId: sessionId,
    );
  }

  // ==================== Relays ====================

  Future<void> addRelay({
    required String name,
    required String uri,
    String notes = '',
  }) =>
      _client.addRelay(name: name, uri: uri, notes: notes);

  Future<RelayNode> updateRelay({
    required String id,
    required String name,
    required String uri,
    String notes = '',
  }) =>
      _client.updateRelay(id: id, name: name, uri: uri, notes: notes);

  Future<void> removeRelay(String id) => _client.removeRelay(id);

  Future<RelayNode> toggleRelay(String id, bool enabled) async {
    final myRev = (_relayToggleRev[id] ?? 0) + 1;
    _relayToggleRev[id] = myRev;
    _pendingRelayToggles[id] = enabled;
    _confirmedRelayUntil.remove(id);
    _reapplyOptimisticFromServer();
    notifyListeners();
    try {
      final result = await _client.toggleRelay(id, enabled);
      if (_relayToggleRev[id] == myRev) {
        _confirmedRelayUntil[id] =
            DateTime.now().add(_optimisticConfirmWindow);
        _pruneConfirmedOptimistic(_lastServerSnapshot);
      }
      return result;
    } catch (_) {
      if (_relayToggleRev[id] == myRev) {
        _pendingRelayToggles.remove(id);
        _confirmedRelayUntil.remove(id);
        _reapplyOptimisticFromServer();
        notifyListeners();
      }
      rethrow;
    }
  }

  Future<RelayNode> pingRelay(String id) => _client.pingRelay(id);

  Future<void> pingAllRelays() => _client.pingAllRelays();

  Future<void> syncPublicRelays() => _client.syncPublicRelays();

  // ==================== Games & Add-ons ====================

  Future<void> toggleGamePreset(
    GamePreset preset,
    bool enable, {
    String? roomId,
    String? sessionId,
  }) async {
    String? targetRoomId = roomId;
    String? targetSessionId = sessionId;
    if (targetRoomId != null && targetRoomId.isEmpty) targetRoomId = null;
    if (targetSessionId != null && targetSessionId.isEmpty) {
      targetSessionId = null;
    }
    if (targetSessionId != null) {
      var resolved = false;
      for (final entry in _snapshot.sessions) {
        if (entry.sessionId != targetSessionId) continue;
        resolved = true;
        if (targetRoomId == null) {
          final rid = entry.roomId ?? entry.session.roomId;
          if (rid != null && rid.isNotEmpty) targetRoomId = rid;
        }
        break;
      }
      if (!resolved &&
          _snapshot.session.isActive &&
          _snapshot.session.sessionId == targetSessionId &&
          targetRoomId == null) {
        final rid = _snapshot.session.roomId;
        if (rid != null && rid.isNotEmpty) targetRoomId = rid;
      }
    } else if (_snapshot.session.isActive) {
      if (targetRoomId == null) {
        final rid = _snapshot.session.roomId;
        if (rid != null && rid.isNotEmpty) {
          targetRoomId = rid;
        } else if (_snapshot.session.sessionId.isNotEmpty) {
          targetSessionId = _snapshot.session.sessionId;
        }
      }
    }
    final scopeKey = _presetScopeKey(
      _snapshot,
      roomId: targetRoomId,
      sessionId: targetSessionId,
    );
    final toggleKey = _makePresetToggleKey(scopeKey, preset.id);
    final myRev = (_presetToggleRev[toggleKey] ?? 0) + 1;
    _presetToggleRev[toggleKey] = myRev;
    _pendingPresetToggles[toggleKey] = enable;
    _confirmedPresetUntil.remove(toggleKey);
    _reapplyOptimisticFromServer();
    notifyListeners();
    try {
      await _client.toggleGamePreset(
        presetId: preset.id,
        enable: enable,
        roomId: targetRoomId,
        sessionId: targetSessionId,
      );
      if (_presetToggleRev[toggleKey] == myRev) {
        _confirmedPresetUntil[toggleKey] =
            DateTime.now().add(_optimisticConfirmWindow);
        _pruneConfirmedOptimistic(_lastServerSnapshot);
      }
    } catch (_) {
      if (_presetToggleRev[toggleKey] == myRev) {
        _pendingPresetToggles.remove(toggleKey);
        _confirmedPresetUntil.remove(toggleKey);
        _reapplyOptimisticFromServer();
        notifyListeners();
      }
      rethrow;
    }
  }

  Future<void> addPortForward({
    required String name,
    required String protocol,
    required int localPort,
    required int remotePort,
    String? presetId,
    String? remoteIp,
    String? roomId,
  }) =>
      _client.addPortForward(
        name: name,
        protocol: protocol,
        localPort: localPort,
        remotePort: remotePort,
        presetId: presetId,
        remoteIp: remoteIp,
        roomId: roomId,
      );

  Future<void> removePortForward(String id) => _client.removePortForward(id);

  Future<void> toggleBroadcastRelay(
    bool enable, {
    List<int>? ports,
    String? sessionId,
  }) async {
    final myRev = ++_broadcastToggleRev;
    _pendingBroadcastToggle = enable;
    _pendingBroadcastSessionId = sessionId ??
        (_snapshot.session.sessionId.isNotEmpty
            ? _snapshot.session.sessionId
            : null);
    _confirmedBroadcastUntil = null;
    _reapplyOptimisticFromServer();
    notifyListeners();
    try {
      await _client.toggleBroadcastRelay(
        enable: enable,
        ports: ports,
        sessionId: sessionId,
      );
      if (_broadcastToggleRev == myRev) {
        _confirmedBroadcastUntil =
            DateTime.now().add(_optimisticConfirmWindow);
        _pruneConfirmedOptimistic(_lastServerSnapshot);
      }
    } catch (_) {
      if (_broadcastToggleRev == myRev) {
        _pendingBroadcastToggle = null;
        _pendingBroadcastSessionId = null;
        _confirmedBroadcastUntil = null;
        _reapplyOptimisticFromServer();
        notifyListeners();
      }
      rethrow;
    }
  }

  Future<void> toggleCiv6Addon(
    bool enable, {
    String? targetHostIp,
    String? sessionId,
  }) =>
      toggleAdapter(
        'civ6',
        enable,
        targetHostIp: targetHostIp,
        sessionId: sessionId,
      );

  Future<String> probeCiv6({String? targetHostIp, String? sessionId}) =>
      _client.probeCiv6(targetHostIp: targetHostIp, sessionId: sessionId);

  Future<void> runDiagnostics() async {
    _enterBusy();
    notifyListeners();
    try {
      await _client.runDiagnostics();
    } finally {
      _leaveBusy();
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
    if (_checkingUpdate && _snapshot.updateInfo != null) {
      return _snapshot.updateInfo!;
    }
    _checkingUpdate = true;
    notifyListeners();
    try {
      final info = await _client.checkUpdate();
      _lastServerSnapshot = _lastServerSnapshot.copyWith(updateInfo: info);
      _snapshot = _snapshot.copyWith(updateInfo: info, recentLogs: _logs);
      notifyListeners();
      return info;
    } finally {
      _checkingUpdate = false;
      notifyListeners();
    }
  }

  Future<ApplyUpdateResponse> applyUpdate() async {
    if (_applyingUpdate) {
      throw CoreApiException('正在下载更新中，请勿重复点击');
    }
    _applyingUpdate = true;
    _updateProgress = const UpdateProgress(stage: 'racing');
    notifyListeners();
    try {
      return await _client.applyUpdate();
    } finally {
      _applyingUpdate = false;
      _updateProgress = null;
      notifyListeners();
    }
  }

  Future<bool> openExternalUrl(String url) async {
    final trimmed = url.trim();
    if (!trimmed.startsWith('https://')) {
      return false;
    }
    try {
      if (Platform.isAndroid) {
        return await AndroidBridge.instance.openUrl(trimmed);
      } else if (Platform.isWindows) {
        await Process.start(
          'rundll32',
          ['url.dll,FileProtocolHandler', trimmed],
          runInShell: false,
        );
        return true;
      } else if (Platform.isMacOS) {
        await Process.start('open', [trimmed], runInShell: false);
        return true;
      } else if (Platform.isLinux) {
        await Process.start('xdg-open', [trimmed], runInShell: false);
        return true;
      }
      return false;
    } catch (_) {
      return false;
    }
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

  Future<AutoStartStatus> configureAutoStart({
    required bool enabled,
    required bool silent,
    bool headless = false,
    required List<String> roomIds,
    bool preferElevated = false,
  }) async {
    // Serialize with `_settingsWriteChain` so an in-flight `updateSettings()` PUT or offline
    // replay can never race and overwrite `auto_start_room_ids`.
    final op = _settingsWriteChain.then((_) async {
      _settingsWritesInFlight++;
      try {
        final status = await _client.configureAutoStart(
          enabled: enabled,
          silent: silent,
          headless: headless,
          roomIds: roomIds,
          preferElevated: preferElevated,
        );
        final updatedSettings = _snapshot.settings.copyWith(
          autoStartOnBoot: status.enabled,
          autoStartSilent: silent,
          autoStartHeadless: headless,
          autoStartRoomIds: roomIds,
        );
        _lastServerSnapshot = _lastServerSnapshot.copyWith(
          autoStart: status,
          settings: updatedSettings,
        );
        _confirmedSettingsUntil =
            DateTime.now().add(_optimisticConfirmWindow);
        _snapshot = _snapshot.copyWith(
          autoStart: status,
          settings: updatedSettings,
          recentLogs: _logs,
        );
        notifyListeners();
        return status;
      } finally {
        _settingsWritesInFlight =
            _settingsWritesInFlight > 0 ? _settingsWritesInFlight - 1 : 0;
      }
    });
    _settingsWriteChain = op.then<void>((_) {}).catchError((Object e) {
      addLocalClientLog('warn', '配置开机自启失败: $e');
    });
    return await op;
  }

  /// Local disk inspection of `C:\ProgramData\LanLink\service\` so missing DLLs (e.g. Packet.dll)
  /// or same-version rc upgrades are detected even when attached to an older service binary.
  ({List<String> missingFiles, bool binaryOutdated})
      inspectLocalWindowsServiceFiles() =>
          _client.inspectLocalWindowsServiceFiles();

  /// Upgrades or repairs an already-installed `LanLinkService` in place using THIS newly bundled
  /// `lanlink-core.exe --upgrade-service`, then hot-attaches to the restarted service.
  Future<String> upgradeOrRepairWindowsService({
    void Function(String step)? onStep,
  }) async {
    final prevHealth = await _client.fetchHealthInfo(
      timeout: const Duration(milliseconds: 500),
    );
    final prevNonce = prevHealth?.bootNonce ?? '';
    onStep?.call('请求管理员权限…');
    final launched = await _client.upgradeWindowsServiceInPlaceWindows();
    if (!launched) {
      throw CoreApiException('已取消管理员授权，服务未修改');
    }
    onStep?.call('更新并重启服务…');
    _wsGeneration++;
    await _wsSub?.cancel();
    await _client.closeWebSocket();

    var sawDown = false;
    var serviceCameUp = false;
    var ok = false;
    try {
      // Wait for the old service to stop and the freshly deployed LanLinkService to come up.
      for (var i = 0; i < 45; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 220));
        final info = await _client.fetchHealthInfo(
          timeout: const Duration(milliseconds: 450),
        );
        if (info == null) {
          sawDown = true;
          continue;
        }
        if (info.runMode == 'service' &&
            (sawDown ||
                (prevNonce.isNotEmpty && info.bootNonce != prevNonce))) {
          serviceCameUp = true;
          break;
        }
      }
      onStep?.call('重新挂载服务…');
      ok = await _client.ensureDaemonRunning();
      if (ok) {
        final synced = await _syncInitialData();
        if (synced) {
          unawaited(_connectWsLoop());
        } else {
          _scheduleReconnect();
        }
      } else {
        _coreConnected = false;
        _scheduleReconnect();
        notifyListeners();
      }
    } catch (e) {
      addLocalClientLog('error', '服务升级后重连异常: $e');
      _coreConnected = false;
      _scheduleReconnect();
      notifyListeners();
      rethrow;
    }
    if (!ok ||
        !serviceCameUp ||
        _client.attachedCoreMode != 'service' ||
        !_coreConnected) {
      throw CoreApiException('服务升级或重启未确认完成，请在设置中检查服务状态后重试');
    }
    return 'Windows 系统服务已同步更新并恢复运行';
  }

  /// Installs or upgrades `LanLinkService` on Windows and seamlessly hot-attaches to it.
  Future<String> installWindowsService({
    List<String>? autoStartRoomIds,
    void Function(String step)? onStep,
  }) async {
    onStep?.call('部署服务文件…');
    final res = await _client.installWindowsService(
      autoStartRoomIds: autoStartRoomIds,
    );
    final msg = (res['message'] as String?) ?? 'Windows 系统服务已安装';
    final needsHandoff = (res['needs_handoff'] as bool?) ?? false;
    if (needsHandoff) {
      onStep?.call('切换后台服务…');
      _wsGeneration++;
      await _wsSub?.cancel();
      await _client.closeWebSocket();
      // Wait for old managed core to exit and SCM to bring up LanLinkService, then hot-attach!
      var sawService = false;
      for (var i = 0; i < 36; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 200));
        final info = await _client.fetchHealthInfo(
          timeout: const Duration(milliseconds: 450),
        );
        if (info != null && info.runMode == 'service') {
          sawService = true;
          break;
        }
      }
      final ok = await _client.ensureDaemonRunning();
      final synced = ok ? await _syncInitialData() : false;
      if (synced) {
        unawaited(_connectWsLoop());
      } else {
        _scheduleReconnect();
      }
      if (!sawService || !ok || !synced || _client.attachedCoreMode != 'service') {
        throw CoreApiException('系统服务已部署但未能成功挂载，请稍后重试或检查服务状态');
      }
    }
    return msg;
  }

  /// Uninstalls `LanLinkService` (syncing rooms back to user dir) and seamlessly returns to portable core.
  Future<String> uninstallWindowsService({
    void Function(String step)? onStep,
  }) async {
    _reconnectTimer?.cancel();
    onStep?.call('停止并卸载服务…');
    final res = await _client.uninstallWindowsService();
    final msg = res['message'] is String
        ? res['message'] as String
        : '已卸载 Windows 系统服务';
    final needsHandoff =
        res['needs_handoff'] is bool ? res['needs_handoff'] as bool : false;
    if (needsHandoff) {
      onStep?.call('恢复便携核心…');
      _wsGeneration++;
      await _wsSub?.cancel();
      await _client.closeWebSocket();
      await _client.resetManagedSessionToken();
      for (var i = 0; i < 36; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 200));
        final info = await _client.fetchHealthInfo(
          timeout: const Duration(milliseconds: 400),
        );
        if (info == null) {
          break;
        }
      }
      await Future<void>.delayed(const Duration(milliseconds: 180));
      final ok = await _client.ensureDaemonRunning();
      final synced = ok ? await _syncInitialData() : false;
      if (synced) {
        unawaited(_connectWsLoop());
      } else {
        _scheduleReconnect();
      }
    }
    return msg;
  }

  Future<void> updateSettings(UserSettings next) async {
    _confirmedSettingsUntil = null;
    final myRev = ++_settingsRevision;
    if (!_coreConnected) {
      final offlineBase = _offlineSettingsBaseline ?? _snapshot.settings;
      _offlineSettingsBaseline = offlineBase;
      _snapshot = _snapshot.copyWith(settings: next, recentLogs: _logs);
      _pendingOfflineSettings = next;
      notifyListeners();
      // Also enqueue onto `_settingsWriteChain` so an edit made right as reconnect begins
      // cannot be silently dropped behind an in-flight replay.
      final op = _settingsWriteChain.then((_) async {
        if (_disposed || _settingsRevision != myRev) return;
        if (_coreConnected) {
          _settingsWritesInFlight++;
          try {
            final merged = _mergeOfflineSettingsDiff(
              _lastServerSnapshot.settings,
              offlineBase,
              next,
            );
            await _client.updateSettings(merged);
            _lastServerSnapshot =
                _lastServerSnapshot.copyWith(settings: merged);
            if (_settingsRevision == myRev) {
              _pendingOfflineSettings = null;
              _offlineSettingsBaseline = null;
              _confirmedSettingsUntil =
                  DateTime.now().add(_optimisticConfirmWindow);
              _snapshot = _snapshot.copyWith(
                settings: merged,
                recentLogs: _logs,
              );
              notifyListeners();
            }
          } finally {
            _settingsWritesInFlight =
                _settingsWritesInFlight > 0 ? _settingsWritesInFlight - 1 : 0;
          }
        } else {
          _pendingOfflineSettings = next;
        }
      });
      _settingsWriteChain = op.catchError((Object e) {
        addLocalClientLog('warn', '离线转在线保存设置失败: $e');
      });
      return;
    }
    _snapshot = _snapshot.copyWith(settings: next, recentLogs: _logs);
    notifyListeners();
    _settingsWritesInFlight++;
    // Serialize settings writes so older requests never land after newer edits on the core.
    final op = _settingsWriteChain.then((_) async {
      if (_disposed || _settingsRevision != myRev) {
        return;
      }
      if (!_coreConnected) {
        _offlineSettingsBaseline ??= _lastServerSnapshot.settings;
        _pendingOfflineSettings = next;
        return;
      }
      await _client.updateSettings(next);
      _lastServerSnapshot = _lastServerSnapshot.copyWith(settings: next);
      if (_settingsRevision == myRev) {
        _pendingOfflineSettings = null;
        _offlineSettingsBaseline = null;
        _confirmedSettingsUntil =
            DateTime.now().add(_optimisticConfirmWindow);
        _snapshot = _snapshot.copyWith(settings: next, recentLogs: _logs);
        notifyListeners();
      }
    });
    _settingsWriteChain = op.catchError((Object e) {
      addLocalClientLog('warn', '保存设置失败: $e');
    });
    try {
      await op;
    } catch (_) {
      // Only rollback if no newer edit has superseded this write.
      if (_settingsRevision == myRev) {
        if (!_coreConnected) {
          _offlineSettingsBaseline ??= _lastServerSnapshot.settings;
          _pendingOfflineSettings = next;
        } else {
          _pendingOfflineSettings = null;
          _offlineSettingsBaseline = null;
          _snapshot = _snapshot.copyWith(
            settings: _lastServerSnapshot.settings,
            recentLogs: _logs,
          );
          notifyListeners();
        }
      }
      rethrow;
    } finally {
      _settingsWritesInFlight =
          _settingsWritesInFlight > 0 ? _settingsWritesInFlight - 1 : 0;
    }
  }

  /// Clear on-screen logs (full rolling history remains on disk in `lanlink-core.log`).
  Future<void> clearLogs() async {
    _logsClearedAtUtc = DateTime.now().toUtc();
    _localLogs.clear();
    _globalClientErrors.clear();
    _globalClientErrorsVersion++;
    _logs = const [];
    _invalidateMergedLogs();
    notifyListeners();
    if (_coreConnected) {
      try {
        await _client.clearLogs();
      } catch (e) {
        addLocalClientLog('warn', '清空核心日志失败: $e');
      }
    }
  }

  static final RegExp _inviteUriRe = RegExp(r'lanlink://\S+', caseSensitive: false);
  static final RegExp _transportUriRe = RegExp(
    r'\b(tcp|udp|ws|wss|quic|ring|https?)://(\[[^\]]+\]|[^/\s:"\x27,;\)\]]+)(:\d+)?',
    caseSensitive: false,
  );
  static final RegExp _credentialParamRe = RegExp(
    r'\b(token|secret|password|pass)\s*=\s*("[^"]*"|\x27[^\x27]*\x27|[^\s,;)]+)',
    caseSensitive: false,
  );
  static final RegExp _winUserPathRe =
      RegExp(r'([A-Za-z]:\\Users\\)([^\\/\s"\x27<>|]+)', caseSensitive: false);
  static final RegExp _unixUserPathRe =
      RegExp(r'(/(?:Users|home)/)([^/\s"\x27]+)');
  static final RegExp _ipv4Re =
      RegExp(r'\b(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\b');
  static final RegExp _ipv6CandidateRe = RegExp(
    r'(?<![0-9a-zA-Z_:])[0-9a-fA-F]{0,4}(?::[0-9a-fA-F]{0,4}){2,7}(?![0-9a-zA-Z_:])',
  );

  static bool _isSafeNonPublicIpv4(int a, int b, int c, int d) {
    if (a == 10 || a == 127 || a == 0) return true;
    if (a == 192 && b == 168) return true;
    if (a == 172 && b >= 16 && b <= 31) return true;
    if (a == 100 && b >= 64 && b <= 127) return true;
    if (a == 198 && (b == 18 || b == 19)) return true;
    if (a == 169 && b == 254) return true;
    if (a >= 224) return true; // Multicast & broadcast
    return false;
  }

  static bool _isSafeLocalHost(String host) {
    final cleaned = host.replaceAll('[', '').replaceAll(']', '').toLowerCase();
    if (cleaned == 'localhost' || cleaned == '::1' || cleaned == '0.0.0.0') {
      return true;
    }
    final m = _ipv4Re.firstMatch(cleaned);
    if (m != null && m.group(0) == cleaned) {
      final a = int.tryParse(m.group(1)!) ?? 999;
      final b = int.tryParse(m.group(2)!) ?? 999;
      final c = int.tryParse(m.group(3)!) ?? 999;
      final d = int.tryParse(m.group(4)!) ?? 999;
      return a <= 255 &&
          b <= 255 &&
          c <= 255 &&
          d <= 255 &&
          _isSafeNonPublicIpv4(a, b, c, d);
    }
    return false;
  }

  /// Sanitize free-form diagnostic text before copying or exporting:
  /// - Masks public IPv4 (`114.222.*.*`) while preserving virtual/private LAN CIDRs (`10.x`, `192.168.x`, `198.18.x`).
  /// - Masks non-local IPv6 addresses, non-local relay URIs/domains, `lanlink://` invite links,
  ///   OS usernames in file paths, and room credentials.
  static String sanitizeDiagnosticText(
    String input, {
    Iterable<String> sensitiveLiterals = const [],
  }) {
    var out = input;
    out = out.replaceAll(_inviteUriRe, 'lanlink://[REDACTED]');
    out = out.replaceAllMapped(_transportUriRe, (m) {
      final scheme = m.group(1)!;
      final host = m.group(2)!;
      final port = m.group(3) ?? '';
      if (_isSafeLocalHost(host)) {
        return m.group(0)!;
      }
      return '$scheme://[REDACTED_HOST]$port';
    });
    out = out.replaceAllMapped(
      _credentialParamRe,
      (m) => '${m.group(1)}=[REDACTED]',
    );
    for (final secret in sensitiveLiterals) {
      final trimmed = secret.trim();
      if (trimmed.isEmpty) continue;
      if (trimmed.length >= 3) {
        out = out.replaceAll(trimmed, '[REDACTED]');
      } else {
        final boundaryRe = RegExp(
          '(?<![A-Za-z0-9_])${RegExp.escape(trimmed)}(?![A-Za-z0-9_])',
        );
        out = out.replaceAll(boundaryRe, '[REDACTED]');
      }
    }
    out = out.replaceAllMapped(_winUserPathRe, (m) => '${m.group(1)}***');
    out = out.replaceAllMapped(_unixUserPathRe, (m) => '${m.group(1)}***');
    out = out.replaceAllMapped(_ipv4Re, (m) {
      final a = int.tryParse(m.group(1)!) ?? 999;
      final b = int.tryParse(m.group(2)!) ?? 999;
      final c = int.tryParse(m.group(3)!) ?? 999;
      final d = int.tryParse(m.group(4)!) ?? 999;
      if (a > 255 || b > 255 || c > 255 || d > 255) {
        return m.group(0)!;
      }
      if (_isSafeNonPublicIpv4(a, b, c, d)) {
        return m.group(0)!;
      }
      return '$a.$b.*.*';
    });
    out = out.replaceAllMapped(_ipv6CandidateRe, (m) {
      final token = m.group(0)!;
      // Skip bare `::`, HH:mm:ss timestamps & short colon strings: valid IPv6 has `::` or 7 colons.
      if (token == '::' ||
          (!token.contains('::') && ':'.allMatches(token).length != 7)) {
        return token;
      }
      final parsed = InternetAddress.tryParse(token);
      if (parsed == null ||
          parsed.type != InternetAddressType.IPv6 ||
          parsed.isLoopback ||
          parsed.isLinkLocal) {
        return token;
      }
      return '[IPv6]';
    });
    return out;
  }

  static String? _extractUriHost(String uri) {
    final idx = uri.indexOf('://');
    if (idx < 0) return null;
    final rest = uri.substring(idx + 3).split('/').first;
    if (rest.startsWith('[')) {
      final end = rest.indexOf(']');
      return end > 1 ? rest.substring(1, end) : null;
    }
    final host = rest.split(':').first.trim();
    return host.isEmpty ? null : host;
  }

  static String formatLogTime(String isoTimestamp) {
    final parsed = DateTime.tryParse(isoTimestamp)?.toLocal();
    if (parsed == null) return '--:--:--';
    final h = parsed.hour.toString().padLeft(2, '0');
    final m = parsed.minute.toString().padLeft(2, '0');
    final s = parsed.second.toString().padLeft(2, '0');
    return '$h:$m:$s';
  }

  static String _formatLogLine(LogEntry l) {
    final ts = formatLogTime(l.timestamp);
    final suffix = l.repeatCount > 1 ? ' (×${l.repeatCount})' : '';
    return '$ts [${l.level.toUpperCase()}][${l.source}] ${l.message}$suffix';
  }

  /// Build a truly sanitized, 4-section plain-text diagnostics report for troubleshooting.
  String buildSanitizedDiagnosticLog({
    bool errorsOnly = false,
    bool coreOnly = false,
  }) {
    final diag = _snapshot.diagnostics;
    final sess = _snapshot.session;
    final allLogs = coreOnly ? _logs : logs;
    final errorEntries = allLogs
        .where((l) => l.level == 'error' || l.level == 'warn')
        .toList();

    final sensitive = <String>[
      if (sess.roomName.trim().isNotEmpty) sess.roomName.trim(),
      for (final r in _snapshot.rooms) ...[
        if (r.roomName.trim().isNotEmpty) r.roomName.trim(),
        if (r.roomSecret.trim().isNotEmpty) r.roomSecret.trim(),
      ],
      for (final relay in _snapshot.relays)
        if (!relay.isPublic) ...[
          if (_extractUriHost(relay.uri) case final host?
              when !_isSafeLocalHost(host))
            host,
        ],
    ];

    final buf = StringBuffer()
      ..writeln('=== LanLink v${_snapshot.coreVersion} 脱敏诊断报告 ===')
      ..writeln(
        '生成时间: ${DateTime.now().toLocal().toIso8601String()} | OS: ${Platform.operatingSystem} (${Platform.operatingSystemVersion})',
      )
      ..writeln(
        '引擎连接: $_coreConnected | 模式: ${sess.mode} | 状态: ${sess.status} | 角色: ${sess.role} | 管理员权限: ${diag.isElevatedAdmin}',
      )
      ..writeln(
        'EasyTier: ${diag.easytierFound} | 代理TUN(FlClash等): ${diag.proxyTunDetected} | 路由器Fake-IP: ${diag.routerFakeIpDetected} | IPv6: ${diag.hasPublicIpv6} | NAT: ${diag.natHint}',
      )
      ..writeln(
        '虚拟IP: ${sess.virtualIp.isEmpty ? '-' : sess.virtualIp} (房主: ${sess.hostVirtualIp.isEmpty ? '-' : sess.hostVirtualIp}, 避让冲突: ${sess.subnetAvoidedConflict})',
      )
      ..writeln(
        '占用网段: ${diag.occupiedSubnets.isEmpty ? '无' : diag.occupiedSubnets.join(', ')}',
      )
      ..writeln(
        '启用节点数: ${_snapshot.relays.where((r) => r.enabled).length}/${_snapshot.relays.length}',
      );

    if (_connectionBannerError != null && _connectionBannerError!.isNotEmpty) {
      buf.writeln('引擎连接异常: $_connectionBannerError');
    }
    if (sess.errorMessage != null && sess.errorMessage!.isNotEmpty) {
      buf.writeln('当前会话报错: ${sess.errorMessage}');
    }
    if (sess.ipConflictWarning != null && sess.ipConflictWarning!.isNotEmpty) {
      buf.writeln('虚拟IP冲突告警: ${sess.ipConflictWarning}');
    }

    final players = _snapshot.playerPeers;
    if (players.isNotEmpty) {
      buf.writeln('--- 房间成员快照 (${players.length}) ---');
      for (final p in players) {
        final lat = p.latencyMs != null ? '${p.latencyMs!.toStringAsFixed(0)}ms' : '-';
        final loss = p.lossRate != null
            ? '${p.lossRate!.toStringAsFixed(1)}%'
            : '-';
        buf.writeln(
          '- ${p.isSelf ? '[本机] ' : ''}${p.virtualIp} | ${p.routeType}/${p.tunnelProto} | 延迟:$lat | 丢包:$loss | NAT:${p.natType}',
        );
      }
    }

    buf.writeln('--- 关键错误与警告 (${errorEntries.length} 条) ---');
    if (errorEntries.isEmpty) {
      buf.writeln('(无错误或警告)');
    } else {
      for (final l in errorEntries.reversed.take(40).toList().reversed) {
        buf.writeln(_formatLogLine(l));
      }
    }

    if (!errorsOnly) {
      final tail = allLogs.reversed.take(100).toList().reversed;
      buf.writeln('--- 最近时间线日志 (显示 ${tail.length}/${allLogs.length} 条) ---');
      for (final l in tail) {
        buf.writeln(_formatLogLine(l));
      }
    }

    return sanitizeDiagnosticText(
      buf.toString(),
      sensitiveLiterals: sensitive,
    );
  }

  /// Export a sanitized diagnostic report `.txt` file into the logs directory (or temp dir fallback)
  /// and reveal it in the OS file manager. Returns the saved file path.
  Future<String> exportSanitizedDiagnosticReport() async {
    final report = buildSanitizedDiagnosticLog();
    String targetDir;
    final logFile = _snapshot.diagnostics.logFilePath;
    if (logFile != null && logFile.isNotEmpty) {
      targetDir = File(logFile).parent.path;
    } else if (Platform.isWindows &&
        (Platform.environment['LOCALAPPDATA']?.isNotEmpty ?? false)) {
      targetDir = '${Platform.environment['LOCALAPPDATA']}\\LanLink\\logs';
    } else {
      targetDir = Directory.systemTemp.path;
    }

    await Directory(targetDir).create(recursive: true);
    final now = DateTime.now();
    String p2(int v) => v.toString().padLeft(2, '0');
    final stamp =
        '${now.year}${p2(now.month)}${p2(now.day)}-${p2(now.hour)}${p2(now.minute)}${p2(now.second)}';
    final sep = Platform.pathSeparator;
    final outPath = '$targetDir${sep}LanLink-diag-$stamp.txt';
    await File(outPath).writeAsString(report, encoding: utf8, flush: true);
    if (Platform.isAndroid) {
      await AndroidBridge.instance.shareText(
        report,
        subject: 'LanLink-diag-$stamp.txt',
      );
    } else {
      await revealFileInOsManager(outPath);
    }
    return outPath;
  }

  Future<BackupExportResult> exportEncryptedBackup({
    required String passphrase,
  }) =>
      _client.exportEncryptedBackup(passphrase: passphrase);

  Future<BackupImportResult> importEncryptedBackup({
    required String passphrase,
    required String blob,
    String mode = 'merge',
    bool applySettings = false,
  }) =>
      _client.importEncryptedBackup(
        passphrase: passphrase,
        blob: blob,
        mode: mode,
        applySettings: applySettings,
      );

  /// Default directory where `.llbak` backup files are saved & discovered on desktop.
  String resolveBackupDirectory() {
    if (Platform.isWindows) {
      final profile = Platform.environment['USERPROFILE'];
      if (profile != null && profile.isNotEmpty) {
        final desktop = Directory('$profile\\Desktop');
        if (desktop.existsSync()) return desktop.path;
        final docs = Directory('$profile\\Documents');
        if (docs.existsSync()) return '${docs.path}\\LanLink';
      }
      final localApp = Platform.environment['LOCALAPPDATA'];
      if (localApp != null && localApp.isNotEmpty) {
        return '$localApp\\LanLink\\backups';
      }
    }
    final logFile = _snapshot.diagnostics.logFilePath;
    if (logFile != null && logFile.isNotEmpty) {
      return File(logFile).parent.path;
    }
    return Directory.systemTemp.path;
  }

  /// Write an exported `.llbak` backup file cleanly and either share via Android Share Sheet
  /// or reveal the file in Windows Explorer.
  Future<String> saveEncryptedBackupFile(BackupExportResult exported) async {
    final safeName = exported.filename
        .replaceAll(RegExp(r'[\\/:*?"<>|]'), '_')
        .trim();
    final filename = safeName.isEmpty ? 'LanLink-backup.llbak' : safeName;
    final content =
        '# LanLink Encrypted Backup (format=${exported.format})\n'
        '# Rooms: ${exported.roomsCount}, Custom Relays: ${exported.customRelaysCount}, Port Forwards: ${exported.portForwardsCount}\n'
        '${exported.blob}\n';

    if (Platform.isAndroid) {
      await AndroidBridge.instance.shareText(
        content,
        subject: filename,
      );
      return filename;
    }

    final dir = resolveBackupDirectory();
    await Directory(dir).create(recursive: true);
    final sep = Platform.pathSeparator;
    final outPath = '$dir$sep$filename';
    await File(outPath).writeAsString(content, encoding: utf8, flush: true);
    await revealFileInOsManager(outPath);
    return outPath;
  }

  /// Discover recent `.llbak` backup files in the default desktop backup directory (non-recursive).
  Future<List<File>> listRecentBackupFiles() async {
    if (Platform.isAndroid) return const [];
    try {
      final dir = Directory(resolveBackupDirectory());
      if (!dir.existsSync()) return const [];
      final files = <File>[];
      await for (final ent in dir.list(followLinks: false)) {
        if (ent is File && ent.path.toLowerCase().endsWith('.llbak')) {
          files.add(ent);
        }
      }
      files.sort(
        (a, b) => b.lastModifiedSync().compareTo(a.lastModifiedSync()),
      );
      return files.take(5).toList();
    } catch (e) {
      addLocalClientLog('warn', '扫描最近备份文件失败: $e');
      return const [];
    }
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
    _androidEventSub?.cancel();
    _androidEventSub = null;
    _client.onClientLog = null;
    _client.dispose();
    super.dispose();
  }
}
