import 'dart:async';
import 'dart:io';
import 'dart:ui' show AppExitResponse, PlatformDispatcher, PointerDeviceKind;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:window_manager/window_manager.dart' show DragToResizeArea;

import 'models/app_models.dart';
import 'pages/dashboard_page.dart';
import 'pages/games_page.dart';
import 'pages/live_room_page.dart';
import 'pages/relays_page.dart';
import 'pages/settings_page.dart';
import 'services/android_bridge.dart';
import 'services/desktop_window_service.dart';
import 'state/app_controller.dart';
import 'theme/breakpoints.dart';
import 'theme/md3_theme.dart';
import 'utils/ui_helpers.dart';
import 'utils/win_titlebar.dart';
import 'widgets/brand_logo.dart';
import 'widgets/md3_motion.dart';
import 'widgets/room_dialogs.dart';
import 'widgets/tun_helper.dart';
import 'widgets/update_dialog.dart';
import 'widgets/window_title_bar.dart';

Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  final launchedByAutostart = args.contains('--autostart');
  final launchedSilent = args.contains('--silent');
  final prevOnError = FlutterError.onError;
  FlutterError.onError = (FlutterErrorDetails details) {
    final stackFirst = details.stack
            ?.toString()
            .split('\n')
            .take(3)
            .map((l) => l.trim())
            .where((l) => l.isNotEmpty)
            .join(' | ') ??
        '';
    AppController.recordGlobalClientError(
      stackFirst.isEmpty
          ? 'FlutterError: ${details.exceptionAsString()}'
          : 'FlutterError: ${details.exceptionAsString()} @ $stackFirst',
    );
    prevOnError?.call(details);
  };
  final prevPlatformOnError = PlatformDispatcher.instance.onError;
  PlatformDispatcher.instance.onError = (Object error, StackTrace stack) {
    final stackFirst = stack
        .toString()
        .split('\n')
        .take(3)
        .map((l) => l.trim())
        .where((l) => l.isNotEmpty)
        .join(' | ');
    AppController.recordGlobalClientError(
      stackFirst.isEmpty
          ? 'UnhandledError: $error'
          : 'UnhandledError: $error @ $stackFirst',
    );
    return prevPlatformOnError?.call(error, stack) ?? false;
  };
  if (Platform.isAndroid) {
    // Enable seamless edge-to-edge so status & navigation bars match Flutter's MD3 surface.
    await SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
  }
  if (Platform.isWindows) {
    // Prevent warm double-clicks from spawning a second GUI instance racing for port 17890.
    if (!acquireSingleInstanceWindows()) {
      exit(0);
    }
    await DesktopWindowService.instance.initWindow(
      startHidden: launchedSilent,
    );
  }
  if (Platform.isLinux) {
    await DesktopWindowService.instance.initWindow(
      startHidden: launchedSilent,
    );
  }
  runApp(LanLinkApp(launchedByAutostart: launchedByAutostart));
}

/// Strongly typed navigation tabs (avoids fragile integer indexing when the live Room tab appears/disappears).
enum NavTab { connect, liveRoom, games, relays, settings }

class LanLinkApp extends StatefulWidget {
  const LanLinkApp({
    super.key,
    this.launchedByAutostart = false,
    this.controller,
  });

  final bool launchedByAutostart;
  final AppController? controller;

  @override
  State<LanLinkApp> createState() => _LanLinkAppState();
}

/// Immutable theme/scale/language slice so `MaterialApp` ONLY rebuilds when visual theme or
/// locale preferences actually change — never on 2s peer traffic ticks or relay/preset toggles.
class _AppThemeSlice {
  const _AppThemeSlice({
    required this.seedHex,
    required this.themeMode,
    required this.uiScale,
    required this.language,
  });

  final String seedHex;
  final String themeMode;
  final double uiScale;
  final String language;

  @override
  bool operator ==(Object other) =>
      other is _AppThemeSlice &&
      other.seedHex == seedHex &&
      other.themeMode == themeMode &&
      other.language == language &&
      (other.uiScale - uiScale).abs() < 0.0005;

  @override
  int get hashCode =>
      Object.hash(seedHex, themeMode, language, uiScale.toStringAsFixed(3));
}

class _LanLinkAppState extends State<LanLinkApp> with WidgetsBindingObserver {
  final GlobalKey<NavigatorState> _navKey = GlobalKey<NavigatorState>();
  late final AppController _controller;
  late final bool _ownsController;
  late final ValueNotifier<_AppThemeSlice> _themeSlice;
  late final AppLifecycleListener _lifecycleListener;
  bool _exitDialogOpen = false;
  bool _exiting = false;
  (bool, String, int, int, bool)? _lastTrayStatusKey;
  String? _cachedSeedHex;
  ThemeData? _cachedLightTheme;
  ThemeData? _cachedDarkTheme;
  bool? _lastNativeTitlebarDark;
  Color? _lastNativeSurfaceColor;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _ownsController = widget.controller == null;
    _controller = widget.controller ?? AppController();
    _themeSlice = ValueNotifier<_AppThemeSlice>(
      _AppThemeSlice(
        seedHex: _controller.settings.seedColorHex,
        themeMode: _controller.settings.themeMode,
        uiScale: _controller.settings.uiScale.clamp(0.85, 1.25),
        language: _controller.settings.language,
      ),
    );
    _controller.addListener(_onControllerChanged);
    if (_ownsController) {
      _controller.init(runAutoStart: widget.launchedByAutostart);
    }

    _lifecycleListener = AppLifecycleListener(
      onExitRequested: _handleExitRequested,
    );

