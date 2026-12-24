import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show PlatformDispatcher, Size;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart' show WidgetsBinding;
import 'package:tray_manager/tray_manager.dart';
import 'package:window_manager/window_manager.dart';

import '../utils/win_titlebar.dart';

/// Encapsulates Windows frameless window management & system tray residency.
/// Safely no-ops on unsupported platforms and during Flutter widget tests.
class DesktopWindowService with TrayListener, WindowListener {
  DesktopWindowService._();
  static final DesktopWindowService instance = DesktopWindowService._();

  bool _initialized = false;
  bool _windowRevealed = false;
  bool _windowRevealCompleted = false;
  bool _startHidden = false;
  bool _trayReady = false;
  bool _isMaximized = false;
  bool? _lastTrayIconConnected;
  String _lastMenuSignature = '';
  String _desiredMenuSignature = '';
  int _trayUpdateGen = 0;
  Timer? _resizeSaveTimer;

  final ValueNotifier<bool> maximizedNotifier = ValueNotifier<bool>(false);

  VoidCallback? _onShowRequested;
  VoidCallback? _onStopSessionRequested;
  VoidCallback? _onStopAllSessionsRequested;
  Future<void> Function()? _onCloseRequested;
  Future<void> Function()? _onExitAppRequested;
  VoidCallback? onFrameThemeResyncRequested;

  bool get isDesktopWindowActive =>
      _initialized && (Platform.isWindows || Platform.isLinux);
  bool get isCustomFramelessActive => _initialized && Platform.isWindows;
  bool get isTrayReady => _trayReady;
  bool get isMaximized => _isMaximized;

  File? _windowStateFile() {
    try {
      if (Platform.isLinux) {
        final sep = Platform.pathSeparator;
        final xdgConfig = Platform.environment['XDG_CONFIG_HOME'];
        if (xdgConfig != null && xdgConfig.isNotEmpty) {
          return File('$xdgConfig${sep}lanlink${sep}window_state.json');
        }
        final home = Platform.environment['HOME'];
        if (home == null || home.isEmpty) return null;
        return File(
          '$home$sep.config${sep}lanlink${sep}window_state.json',
        );
      }
      final appData = Platform.environment['APPDATA'];
      if (appData == null || appData.isEmpty) return null;
      return File('$appData${Platform.pathSeparator}LanLink${Platform.pathSeparator}window_state.json');
    } catch (_) {
      return null;
    }
  }

  /// Loads user's last saved window size (if any), falling back to a crisp 920x640 default
  /// clamped only so tiny laptop screens (e.g. 1366x768) never overflow.
  Size _resolveInitialWindowSize() {
    var w = 920.0;
    var h = 640.0;

    final file = _windowStateFile();
    if (file != null && file.existsSync()) {
      try {
        final raw = jsonDecode(file.readAsStringSync());
        if (raw is Map<String, dynamic>) {
          final sw = (raw['width'] as num?)?.toDouble();
          final sh = (raw['height'] as num?)?.toDouble();
          if (sw != null && sw.isFinite && sh != null && sh.isFinite) {
            w = sw.clamp(400.0, 1600.0);
            h = sh.clamp(480.0, 1080.0);
          }
        }
      } catch (_) {}
    }

    try {
      final displays = PlatformDispatcher.instance.displays;
      if (displays.isNotEmpty) {
        final d = displays.first;
        final dpr = d.devicePixelRatio > 0 ? d.devicePixelRatio : 1.0;
        final logicalW = d.size.width / dpr;
        final logicalH = d.size.height / dpr;
        if (logicalW >= 480 && logicalH >= 480) {
          w = w.clamp(400.0, (logicalW * 0.90).clamp(400.0, 1600.0));
          h = h.clamp(480.0, (logicalH * 0.88).clamp(480.0, 1080.0));
        }
      }
    } catch (_) {}

    return Size(w, h);
  }

  /// Resets the Windows window back to the default size (clamped to current display), centered,
  /// and deletes saved window geometry so the actual applied size is returned accurately.
  Future<Size> resetWindowSize() async {
    _resizeSaveTimer?.cancel();
    _resizeSaveTimer = null;
    try {
      final file = _windowStateFile();
      if (file != null && file.existsSync()) {
        await file.delete();
      }
    } catch (_) {}
    final target = _resolveInitialWindowSize();
    if (!isDesktopWindowActive) return target;
    try {
      if (await windowManager.isMaximized()) {
        await windowManager.unmaximize();
      }
      await windowManager.setSize(target);
      await windowManager.center();
    } catch (_) {}
    return target;
  }