    if (DesktopWindowService.instance.isDesktopWindowActive) {
      DesktopWindowService.instance.onFrameThemeResyncRequested = () {
        if (_cachedLightTheme != null && _cachedDarkTheme != null) {
          _syncNativeWindowTheme(
            parseThemeMode(_controller.settings.themeMode),
            force: true,
          );
        }
      };
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _cachedLightTheme != null && _cachedDarkTheme != null) {
          _syncNativeWindowTheme(
            parseThemeMode(_controller.settings.themeMode),
            force: true,
          );
        }
        unawaited(DesktopWindowService.instance.revealWindowAfterFirstFrame());
      });
      unawaited(
        DesktopWindowService.instance.initTray(
          onShowRequested: () {
            if (_cachedLightTheme != null && _cachedDarkTheme != null) {
              _syncNativeWindowTheme(
                parseThemeMode(_controller.settings.themeMode),
                force: true,
              );
            }
          },
          onStopSessionRequested: () {
            unawaited(_controller.stopSession());
          },
          onStopAllSessionsRequested: () {
            unawaited(_controller.stopSession(stopAll: true));
          },
          onCloseRequested: _handleWindowCloseButton,
          onExitAppRequested: _exitAppCompletely,
          initialIsZh: _controller.strings.isZh,
        ).then((_) {
          if (mounted) _syncTrayStatus();
        }),
      );
    }
  }

  void _onControllerChanged() {
    final nextSlice = _AppThemeSlice(
      seedHex: _controller.settings.seedColorHex,
      themeMode: _controller.settings.themeMode,
      uiScale: _controller.settings.uiScale.clamp(0.85, 1.25),
      language: _controller.settings.language,
    );
    if (_themeSlice.value != nextSlice) {
      _themeSlice.value = nextSlice;
    }
    _syncTrayStatus();
  }

  void _syncTrayStatus() {
    if (!DesktopWindowService.instance.isTrayReady) return;
    final snap = _controller.snapshot;
    final activeCount = snap.activeSessionCount;
    final isConnected = activeCount > 0 || snap.session.isConnected;
    final roomLabel = activeCount > 1
        ? _controller.strings.t('$activeCount 个房间运行中', '$activeCount rooms live')
        : (snap.session.label.isNotEmpty
            ? snap.session.label
            : (snap.activeRoom?.label ?? snap.session.roomName));
    final playerCount = snap.playerPeers.length;
    final isZh = _controller.strings.isZh;
    final key = (isConnected, roomLabel, playerCount, activeCount, isZh);
    if (_lastTrayStatusKey == key) return;
    _lastTrayStatusKey = key;
    unawaited(
      DesktopWindowService.instance.updateTrayStatus(
        isConnected: isConnected,
        roomLabel: roomLabel,
        playerCount: playerCount,
        activeSessionCount: activeCount,
        isZh: isZh,
      ),
    );
  }

  /// Handles clicking the window close button or a system close request.
  Future<void> _handleWindowCloseButton() async {
    if (_exiting) return;

    // When attached to a background service or headless core, closing the GUI detaches
    // cleanly while background rooms stay connected.
    if (_controller.isAttachedToExternalCore) {
      await _exitAppCompletely();
      return;
    }

    final sessionActive = _controller.snapshot.activeSessionCount > 0 ||
        _controller.snapshot.session.isActive;

    // Not connected -> exit cleanly with zero lingering processes or file locks.
    if (!sessionActive) {
      await _exitAppCompletely();
      return;
    }

    // Connected + closeToTray enabled -> silently minimize to the system tray.
    if (_controller.settings.closeToTray &&
        DesktopWindowService.instance.isTrayReady) {
      await DesktopWindowService.instance.hideToTray();
      return;
    }

    // Connected + closeToTray disabled -> ask user with 3 clear choices.
    final ctx = _navKey.currentContext;
    if (ctx == null || !ctx.mounted || _exitDialogOpen) return;
    _exitDialogOpen = true;
    final s = _controller.strings;
    final String? choice;
    try {
      choice = await showMd3Dialog<String>(
        context: ctx,
        builder: (dCtx) => AlertDialog(
          icon: const Icon(Icons.power_settings_new_rounded),
          title: Text(s.t('正在联机，关闭窗口？', 'Close while connected?')),
          content: Text(
            s.t(
              '可缩至系统托盘保持后台联机，或断开连接并退出。',
              'Hide to the system tray to stay connected, or disconnect and exit.',
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(dCtx, 'cancel'),
              child: Text(s.t('保持打开', 'Keep Open')),
            ),
            if (DesktopWindowService.instance.isTrayReady)
              FilledButton.tonalIcon(
                onPressed: () => Navigator.pop(dCtx, 'tray'),
                icon: const Icon(Icons.south_east_rounded, size: 17),
                label: Text(s.t('最小化到托盘', 'Hide to Tray')),
              ),
            FilledButton(
              onPressed: () => Navigator.pop(dCtx, 'exit'),
              child: Text(s.t('断开并退出', 'Disconnect & Exit')),
            ),
          ],
        ),
      );
    } finally {
      _exitDialogOpen = false;
    }

    if (choice == 'tray') {
      await DesktopWindowService.instance.hideToTray();
    } else if (choice == 'exit') {
      await _exitAppCompletely();
    }
  }

  Future<void>? _exitFuture;

  Future<void> _exitAppCompletely() {
    final existing = _exitFuture;
    if (existing != null) return existing;
    _exiting = true;
    cleanupWindowsSystemNotification();
    final fut = () async {
      var coreShutdownDone = false;
      try {
        // Hide the main window immediately so closing feels instant while core/EasyTier cleans up.
        if (DesktopWindowService.instance.isDesktopWindowActive) {
          await DesktopWindowService.instance.hideToTray();
        }
        await _controller.shutdownCleanly();
        coreShutdownDone = true;
        await DesktopWindowService.instance.destroyAndExit();
        releaseSingleInstanceWindows();
        if (Platform.isWindows || Platform.isLinux) {
          exit(0);
        }
      } catch (e, st) {
        if (coreShutdownDone && (Platform.isWindows || Platform.isLinux)) {
          debugPrint(
            'LanLinkApp: core already shut down but native window teardown failed ($e); exiting with code 1',
          );
          releaseSingleInstanceWindows();
          exit(1);
        }
        _exitFuture = null;
        _exiting = false;
        final stackFirst = st
            .toString()
            .split('\n')
            .take(3)
            .map((l) => l.trim())
            .where((l) => l.isNotEmpty)
            .join(' | ');
        AppController.recordGlobalClientError(
          stackFirst.isEmpty ? 'AppExit: $e' : 'AppExit: $e @ $stackFirst',
        );
        debugPrint('LanLinkApp: clean exit aborted, restoring main window: $e');
        // We hid the window before shutdownCleanly(); never leave a hidden orphan process
        // behind when aborting exit. Restore the UI, or tear down the native window if restore fails.
        var restored = false;
        try {
          restored = await DesktopWindowService.instance.showFromTray();
        } catch (restoreError, restoreStack) {
          debugPrint(
            'LanLinkApp: failed to restore window ($restoreError); '
            'destroying window to avoid hidden orphan.\n$restoreStack',
          );
        }
        if (!restored && (Platform.isWindows || Platform.isLinux)) {
          debugPrint(
            'LanLinkApp: window restore unavailable; destroying window and exiting with code 1',
          );
          try {
            await DesktopWindowService.instance.destroyAndExit();
          } catch (_) {}
          exit(1);
        }
        final exitFailureMessage =
            restored ? '退出失败，已恢复主窗口：$e' : '退出应用失败：$e';
        _controller.addLocalClientLog('error', exitFailureMessage);
        final ctx = _navKey.currentContext;
        if (ctx != null && ctx.mounted) {
          ctx.showToast(exitFailureMessage, tone: ToastTone.error);
        }
        rethrow;
      }
    }();
    _exitFuture = fut;
    return fut;
  }

  Future<AppExitResponse> _handleExitRequested() async {
    // System-level exit (e.g. Windows logoff/shutdown or programmatic app exit):
    // Always await any in-flight teardown instead of exiting early while core/EasyTier is stopping.
    final inFlight = _exitFuture;
    if (inFlight != null) {
      try {
        await inFlight;
      } catch (_) {}
      return AppExitResponse.exit;
    }
    _exiting = true;
    cleanupWindowsSystemNotification();
    try {
      await _controller.shutdownCleanly();
      if (DesktopWindowService.instance.isDesktopWindowActive) {
        await DesktopWindowService.instance.destroyAndExit();
      }
      releaseSingleInstanceWindows();
    } catch (_) {}
    return AppExitResponse.exit;
  }

  @override
  void didChangePlatformBrightness() {
    if (_cachedLightTheme != null && _cachedDarkTheme != null) {
      _syncNativeWindowTheme(parseThemeMode(_controller.settings.themeMode));
    }
  }

  @override
  void dispose() {
    DesktopWindowService.instance.onFrameThemeResyncRequested = null;
    WidgetsBinding.instance.removeObserver(this);
    _controller.removeListener(_onControllerChanged);
    _themeSlice.dispose();
    _lifecycleListener.dispose();
    if (_ownsController) {
      _controller.dispose();
    }
    super.dispose();
  }

  void _syncNativeWindowTheme(ThemeMode mode, {bool force = false}) {
    if (!Platform.isWindows) return;
    final effectiveDark = mode == ThemeMode.dark ||
        (mode == ThemeMode.system &&
            WidgetsBinding.instance.platformDispatcher.platformBrightness ==
                Brightness.dark);
    final surfaceColor =
        (effectiveDark ? _cachedDarkTheme! : _cachedLightTheme!)
            .colorScheme
            .surface;
    if (force ||
        _lastNativeTitlebarDark != effectiveDark ||
        _lastNativeSurfaceColor != surfaceColor) {
      final applied = applyWindowsTitleBarTheme(
        isDark: effectiveDark,
        surfaceColor: surfaceColor,
      );
      if (applied) {
        _lastNativeTitlebarDark = effectiveDark;
        _lastNativeSurfaceColor = surfaceColor;
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<_AppThemeSlice>(
      valueListenable: _themeSlice,
      builder: (context, slice, _) {
        final seedHex = slice.seedHex;
        final mode = parseThemeMode(slice.themeMode);
        if (_cachedSeedHex != seedHex ||
            _cachedLightTheme == null ||
            _cachedDarkTheme == null) {
          final seed = parseSeedColor(seedHex);
          _cachedSeedHex = seedHex;
          _cachedLightTheme = buildLanLinkTheme(
            seedColor: seed,
            brightness: Brightness.light,
          );
          _cachedDarkTheme = buildLanLinkTheme(
            seedColor: seed,
            brightness: Brightness.dark,
          );
        }
        _syncNativeWindowTheme(mode);
        final uiScale = slice.uiScale;
        final isEn = slice.language.trim().toLowerCase().startsWith('en');
        return MaterialApp(
          navigatorKey: _navKey,
          title: 'LanLink',
          locale: isEn ? const Locale('en') : null,
          debugShowCheckedModeBanner: false,
          scrollBehavior: const _LanLinkScrollBehavior(),
          themeMode: mode,
          theme: _cachedLightTheme,
          darkTheme: _cachedDarkTheme,
          builder: (context, child) {
            Widget content = child ?? const SizedBox.shrink();
            if (child != null && (uiScale - 1.0).abs() >= 0.001) {
              final mq = MediaQuery.of(context);
              final scaledSize = Size(
                mq.size.width / uiScale,
                mq.size.height / uiScale,
              );
              EdgeInsets scaleInsets(EdgeInsets e) => EdgeInsets.fromLTRB(
                    e.left / uiScale,
                    e.top / uiScale,
                    e.right / uiScale,
                    e.bottom / uiScale,
                  );
              content = MediaQuery(
                data: mq.copyWith(
                  size: scaledSize,
                  padding: scaleInsets(mq.padding),
                  viewPadding: scaleInsets(mq.viewPadding),
                  viewInsets: scaleInsets(mq.viewInsets),
                  systemGestureInsets: scaleInsets(mq.systemGestureInsets),
                ),
                child: OverflowBox(
                  alignment: Alignment.topLeft,
                  minWidth: scaledSize.width,
                  maxWidth: scaledSize.width,
                  minHeight: scaledSize.height,
                  maxHeight: scaledSize.height,
                  child: Transform.scale(
                    scale: uiScale,
                    alignment: Alignment.topLeft,
                    child: child,
                  ),
                ),
              );
            }
            content = DefaultTextHeightBehavior(
              textHeightBehavior: const TextHeightBehavior(
                leadingDistribution: TextLeadingDistribution.even,
              ),
              child: content,
            );
            if (!DesktopWindowService.instance.isCustomFramelessActive) {
              return content;
            }
            return ValueListenableBuilder<bool>(
              valueListenable: DesktopWindowService.instance.maximizedNotifier,
              builder: (_, isMaximized, body) {
                if (isMaximized) return body!;
                return DragToResizeArea(
                  resizeEdgeSize: 5,
                  child: body!,
                );
              },
              child: content,
            );
          },
          home: LanLinkShell(
            controller: _controller,
            onExitForUpdate: _exitAppCompletely,
          ),
        );
      },
    );
  }
}

/// Seamless Frameless MD3 Desktop Shell:
/// - Unified full-height left NavigationRail (`surfaceContainerLow`) hosting the LanLink icon + name
///   at the top-left (eliminating the split native Windows title bar!)
/// - Seamless draggable top bar on the right matching main `surface` with custom MD3 caption controls
/// - Dynamic live `房间` tab with member-count badge appearing only while connected
class LanLinkShell extends StatefulWidget {
  const LanLinkShell({
    super.key,
    required this.controller,
    this.onExitForUpdate,
  });

  final AppController controller;
  final Future<void> Function()? onExitForUpdate;

  @override
  State<LanLinkShell> createState() => _LanLinkShellState();
}

class _LanLinkShellState extends State<LanLinkShell>
    with WidgetsBindingObserver {
  NavTab _activeTab = NavTab.connect;
  bool _wasConnected = false;

  bool _didInitialClipboardCheck = false;
  bool _checkingClipboard = false;
  bool _clipboardDialogOpen = false;
  String? _lastPromptedClipboardCode;
  bool _startupGraceElapsed = false;
  Timer? _startupGraceTimer;
  DateTime? _lastPokeSystemNotifAt;

  @override
  void initState() {
    super.initState();
    final snapshot = widget.controller.snapshot;
    _wasConnected = snapshot.sessions.any((e) => e.session.isConnected) ||
        snapshot.session.isConnected;
    if (_wasConnected) {
      _activeTab = NavTab.liveRoom;
    }
    if (!widget.controller.coreConnected) {
      _startupGraceTimer = Timer(const Duration(milliseconds: 1500), () {
        if (mounted && !widget.controller.coreConnected) {
          setState(() => _startupGraceElapsed = true);
        }
      });
    }
    WidgetsBinding.instance.addObserver(this);
    widget.controller.addListener(_onControllerUpdated);
    widget.controller.onPeerNotification = _onPeerNotification;
    widget.controller.onPokeReceived = _onPokeReceived;
  }

  @override
  void dispose() {
    _startupGraceTimer?.cancel();
    if (widget.controller.onPeerNotification == _onPeerNotification) {
      widget.controller.onPeerNotification = null;
    }
    if (widget.controller.onPokeReceived == _onPokeReceived) {
      widget.controller.onPokeReceived = null;
    }
    widget.controller.removeListener(_onControllerUpdated);
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  void _onPeerNotification(String message, {required bool isJoin}) {
    if (!mounted) return;
    unawaited(SystemSound.play(SystemSoundType.alert));
    context.showToast(isJoin ? '🎉 $message' : message);
  }

  void _onPokeReceived(PokeEvent event) {
    final s = widget.controller.strings;
    final title = s.t('LanLink · 成员互动提醒', 'LanLink · Room Nudge');
    final roomPart =
        event.roomLabel.isNotEmpty ? '（${event.roomLabel}）' : '';
    final safeNick = event.fromNickname.length > 18
        ? '${event.fromNickname.substring(0, 18)}…'
        : event.fromNickname;
    final body = s.t(
      '「$safeNick」戳了你一下$roomPart',
      '"$safeNick" nudged you${event.roomLabel.isNotEmpty ? ' (${event.roomLabel})' : ''}',
    );
    final now = DateTime.now();
    final allowSystemNotif = _lastPokeSystemNotifAt == null ||
        now.difference(_lastPokeSystemNotifAt!).inSeconds >= 5;
    if (allowSystemNotif) {
      _lastPokeSystemNotifAt = now;
      unawaited(SystemSound.play(SystemSoundType.alert));
      if (Platform.isWindows) {
        showWindowsSystemNotification(title: title, body: body);
      } else if (Platform.isAndroid) {
        unawaited(AndroidBridge.instance.showPokeNotification(
          title: title,
          body: body,
        ));
      } else if (Platform.isLinux) {
        unawaited(
          Process.run(
            'notify-send',
            ['-a', 'LanLink', '--', title, body],
            runInShell: false,
          ).then<void>((_) {}, onError: (_) {}),
        );
      }
    }
    if (mounted) {
      context.showToast('👆 $body');
    }
  }

  void _onControllerUpdated() {
    final c = widget.controller;
    if (!_didInitialClipboardCheck && c.coreConnected) {
      _didInitialClipboardCheck = true;
      if (Platform.environment['LANLINK_AFTER_UPDATE'] != '1') {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          unawaited(_checkClipboardForInvite());
        });
      }
    }

    final isNowConnected = c.snapshot.sessions.any((e) => e.session.isConnected) ||
        c.snapshot.session.isConnected;
    final isTransitioning = c.snapshot.session.isStarting || c.busy;
    if (isNowConnected != _wasConnected) {
      _wasConnected = isNowConnected;
      if (!isNowConnected) {
        // Allow clipboard re-detection of a previously connected room's invite after disconnecting
        _lastPromptedClipboardCode = null;
      }
      if (isNowConnected) {
        _activeTab = NavTab.liveRoom;
      } else if (!isTransitioning && _activeTab == NavTab.liveRoom) {
        _activeTab = NavTab.connect;
      }
    } else if (!isNowConnected &&
        !isTransitioning &&
        _activeTab == NavTab.liveRoom) {
      _activeTab = NavTab.connect;
    }
    // Always rebuild LanLinkShell on controller updates (language, snapshots, optimistic toggles,
    // peers, logs) while keeping MaterialApp & ThemeData isolated inside _AppThemeSlice.
    if (mounted) {
      setState(() {});
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_checkClipboardForInvite());
    }
  }

  Future<void> _checkClipboardForInvite() async {
    final c = widget.controller;
    if (!mounted ||
        !c.coreConnected ||
        _checkingClipboard ||
        _clipboardDialogOpen) {
      return;
    }
    _checkingClipboard = true;
    try {
      final clip = await Clipboard.getData(Clipboard.kTextPlain);
      final code = extractInviteCode(clip?.text);
      if (code == null) return;
      if (c.isSelfCopiedInvite(code)) return;
      if (code == _lastPromptedClipboardCode) return;

      final payload = await c.parseInvite(code);
      if (!mounted) return;
      // Avoid stacking a clipboard prompt over another active modal dialog (e.g. after UAC return)
      if (ModalRoute.of(context)?.isCurrent != true) return;
      final alreadyInRoom = c.snapshot.sessions.any(
            (e) =>
                e.session.isActive &&
                e.session.roomName == payload.roomName,
          ) ||
          (c.snapshot.session.isConnected &&
              c.snapshot.session.roomName == payload.roomName);
      if (alreadyInRoom) {
        _lastPromptedClipboardCode = code;
        return;
      }

      _lastPromptedClipboardCode = code;
      _clipboardDialogOpen = true;
      try {
        await showClipboardInvitePromptDialog(context, c, payload);
      } finally {
        _clipboardDialogOpen = false;
      }
    } catch (_) {
      // Ignore non-invite clipboard contents silently.
    } finally {
      _checkingClipboard = false;
    }
  }

  void _selectTab(NavTab tab) {
    if (_activeTab != tab) {
      setState(() => _activeTab = tab);
    }
  }

  Future<void> _onToggleFab() async {
    final c = widget.controller;
    try {
      if (!c.snapshot.session.isActive) {
        if (c.busy) return;
        final ready = await ensureCoreElevatedForRoom(context, c);
        if (!ready) return;
        // Re-check after awaiting UAC: state may have changed while the prompt was open,
        // and calling toggleConnection() on an active session would disconnect it instead.
        if (!c.snapshot.session.isActive && !c.busy) {
          await c.toggleConnection();
        }
        return;
      }
      if (!c.busy) {
        await c.toggleConnection();
      }
    } catch (e) {
      if (mounted) context.showToast(e.toString());
    }
  }

  /// Original geometric LanLink vector logo with corner online status indicator.
  Widget _buildAppLogo(
    BuildContext context, {
    required double size,
    required bool isConnected,
    Color? ringColor,
  }) {
    return LanLinkLogo(
      size: size,
      isConnected: isConnected,
      ringColor: ringColor,
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final c = widget.controller;
    final s = c.strings;
    final cs = theme.colorScheme;
    final session = c.snapshot.session;
    final activeCount = c.snapshot.activeSessionCount;
    final isConnected = c.snapshot.sessions.any((e) => e.session.isConnected) ||
        session.isConnected;
    final isStartingNow =
        c.busyAction == BusyAction.starting || session.isStarting;
    final isStoppingNow = c.busyAction == BusyAction.stopping;
    final isSwitchingNow = c.busyAction == BusyAction.switching;
    final playerCount = c.snapshot.playerPeers.length;
    final screenWidth = MediaQuery.sizeOf(context).width;
    final isCompactWidth = AppBreakpoints.isMobileWidth(screenWidth);
    final showActionLabels = screenWidth >= 820;

    final keepLiveTab =
        isConnected || session.isStarting || (_activeTab == NavTab.liveRoom && c.busy);
    final visibleTabs = <NavTab>[
      NavTab.connect,
      if (keepLiveTab) NavTab.liveRoom,
      NavTab.games,
      NavTab.relays,
      NavTab.settings,
    ];

    final effectiveTab =
        visibleTabs.contains(_activeTab) ? _activeTab : NavTab.connect;
    final selectedIndex = visibleTabs.indexOf(effectiveTab);

    String titleFor(NavTab tab) => switch (tab) {
          NavTab.connect => s.navConnect,
          NavTab.liveRoom => c.snapshot.runningSavedRoom?.label ??
              (session.roomName.isNotEmpty
                  ? s.t(
                      '临时房间 · ${session.roomName}',
                      'Temp · ${session.roomName}',
                    )
                  : (c.activeRoom?.label ?? s.navLiveRoom)),
          NavTab.games => s.t('应用与端口', 'Apps & Ports'),
          NavTab.relays => s.navRelays,
          NavTab.settings => s.navSettings,
        };

    String labelFor(NavTab tab) => switch (tab) {
          NavTab.connect => s.navConnect,
          NavTab.liveRoom => s.navLiveRoom,
          NavTab.games => s.navGames,
          NavTab.relays => s.navRelays,
          NavTab.settings => s.navSettings,
        };

    Widget iconFor(NavTab tab, {required bool selected}) {
      if (tab == NavTab.liveRoom) {
        return Badge.count(
          count: playerCount,
          backgroundColor: cs.primary,
          textColor: cs.onPrimary,
          child: Icon(
            selected ? Icons.groups_rounded : Icons.groups_outlined,
          ),
        );
      }
      final iconData = switch (tab) {
        NavTab.connect => selected ? Icons.hub_rounded : Icons.hub_outlined,
        NavTab.games => selected
            ? Icons.widgets_rounded
            : Icons.widgets_outlined,
        NavTab.relays => selected ? Icons.dns_rounded : Icons.dns_outlined,
        NavTab.settings =>
          selected ? Icons.settings_rounded : Icons.settings_outlined,
        NavTab.liveRoom => Icons.groups_rounded,
      };
      return Icon(iconData);
    }

    Widget buildPageFor(NavTab tab) => switch (tab) {
          NavTab.connect => DashboardPage(
              key: const ValueKey(NavTab.connect),
              controller: c,
              onOpenLiveRoom: () => _selectTab(NavTab.liveRoom),
              onOpenGames: () => _selectTab(NavTab.games),
              onOpenRelays: () => _selectTab(NavTab.relays),
            ),
          NavTab.liveRoom => LiveRoomPage(
              key: const ValueKey(NavTab.liveRoom),
              controller: c,
            ),
          NavTab.games => GamesPage(
              key: const ValueKey(NavTab.games),
              controller: c,
            ),
          NavTab.relays => RelaysPage(
              key: const ValueKey(NavTab.relays),
              controller: c,
            ),
          NavTab.settings => SettingsPage(
              key: const ValueKey(NavTab.settings),
              controller: c,
              onExitForUpdate: widget.onExitForUpdate,
            ),
        };

    final updateInfo = c.snapshot.updateInfo;
    final hasUpdate = updateInfo != null && updateInfo.hasUpdate;
    final isDark = theme.brightness == Brightness.dark;
    final systemOverlayStyle = SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: isDark ? Brightness.light : Brightness.dark,
      statusBarBrightness: isDark ? Brightness.dark : Brightness.light,
      systemStatusBarContrastEnforced: false,
      systemNavigationBarColor: Colors.transparent,
      systemNavigationBarIconBrightness:
          isDark ? Brightness.light : Brightness.dark,
      systemNavigationBarDividerColor: Colors.transparent,
      systemNavigationBarContrastEnforced: false,
    );

    final appBarActions = <Widget>[
      if (hasUpdate)
        Padding(
          padding: EdgeInsets.only(right: isCompactWidth ? 2 : 6),
          child: FilledButton.tonalIcon(
            style: FilledButton.styleFrom(
              minimumSize: Size(0, isCompactWidth ? 32 : 36),
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              backgroundColor: cs.primaryContainer,
              foregroundColor: cs.onPrimaryContainer,
              side: BorderSide(
                color: cs.primary.withValues(alpha: 0.28),
                width: 1,
              ),
              padding: lanLinkButtonPadding(
                horizontal: isCompactWidth ? 10 : 14,
                hasIcon: true,
              ),
            ),
            onPressed: () => showUpdateDialog(
              context,
              c,
              onExitForUpdate: widget.onExitForUpdate,
            ),
            icon: Icon(
              Icons.arrow_circle_up_rounded,
              size: isCompactWidth ? 15 : 17,
            ),
            label: Text(
              showActionLabels
                  ? s.t(
                      '新版 v${updateInfo.latestVersion}',
                      'v${updateInfo.latestVersion}',
                    )
                  : (AppBreakpoints.isCompactToolbar(screenWidth)
                      ? s.t('更新', 'Update')
                      : 'v${updateInfo.latestVersion}'),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: isCompactWidth ? 12 : 13,
                height: 1.2,
                fontWeight: FontWeight.w700,
              ),
            ),
          ),
        ),
      if (effectiveTab == NavTab.liveRoom &&
          c.snapshot.supportsMultiSession &&
          c.snapshot.sessions.length == 1)
        Padding(
          padding: const EdgeInsets.only(right: 4),
          child: showActionLabels
              ? TextButton.icon(
                  style: TextButton.styleFrom(
                    minimumSize: const Size(0, 36),
                    padding: lanLinkButtonPadding(horizontal: 10, hasIcon: true),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  ),
                  onPressed: c.busy
                      ? null
                      : () => showAddConcurrentRoomDialog(context, c),
                  icon: const Icon(Icons.add_rounded, size: 18),
                  label: Text(s.t('多连', 'Add Room')),
                )
              : IconButton(
                  tooltip: s.t('同时连接更多房间', 'Connect Another Room'),
                  visualDensity: VisualDensity.compact,
                  onPressed: c.busy
                      ? null
                      : () => showAddConcurrentRoomDialog(context, c),
                  icon: const Icon(Icons.add_rounded, size: 20),
                ),
        ),
      if (showActionLabels)
        TextButton.icon(
          style: TextButton.styleFrom(
            minimumSize: const Size(0, 36),
            padding: lanLinkButtonPadding(horizontal: 12, hasIcon: true),
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
          ),
          onPressed: c.coreConnected
              ? () => showNicknameDialog(context, c)
              : null,
          icon: const Icon(Icons.badge_outlined, size: 18),
          label: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 140),
            child: Text(
              c.settings.nickname,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        )
      else
        IconButton(
          tooltip: s.t(
            '修改昵称 · ${c.settings.nickname}',
            'Nickname: ${c.settings.nickname}',
          ),
          visualDensity: VisualDensity.compact,
          onPressed: c.coreConnected
              ? () => showNicknameDialog(context, c)
              : null,
          icon: const Icon(Icons.badge_outlined, size: 19),
        ),
    ];

    /// Single-row seamless desktop header bar with drag area, quick actions, and window controls.
    Widget buildSeamlessTopBar({required bool showInlineBrand}) {
      return Container(
        height: 56,
        color: cs.surface,
        padding: EdgeInsets.only(
          left: isCompactWidth ? 14 : 18,
          right: DesktopWindowService.instance.isCustomFramelessActive
              ? (isCompactWidth ? 6 : 10)
              : (isCompactWidth ? 14 : 18),
        ),
        child: Row(
          children: [
            Expanded(
              child: DesktopDragArea(
                enableDoubleTapMaximize: true,
                child: SizedBox(
                  height: 56,
                  child: Row(
                    children: [
                      if (showInlineBrand) ...[
                        _buildAppLogo(
                          context,
                          size: isCompactWidth ? 24 : 26,
                          isConnected: isConnected,
                          ringColor: cs.surface,
                        ),
                        SizedBox(width: isCompactWidth ? 8 : 10),
                      ],
                      Flexible(
                        child: Text(
                          titleFor(effectiveTab),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.titleLarge?.copyWith(
                            fontSize: isCompactWidth ? 20 : 22,
                            height: 1.15,
                            fontWeight: FontWeight.w700,
                            letterSpacing: -0.2,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
            ...appBarActions,
            DesktopWindowControls(isZh: s.isZh),
          ],
        ),
      );
    }

    // Persistent bottom-right Start/Stop capsule FAB on Connect & LiveRoom tabs.
    // Dark mode uses calm tonal containers with a subtle rim.
    final showFab =
        effectiveTab == NavTab.connect || effectiveTab == NavTab.liveRoom;
    final showStopStyle = (isConnected && !isStartingNow) || isStoppingNow;
    final fabBg = showStopStyle
        ? cs.errorContainer
        : (isDark ? cs.primaryContainer : cs.primary);
    final fabFg = showStopStyle
        ? cs.onErrorContainer
        : (isDark ? cs.onPrimaryContainer : cs.onPrimary);
    final fabSide = isDark
        ? BorderSide(
            color: (showStopStyle ? cs.error : cs.primary)
                .withValues(alpha: 0.30),
            width: 1,
          )
        : BorderSide.none;
    final fabLabel = isStoppingNow
        ? s.t('正在断开', 'Disconnecting')
        : isStartingNow
            ? s.t('正在连接', 'Connecting')
            : isSwitchingNow
                ? s.t('正在切换', 'Switching')
                : isConnected
                    ? (activeCount > 1
                        ? s.t('断开当前', 'Disconnect Current')
                        : s.t('断开连接', 'Disconnect'))
                    : (c.busy
                        ? s.t('正在连接', 'Connecting')
                        : s.t('启动连接', 'Connect'));
    final Widget? primaryFab = showFab
        ? FloatingActionButton.extended(
            elevation: isDark ? 2 : 4,
            hoverElevation: isDark ? 4 : 6,
            focusElevation: isDark ? 4 : 6,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(18),
              side: fabSide,
            ),
            onPressed: (!c.coreConnected || c.busy) ? null : _onToggleFab,
            backgroundColor: fabBg,
            foregroundColor: fabFg,
            icon: SizedBox(
              width: 24,
              height: 24,
              child: Center(
                child: AnimatedSwitcher(
                  duration: kMd3ShortDuration,
                  switchInCurve: kMd3EmphasizedDecelerate,
                  transitionBuilder: (child, anim) => FadeTransition(
                    opacity: anim,
                    child: ScaleTransition(
                      scale: Tween<double>(begin: 0.78, end: 1.0).animate(anim),
                      child: child,
                    ),
                  ),
                  child: (c.busy || session.isStarting)
                      ? SizedBox(
                          key: const ValueKey('fab-loading'),
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(
                            strokeWidth: 2.2,
                            color: fabFg,
                          ),
                        )
                      : Icon(
                          key: ValueKey(showStopStyle ? 'fab-stop' : 'fab-play'),
                          showStopStyle
                              ? Icons.stop_rounded
                              : Icons.play_arrow_rounded,
                        ),
                ),
              ),
            ),
            extendedPadding: const EdgeInsets.symmetric(horizontal: 20),
            extendedIconLabelSpacing: 8,
            label: ConstrainedBox(
              constraints: const BoxConstraints(minWidth: 68),
              child: Padding(
                padding: EdgeInsets.only(bottom: kWindowsCjkButtonBottomLift),
                child: Text(
                  fabLabel,
                  textAlign: TextAlign.center,
                  style: const TextStyle(
                    fontWeight: FontWeight.w700,
                    height: 1.2,
                    leadingDistribution: TextLeadingDistribution.even,
                  ),
                ),
              ),
            ),
          )
        : null;

    final bodyContent = Column(
      children: [
        if (!c.coreConnected && c.connectionBannerError != null)
          MaterialBanner(
            backgroundColor: cs.errorContainer,
            content: Text(
              c.connectionBannerError!,
              style: TextStyle(color: cs.onErrorContainer),
            ),
            leading: Icon(
              Icons.warning_amber_rounded,
              color: cs.onErrorContainer,
            ),
            actions: [
              TextButton.icon(
                onPressed: () async {
                  final report = c.buildSanitizedDiagnosticLog(errorsOnly: true);
                  await Clipboard.setData(ClipboardData(text: report));
                  if (context.mounted) {
                    context.showToast(
                      s.t('已复制脱敏错误日志', 'Sanitized error log copied'),
                    );
                  }
                },
                icon: const Icon(Icons.copy_rounded, size: 15),
                label: Text(s.t('复制错误', 'Copy Error')),
              ),
              TextButton(
                onPressed: c.busy ? null : c.retryConnect,
                child: Text(s.t('重试', 'Retry')),
              ),
            ],
          )
        else if (!c.coreConnected && _startupGraceElapsed)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 8),
            color: cs.surfaceContainerHigh,
            child: Row(
              children: [
                SizedBox(
                  width: 14,
                  height: 14,
                  child: CircularProgressIndicator(
                    strokeWidth: 2,
                    color: cs.primary,
                  ),
                ),
                const SizedBox(width: 10),
                Text(
                  s.t('正在启动本地核心引擎…', 'Starting local core engine…'),
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: cs.onSurfaceVariant,
                  ),
                ),
              ],
            ),
          ),
        Expanded(
          child: _KeepAliveTabDeck(
            activeTab: effectiveTab,
            visibleTabs: visibleTabs,
            horizontalAxis: isCompactWidth,
            pageBuilder: buildPageFor,
          ),
        ),
      ],
    );

    // Subtle 1px desktop frame hairline lives inside the home route (below Navigator's modal
    // scrim) so dialogs dim the entire window cleanly edge-to-edge with zero bright rim.
    Widget wrapShellChrome(Widget scaffold) {
      Widget wrapped = AnnotatedRegion<SystemUiOverlayStyle>(
        value: systemOverlayStyle,
        child: scaffold,
      );
      if (!DesktopWindowService.instance.isCustomFramelessActive) {
        return wrapped;
      }
      return ValueListenableBuilder<bool>(
        valueListenable: DesktopWindowService.instance.maximizedNotifier,
        builder: (_, isMaximized, child) {
          if (isMaximized) return child!;
          final isDarkFrame = Theme.of(context).brightness == Brightness.dark;
          return DecoratedBox(
            position: DecorationPosition.foreground,
            decoration: BoxDecoration(
              border: Border.all(
                color: cs.outlineVariant.withValues(
                  alpha: isDarkFrame ? 0.55 : 0.35,
                ),
                width: 1,
              ),
            ),
            child: child!,
          );
        },
        child: wrapped,
      );
    }

    if (isCompactWidth) {
      return wrapShellChrome(
        PopScope(
          canPop: effectiveTab == NavTab.connect,
          onPopInvokedWithResult: (didPop, _) {
            if (!didPop && effectiveTab != NavTab.connect) {
              _selectTab(NavTab.connect);
            }
          },
          child: Scaffold(
            body: SafeArea(
              bottom: false,
              child: Column(
                children: [
                  buildSeamlessTopBar(showInlineBrand: true),
                  Expanded(child: bodyContent),
                ],
              ),
            ),
            floatingActionButton: primaryFab,
            bottomNavigationBar: NavigationBar(
              selectedIndex: selectedIndex,
              onDestinationSelected: (i) => _selectTab(visibleTabs[i]),
              destinations: visibleTabs
                  .map(
                    (tab) => NavigationDestination(
                      icon: iconFor(tab, selected: false),
                      selectedIcon: iconFor(tab, selected: true),
                      label: labelFor(tab),
                    ),
                  )
                  .toList(),
            ),
          ),
        ),
      );
    }

    return wrapShellChrome(
      PopScope(
        canPop: effectiveTab == NavTab.connect,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop && effectiveTab != NavTab.connect) {
            _selectTab(NavTab.connect);
          }
        },
        child: Scaffold(
          floatingActionButton: primaryFab,
          body: SafeArea(
            top: Platform.isAndroid,
            bottom: false,
            child: Row(
        children: [
          // Full-height unified left sidebar with symmetric hitboxes.
          LayoutBuilder(
            builder: (ctx, constraints) {
              return Container(
                width: 74,
                color: cs.surfaceContainerLow,
                child: SingleChildScrollView(
                  child: ConstrainedBox(
                    constraints: BoxConstraints(
                      minHeight: constraints.maxHeight,
                    ),
                    child: IntrinsicHeight(
                      child: Column(
                        key: const ValueKey('desktop-sidebar-rail'),
                        children: [
                          DesktopDragArea(
                            enableDoubleTapMaximize: true,
                            child: Padding(
                              padding: const EdgeInsets.only(top: 15, bottom: 18),
                              child: Column(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  _buildAppLogo(
                                    context,
                                    size: 34,
                                    isConnected: isConnected,
                                    ringColor: cs.surfaceContainerLow,
                                  ),
                                  const SizedBox(height: 4),
                                  Text(
                                    'LanLink',
                                    style: theme.textTheme.labelMedium?.copyWith(
                                      fontWeight: FontWeight.w800,
                                      letterSpacing: -0.2,
                                      color: cs.onSurface,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                          for (var i = 0; i < visibleTabs.length; i++) ...[
                            if (i > 0) const SizedBox(height: 6),
                            _SidebarNavItem(
                              selected: i == selectedIndex,
                              icon: iconFor(visibleTabs[i], selected: false),
                              selectedIcon:
                                  iconFor(visibleTabs[i], selected: true),
                              label: labelFor(visibleTabs[i]),
                              onTap: () => _selectTab(visibleTabs[i]),
                            ),
                          ],
                          const Spacer(),
                          Padding(
                            padding: const EdgeInsets.only(top: 8, bottom: 10),
                            child: Text(
                              'v${c.snapshot.coreVersion}',
                              style: theme.textTheme.labelSmall?.copyWith(
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              );
            },
          ),
          const VerticalDivider(width: 1),
          Expanded(
            child: Column(
              children: [
                buildSeamlessTopBar(showInlineBrand: false),
                Expanded(child: bodyContent),
              ],
            ),
          ),
        ],
      ),
        ),
      ),
      ),
    );
  }
}

/// Desktop sidebar item with symmetric hitboxes and pill-only MD3 hover/press feedback.
class _SidebarNavItem extends StatefulWidget {
  const _SidebarNavItem({
    required this.selected,
    required this.icon,
    required this.selectedIcon,
    required this.label,
    required this.onTap,
  });

  final bool selected;
  final Widget icon;
  final Widget selectedIcon;
  final String label;
  final VoidCallback onTap;

  @override
  State<_SidebarNavItem> createState() => _SidebarNavItemState();
}

class _SidebarNavItemState extends State<_SidebarNavItem> {
  bool _hovered = false;
  bool _pressed = false;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final labelStyle = widget.selected
        ? theme.navigationRailTheme.selectedLabelTextStyle
        : theme.navigationRailTheme.unselectedLabelTextStyle;
    final pillColor = widget.selected
        ? cs.secondaryContainer
        : (_pressed
            ? cs.onSurface.withValues(alpha: 0.10)
            : (_hovered
                ? cs.onSurface.withValues(alpha: 0.06)
                : Colors.transparent));

    return Semantics(
      button: true,
      selected: widget.selected,
      label: widget.label,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hovered = true),
        onExit: (_) => setState(() {
          _hovered = false;
          _pressed = false;
        }),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onTap,
          onTapDown: (_) => setState(() => _pressed = true),
          onTapUp: (_) => setState(() => _pressed = false),
          onTapCancel: () => setState(() => _pressed = false),
          child: SizedBox(
            width: 62,
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 4),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  AnimatedContainer(
                    duration: kMd3ShortDuration,
                    curve: kMd3EmphasizedDecelerate,
                    width: 56,
                    height: 32,
                    decoration: BoxDecoration(
                      color: pillColor,
                      borderRadius: BorderRadius.circular(16),
                    ),
                    alignment: Alignment.center,
                    child: IconTheme(
                      data: IconThemeData(
                        size: 22,
                        color: widget.selected
                            ? cs.onSecondaryContainer
                            : cs.onSurfaceVariant,
                      ),
                      child: widget.selected ? widget.selectedIcon : widget.icon,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    widget.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: labelStyle,
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Lazily-mounted keep-alive tab deck with true dual-layer GPU texture crossfade +
/// directional shared-axis glide (horizontal on bottom nav, vertical on desktop rail)
/// and staggered post-frame pre-warming so even the very first tap runs silky-smooth.
class _KeepAliveTabDeck extends StatefulWidget {
  const _KeepAliveTabDeck({
    required this.activeTab,
    required this.visibleTabs,
    required this.horizontalAxis,
    required this.pageBuilder,
  });

  final NavTab activeTab;
  final List<NavTab> visibleTabs;
  final bool horizontalAxis;
  final Widget Function(NavTab tab) pageBuilder;

  @override
  State<_KeepAliveTabDeck> createState() => _KeepAliveTabDeckState();
}

class _KeepAliveTabDeckState extends State<_KeepAliveTabDeck>
    with SingleTickerProviderStateMixin {
  late final AnimationController _ctrl;
  final Set<NavTab> _mountedTabs = <NavTab>{};
  NavTab? _previousTab;
  int _direction = 1; // +1 forward (right/down), -1 backward (left/up)
  Timer? _prewarmTimer;

  @override
  void initState() {
    super.initState();
    _mountedTabs.add(widget.activeTab);
    _ctrl = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 210),
      value: 1.0,
    )..addStatusListener((status) {
        if (status == AnimationStatus.completed && _previousTab != null) {
          if (mounted) setState(() => _previousTab = null);
        }
      });

    // Stagger pre-warming of sibling tabs shortly after first frame so first-tap
    // tab transitions never stall on initial widget/text layout.
    _scheduleNextPrewarm();
  }

  void _scheduleNextPrewarm() {
    _prewarmTimer?.cancel();
    _prewarmTimer = Timer(const Duration(milliseconds: 140), () {
      if (!mounted) return;
      for (final tab in widget.visibleTabs) {
        if (!_mountedTabs.contains(tab)) {
          setState(() => _mountedTabs.add(tab));
          _scheduleNextPrewarm();
          return;
        }
      }
    });
  }

  @override
  void didUpdateWidget(covariant _KeepAliveTabDeck oldWidget) {
    super.didUpdateWidget(oldWidget);
    _mountedTabs.removeWhere((t) => !widget.visibleTabs.contains(t));
    if (_previousTab != null && !widget.visibleTabs.contains(_previousTab)) {
      _previousTab = null;
    }
    _mountedTabs.add(widget.activeTab);
    if (oldWidget.activeTab != widget.activeTab) {
      final oldIdx = widget.visibleTabs.indexOf(oldWidget.activeTab);
      final newIdx = widget.visibleTabs.indexOf(widget.activeTab);
      _direction = (oldIdx >= 0 && newIdx >= 0 && newIdx < oldIdx) ? -1 : 1;
      _previousTab =
          widget.visibleTabs.contains(oldWidget.activeTab) ? oldWidget.activeTab : null;
      _ctrl.forward(from: 0.0);
    }
  }

  @override
  void dispose() {
    _prewarmTimer?.cancel();
    _ctrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final disableAnims = MediaQuery.disableAnimationsOf(context);
    final glidePx = widget.horizontalAxis ? 14.0 : 8.0;

    // Build page subtrees ONCE per parent rebuild (outside AnimatedBuilder) so
    // every frame of the 210ms crossfade only updates GPU opacity/transform layers.
    final builtPages = <NavTab, Widget>{
      for (final tab in widget.visibleTabs)
        if (_mountedTabs.contains(tab))
          tab: RepaintBoundary(
            child: widget.pageBuilder(tab),
          ),
    };

    return AnimatedBuilder(
      animation: _ctrl,
      builder: (context, _) {
        final t = disableAnims ? 1.0 : Curves.easeOutCubic.transform(_ctrl.value);
        final isTransitioning = _previousTab != null && t < 1.0;

        return Stack(
          fit: StackFit.expand,
          alignment: Alignment.topCenter,
          children: [
            for (final tab in widget.visibleTabs)
              if (builtPages.containsKey(tab))
                _buildTabLayer(
                  tab: tab,
                  page: builtPages[tab]!,
                  isActive: tab == widget.activeTab,
                  isOutgoing: isTransitioning && tab == _previousTab,
                  t: t,
                  glidePx: glidePx,
                ),
          ],
        );
      },
    );
  }

  Widget _buildTabLayer({
    required NavTab tab,
    required Widget page,
    required bool isActive,
    required bool isOutgoing,
    required double t,
    required double glidePx,
  }) {
    final visible = isActive || isOutgoing;
    final double opacity = isActive ? t : (isOutgoing ? (1.0 - t) : 0.0);
    final double shift = isActive
        ? (1.0 - t) * glidePx * _direction
        : (isOutgoing ? -t * (glidePx * 0.5) * _direction : 0.0);
    final Offset offset =
        widget.horizontalAxis ? Offset(shift, 0) : Offset(0, shift);

    // Always keep the exact same Transform -> Opacity -> page widget hierarchy so Flutter
    // never unmounts & remounts tab subtrees when opacity/shift reaches 1.0/0.0 (which caused
    // LiveRoomPage member items to replay entrance animations & jitter on mobile tab switches!).
    final Widget child = Transform.translate(
      offset: visible ? offset : Offset.zero,
      child: Opacity(
        opacity: visible ? opacity.clamp(0.0, 1.0) : 0.0,
        child: page,
      ),
    );

    return Offstage(
      key: ValueKey('tab-slot-${tab.name}'),
      offstage: !visible,
      child: IgnorePointer(
        ignoring: !isActive,
        child: TickerMode(
          enabled: isActive,
          child: child,
        ),
      ),
    );
  }
}

/// Enables mouse & trackpad drag scrolling across all horizontal/vertical scroll views on desktop.
class _LanLinkScrollBehavior extends MaterialScrollBehavior {
  const _LanLinkScrollBehavior();

  @override
  Set<PointerDeviceKind> get dragDevices => const {
        PointerDeviceKind.touch,
        PointerDeviceKind.mouse,
        PointerDeviceKind.trackpad,
        PointerDeviceKind.stylus,
        PointerDeviceKind.invertedStylus,
        PointerDeviceKind.unknown,
      };
}