  void _scheduleSaveWindowSize() {
    if (!_initialized || _isMaximized) return;
    _resizeSaveTimer?.cancel();
    _resizeSaveTimer = Timer(const Duration(milliseconds: 450), () async {
      if (!_initialized || _isMaximized) return;
      try {
        if (await windowManager.isMaximized() ||
            await windowManager.isMinimized()) {
          return;
        }
        final size = await windowManager.getSize();
        if (size.width < 400 || size.height < 480) return;
        final file = _windowStateFile();
        if (file == null) return;
        await file.parent.create(recursive: true);
        await file.writeAsString(
          jsonEncode({
            'width': size.width.round(),
            'height': size.height.round(),
          }),
        );
      } catch (_) {}
    });
  }

  /// Must be called from `main()` before `runApp()` on Windows/Linux.
  Future<void> initWindow({bool startHidden = false}) async {
    if (!(Platform.isWindows || Platform.isLinux) || _initialized) return;
    _startHidden = startHidden;
    if (Platform.isLinux) {
      try {
        await windowManager.ensureInitialized();
        final initialSize = _resolveInitialWindowSize();
        final options = WindowOptions(
          size: initialSize,
          minimumSize: const Size(420, 500),
          center: true,
          title: 'LanLink',
        );
        await windowManager.waitUntilReadyToShow(options, () async {
          await windowManager.setPreventClose(true);
          if (startHidden) {
            await windowManager.hide();
          } else {
            await windowManager.show();
            await windowManager.focus();
          }
        });
        _isMaximized = await windowManager.isMaximized();
        maximizedNotifier.value = _isMaximized;
        windowManager.addListener(this);
        _initialized = true;
        _windowRevealed = true;
        _windowRevealCompleted = true;
      } catch (_) {
        _initialized = false;
      }
      return;
    }
    try {
      await windowManager.ensureInitialized();
      final initialSize = _resolveInitialWindowSize();
      final options = WindowOptions(
        size: initialSize,
        minimumSize: const Size(400, 480),
        center: true,
        title: 'LanLink',
        windowButtonVisibility: false,
      );
      await windowManager.waitUntilReadyToShow(options, () async {
        // Use true frameless mode + native DWM shadow instead of `TitleBarStyle.hidden`:
        // `window_manager` 0.5.x hardcodes an 8px left/right/bottom WM_NCCALCSIZE gutter for
        // `TitleBarStyle.hidden`, which Windows renders as a U-shaped black outer border.
        // Cloak the HWND via DWMWA_CLOAK before showing so Flutter's GPU compositor renders
        // its first real frames invisibly — zero black box & zero white DWM top-bar flash.
        setWindowsCloaked(true);
        await windowManager.setAsFrameless();
        await windowManager.setHasShadow(true);
        await windowManager.setPreventClose(true);
        if (startHidden) {
          await windowManager.hide();
          setWindowsCloaked(false);
        }
      });
      _isMaximized = await windowManager.isMaximized();
      maximizedNotifier.value = _isMaximized;
      windowManager.addListener(this);
      _initialized = true;
      if (startHidden) {
        _windowRevealed = true;
        _windowRevealCompleted = true;
      } else {
        // Safety net: guarantee window becomes visible & uncloaked even if post-frame hook is delayed,
        // without prematurely uncloaking while revealWindowAfterFirstFrame() is mid-flight.
        Timer(const Duration(milliseconds: 1200), () {
          if (!_windowRevealed) {
            unawaited(revealWindowAfterFirstFrame());
          } else if (!_windowRevealCompleted) {
            setWindowsCloaked(false);
          }
        });
      }
    } catch (_) {
      setWindowsCloaked(false);
      _initialized = false;
    }
  }

  /// Reveals the configured frameless window cleanly once Flutter's GPU surface has painted.
  Future<void> revealWindowAfterFirstFrame() async {
    if (!isDesktopWindowActive || _windowRevealed || _startHidden) return;
    _windowRevealed = true;
    try {
      setWindowsCloaked(true);
      await windowManager.show();
      // Let Flutter's rasterizer commit real painted frames into the visible DWM swapchain
      // while cloaked so the first visible frame is 100% the finished MD3 UI.
      await WidgetsBinding.instance.endOfFrame;
      await Future<void>.delayed(const Duration(milliseconds: 90));
      await WidgetsBinding.instance.endOfFrame;
    } catch (_) {
    } finally {
      _windowRevealCompleted = true;
      setWindowsCloaked(false);
    }
    try {
      await windowManager.focus();
    } catch (_) {}
  }

  /// Registers the Windows system tray icon and interactive menu.
  Future<void> initTray({
    required VoidCallback onShowRequested,
    required VoidCallback onStopSessionRequested,
    VoidCallback? onStopAllSessionsRequested,
    required Future<void> Function() onCloseRequested,
    required Future<void> Function() onExitAppRequested,
    bool initialIsZh = true,
  }) async {
    _onShowRequested = onShowRequested;
    _onStopSessionRequested = onStopSessionRequested;
    _onStopAllSessionsRequested = onStopAllSessionsRequested;
    _onCloseRequested = onCloseRequested;
    _onExitAppRequested = onExitAppRequested;

    if (!isDesktopWindowActive || _trayReady) return;
    try {
      await trayManager.setIcon(
        Platform.isWindows ? 'assets/app_icon.ico' : 'assets/app_icon.png',
      );
      await trayManager.setToolTip('LanLink');
      trayManager.addListener(this);
      _trayReady = true;
      await updateTrayStatus(
        isConnected: false,
        roomLabel: null,
        playerCount: 0,
        activeSessionCount: 0,
        isZh: initialIsZh,
      );
    } catch (_) {
      trayManager.removeListener(this);
      _trayReady = false;
    }
  }

  /// Dynamically syncs tray tooltip & context menu when connection state changes.
  /// Generation-guarded so rapid concurrent notifications never finish out of order.
  Future<void> updateTrayStatus({
    required bool isConnected,
    required String? roomLabel,
    required int playerCount,
    int activeSessionCount = 0,
    required bool isZh,
  }) async {
    if (!_trayReady) return;
    final sig =
        '$isConnected|${roomLabel ?? ""}|$playerCount|$activeSessionCount|$isZh';
    if (sig == _lastMenuSignature && sig == _desiredMenuSignature) return;
    _desiredMenuSignature = sig;
    final myGen = ++_trayUpdateGen;

    final statusText = isConnected
        ? (isZh
            ? '联机中 · ${roomLabel ?? "房间"} ($playerCount 人)'
            : 'Connected · ${roomLabel ?? "Room"} ($playerCount)')
        : (isZh ? '未连接' : 'Disconnected');

    try {
      if (_lastTrayIconConnected != isConnected) {
        await trayManager.setIcon(
          Platform.isWindows
              ? (isConnected
                  ? 'assets/app_icon_active.ico'
                  : 'assets/app_icon.ico')
              : 'assets/app_icon.png',
        );
        if (myGen != _trayUpdateGen || !_trayReady) return;
        _lastTrayIconConnected = isConnected;
      }
      await trayManager.setToolTip('LanLink — $statusText');
      if (myGen != _trayUpdateGen || !_trayReady) return;
      await trayManager.setContextMenu(
        Menu(
          items: [
            MenuItem(
              key: 'status',
              label: statusText,
              disabled: true,
            ),
            MenuItem.separator(),
            MenuItem(
              key: 'show_window',
              label: isZh ? '打开 LanLink' : 'Open LanLink',
            ),
            if (isConnected)
              MenuItem(
                key: 'stop_session',
                label: activeSessionCount > 1
                    ? (isZh ? '断开当前房间' : 'Disconnect Focused Room')
                    : (isZh ? '断开当前联机' : 'Disconnect Room'),
              ),
            if (isConnected && activeSessionCount > 1)
              MenuItem(
                key: 'stop_all_sessions',
                label: isZh
                    ? '断开全部房间 ($activeSessionCount)'
                    : 'Disconnect All ($activeSessionCount)',
              ),
            MenuItem.separator(),
            MenuItem(
              key: 'exit_app',
              label: isZh ? '彻底退出' : 'Exit LanLink',
            ),
          ],
        ),
      );
      if (myGen == _trayUpdateGen) {
        _lastMenuSignature = sig;
      }
    } catch (_) {}
  }

  Future<bool> showFromTray() async {
    if (!isDesktopWindowActive) return false;
    try {
      setWindowsCloaked(false);
      if (await windowManager.isMinimized()) {
        await windowManager.restore();
      }
      await windowManager.show();
    } catch (e, st) {
      debugPrint('DesktopWindowService: showFromTray failed: $e\n$st');
      return false;
    }
    try {
      await windowManager.focus();
    } catch (e) {
      debugPrint('DesktopWindowService: showFromTray focus failed: $e');
    }
    _onShowRequested?.call();
    return true;
  }

  Future<void> hideToTray() async {
    if (!isDesktopWindowActive) return;
    try {
      await windowManager.hide();
    } catch (_) {}
  }

  Future<void> minimize() async {
    if (!isDesktopWindowActive) return;
    try {
      await windowManager.minimize();
    } catch (_) {}
  }

  Future<void> toggleMaximize() async {
    if (!isDesktopWindowActive) return;
    try {
      if (await windowManager.isMaximized()) {
        await windowManager.unmaximize();
      } else {
        await windowManager.maximize();
      }
    } catch (_) {}
  }

  Future<void> triggerClose() async {
    try {
      if (_onCloseRequested != null) {
        await _onCloseRequested!();
      } else if (isDesktopWindowActive) {
        await destroyAndExit();
      }
    } catch (e, st) {
      debugPrint('DesktopWindowService: triggerClose failed: $e\n$st');
    }
  }

  /// Cleans up tray icon and destroys the native window so process exits cleanly with zero residue.
  Future<void> destroyAndExit() async {
    _resizeSaveTimer?.cancel();
    _resizeSaveTimer = null;
    if (_trayReady) {
      try {
        trayManager.removeListener(this);
        await trayManager.destroy();
      } catch (_) {}
      _trayReady = false;
    }
    if (_initialized) {
      try {
        windowManager.removeListener(this);
        await windowManager.setPreventClose(false);
        await windowManager.destroy();
      } catch (_) {}
      _initialized = false;
    }
  }

  // ==================== WindowListener ====================

  @override
  void onWindowClose() {
    if (_onCloseRequested != null) {
      unawaited(_onCloseRequested!().catchError((Object e) {
        debugPrint('DesktopWindowService: onWindowClose handler failed: $e');
      }));
    } else if (isDesktopWindowActive) {
      unawaited(destroyAndExit().catchError((Object e) {
        debugPrint('DesktopWindowService: destroyAndExit failed: $e');
      }));
    }
  }

  @override
  void onWindowMaximize() {
    _isMaximized = true;
    maximizedNotifier.value = true;
  }

  @override
  void onWindowUnmaximize() {
    _isMaximized = false;
    maximizedNotifier.value = false;
    onFrameThemeResyncRequested?.call();
  }

  @override
  void onWindowRestore() {
    onFrameThemeResyncRequested?.call();
  }

  @override
  void onWindowResized() {
    _scheduleSaveWindowSize();
  }

  // ==================== TrayListener ====================

  @override
  void onTrayIconMouseDown() {
    unawaited(showFromTray());
  }

  @override
  void onTrayIconRightMouseDown() {
    unawaited(trayManager.popUpContextMenu().catchError((Object e) {
      debugPrint('DesktopWindowService: popUpContextMenu failed: $e');
    }));
  }

  @override
  void onTrayMenuItemClick(MenuItem menuItem) {
    switch (menuItem.key) {
      case 'show_window':
        unawaited(showFromTray());
      case 'stop_session':
        _onStopSessionRequested?.call();
      case 'stop_all_sessions':
        (_onStopAllSessionsRequested ?? _onStopSessionRequested)?.call();
      case 'exit_app':
        final onExit = _onExitAppRequested;
        if (onExit != null) {
          unawaited(onExit().catchError((Object e) {
            debugPrint('DesktopWindowService: exit request failed: $e');
          }));
        }
    }
  }
}
