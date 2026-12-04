import 'dart:async';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'pages/dashboard_page.dart';
import 'pages/games_page.dart';
import 'pages/live_room_page.dart';
import 'pages/relays_page.dart';
import 'pages/settings_page.dart';
import 'services/desktop_window_service.dart';
import 'state/app_controller.dart';
import 'theme/md3_theme.dart';
import 'utils/ui_helpers.dart';
import 'utils/win_titlebar.dart';
import 'widgets/md3_motion.dart';
import 'widgets/room_dialogs.dart';
import 'widgets/tun_helper.dart';
import 'widgets/update_dialog.dart';
import 'widgets/window_title_bar.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  if (Platform.isWindows) {
    await DesktopWindowService.instance.initWindow();
  }
  runApp(const LanLinkApp());
}

/// Strongly typed navigation tabs (avoids fragile integer indexing when the live Room tab appears/disappears).
enum NavTab { connect, liveRoom, games, relays, settings }

class LanLinkApp extends StatefulWidget {
  const LanLinkApp({super.key});

  @override
  State<LanLinkApp> createState() => _LanLinkAppState();
}

class _LanLinkAppState extends State<LanLinkApp> with WidgetsBindingObserver {
  final GlobalKey<NavigatorState> _navKey = GlobalKey<NavigatorState>();
  late final AppController _controller;
  late final AppLifecycleListener _lifecycleListener;
  bool _exitDialogOpen = false;
  bool _exiting = false;
  String? _cachedSeedHex;
  ThemeData? _cachedLightTheme;
  ThemeData? _cachedDarkTheme;
  bool? _lastNativeTitlebarDark;
  Color? _lastNativeSurfaceColor;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _controller = AppController();
    _controller.addListener(_syncTrayStatus);
    _controller.init();

    _lifecycleListener = AppLifecycleListener(
      onExitRequested: _handleExitRequested,
    );

    if (DesktopWindowService.instance.isDesktopWindowActive) {
      unawaited(
        DesktopWindowService.instance.initTray(
          onShowRequested: () {},
          onStopSessionRequested: () {
            unawaited(_controller.stopSession());
          },
          onCloseRequested: _handleWindowCloseButton,
          onExitAppRequested: _exitAppCompletely,
        ),
      );
    }
  }

  void _syncTrayStatus() {
    if (!DesktopWindowService.instance.isTrayReady) return;
    final snap = _controller.snapshot;
    unawaited(
      DesktopWindowService.instance.updateTrayStatus(
        isConnected: snap.session.isConnected,
        roomLabel: snap.activeRoom?.label ?? snap.session.roomName,
        playerCount: snap.playerPeers.length,
        isZh: _controller.strings.isZh,
      ),
    );
  }

  /// Handles clicking the window close button (`×`) or Alt+F4 on Windows.
  Future<void> _handleWindowCloseButton() async {
    if (_exiting) return;
    final sessionActive = _controller.snapshot.session.isActive;

    // Not connected -> exit cleanly with zero lingering processes or file locks.
    if (!sessionActive) {
      await _exitAppCompletely();
      return;
    }

    // Connected + closeToTray enabled -> silently minimize to Windows system tray!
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
    final choice = await showMd3Dialog<String>(
      context: ctx,
      builder: (dCtx) => AlertDialog(
        icon: const Icon(Icons.power_settings_new_rounded),
        title: Text(s.t('正在联机中，如何处理窗口？', 'Active Room — Close or Hide?')),
        content: Text(
          s.t(
            '你可以将 LanLink 最小化到右下角系统托盘继续后台联机，或断开连接并彻底退出。',
            'Hide LanLink to the system tray to stay connected in the background, or disconnect and exit.',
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
    _exitDialogOpen = false;

    if (choice == 'tray') {
      await DesktopWindowService.instance.hideToTray();
    } else if (choice == 'exit') {
      await _exitAppCompletely();
    }
  }

  Future<void> _exitAppCompletely() async {
    if (_exiting) return;
    _exiting = true;
    await _controller.shutdownCleanly();
    await DesktopWindowService.instance.destroyAndExit();
    if (Platform.isWindows) {
      exit(0);
    }
  }

  Future<AppExitResponse> _handleExitRequested() async {
    if (DesktopWindowService.instance.isDesktopWindowActive) {
      unawaited(_handleWindowCloseButton());
      return AppExitResponse.cancel;
    }
    if (_controller.snapshot.session.isActive) {
      final ctx = _navKey.currentContext;
      if (ctx == null || !ctx.mounted || _exitDialogOpen) {
        return AppExitResponse.cancel;
      }
      _exitDialogOpen = true;
      final s = _controller.strings;
      final confirm = await showMd3Dialog<bool>(
        context: ctx,
        builder: (dCtx) => AlertDialog(
          icon: const Icon(Icons.power_settings_new_rounded),
          title: Text(s.t('正在联机中，确认退出？', 'Active Connection — Exit?')),
          content: Text(
            s.t(
              '关闭 LanLink 将断开当前虚拟局域网并清理后台进程，队友将立即掉线。',
              'Closing LanLink will disconnect your active room and stop background processes.',
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(dCtx, false),
              child: Text(s.t('保持联机', 'Stay Connected')),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(dCtx, true),
              child: Text(s.t('断开并退出', 'Disconnect & Exit')),
            ),
          ],
        ),
      );
      _exitDialogOpen = false;
      if (confirm != true) {
        return AppExitResponse.cancel;
      }
    }
    await _controller.shutdownCleanly();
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
    WidgetsBinding.instance.removeObserver(this);
    _controller.removeListener(_syncTrayStatus);
    _lifecycleListener.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _syncNativeWindowTheme(ThemeMode mode) {
    if (!Platform.isWindows) return;
    final effectiveDark = mode == ThemeMode.dark ||
        (mode == ThemeMode.system &&
            WidgetsBinding.instance.platformDispatcher.platformBrightness ==
                Brightness.dark);
    final surfaceColor =
        (effectiveDark ? _cachedDarkTheme! : _cachedLightTheme!)
            .colorScheme
            .surface;
    if (_lastNativeTitlebarDark != effectiveDark ||
        _lastNativeSurfaceColor != surfaceColor) {
      _lastNativeTitlebarDark = effectiveDark;
      _lastNativeSurfaceColor = surfaceColor;
      applyWindowsTitleBarTheme(
        isDark: effectiveDark,
        surfaceColor: surfaceColor,
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: _controller,
      builder: (context, _) {
        final seedHex = _controller.settings.seedColorHex;
        final mode = parseThemeMode(_controller.settings.themeMode);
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
        final uiScale = _controller.settings.uiScale.clamp(0.85, 1.25);
        return MaterialApp(
          navigatorKey: _navKey,
          title: 'LanLink',
          debugShowCheckedModeBanner: false,
          themeMode: mode,
          theme: _cachedLightTheme,
          darkTheme: _cachedDarkTheme,
          builder: (context, child) {
            if (child == null || (uiScale - 1.0).abs() < 0.001) {
              return child ?? const SizedBox.shrink();
            }
            final mq = MediaQuery.of(context);
            final scaledSize = Size(
              mq.size.width / uiScale,
              mq.size.height / uiScale,
            );
            return MediaQuery(
              data: mq.copyWith(size: scaledSize),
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

  @override
  void initState() {
    super.initState();
    _wasConnected = widget.controller.snapshot.session.isConnected;
    if (_wasConnected) {
      _activeTab = NavTab.liveRoom;
    }
    WidgetsBinding.instance.addObserver(this);
    widget.controller.addListener(_onControllerUpdated);
    widget.controller.onPeerNotification = _onPeerNotification;
  }

  @override
  void dispose() {
    if (widget.controller.onPeerNotification == _onPeerNotification) {
      widget.controller.onPeerNotification = null;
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

  void _onControllerUpdated() {
    final c = widget.controller;
    if (!_didInitialClipboardCheck && c.coreConnected) {
      _didInitialClipboardCheck = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        unawaited(_checkClipboardForInvite());
      });
    }

    final isNowConnected = c.snapshot.session.isConnected;
    final isTransitioning = c.snapshot.session.isStarting || c.busy;
    if (isNowConnected != _wasConnected) {
      _wasConnected = isNowConnected;
      if (!isNowConnected) {
        // Allow clipboard re-detection of a previously connected room's invite after disconnecting
        _lastPromptedClipboardCode = null;
      }
      if (mounted) {
        if (isNowConnected) {
          setState(() => _activeTab = NavTab.liveRoom);
        } else if (!isTransitioning && _activeTab == NavTab.liveRoom) {
          setState(() => _activeTab = NavTab.connect);
        }
      }
    } else if (!isNowConnected &&
        !isTransitioning &&
        _activeTab == NavTab.liveRoom &&
        mounted) {
      setState(() => _activeTab = NavTab.connect);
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
      if (c.snapshot.session.isConnected &&
          c.snapshot.session.roomName == payload.roomName) {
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
        final ready = await ensureCoreElevatedForRoom(context, c);
        if (!ready) return;
      }
      await c.toggleConnection();
    } catch (e) {
      if (mounted) context.showToast(e.toString());
    }
  }

  /// Crisp Material You vector logo: fixed container tone so all 6 seed colors (including greens)
  /// keep unmistakable contrast for the cutout-ring `primary` online status dot at bottom-right.
  Widget _buildAppLogo(
    BuildContext context, {
    required double size,
    required bool isConnected,
    Color? ringColor,
  }) {
    final cs = Theme.of(context).colorScheme;
    final dotSize = (size * 0.28).clamp(6.0, 9.0);
    return Stack(
      clipBehavior: Clip.none,
      children: [
        Container(
          width: size,
          height: size,
          decoration: BoxDecoration(
            color: cs.primaryContainer,
            borderRadius: BorderRadius.circular(size * 0.30),
          ),
          child: Icon(
            Icons.lan_rounded,
            size: size * 0.58,
            color: cs.onPrimaryContainer,
          ),
        ),
        if (isConnected)
          Positioned(
            right: -2.5,
            bottom: -2.5,
            child: Container(
              padding: const EdgeInsets.all(1.8),
              decoration: BoxDecoration(
                color: ringColor ?? cs.surfaceContainerLow,
                shape: BoxShape.circle,
              ),
              child: Md3PulseDot(
                active: true,
                color: cs.primary,
                size: dotSize,
              ),
            ),
          ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final c = widget.controller;
    final s = c.strings;
    final cs = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    final session = c.snapshot.session;
    final isConnected = session.isConnected;
    final playerCount = c.snapshot.playerPeers.length;
    final screenWidth = MediaQuery.sizeOf(context).width;
    final isCompactWidth = screenWidth < 620;
    final showActionLabels = screenWidth >= 820;
    final hasDesktopCaptionBar =
        DesktopWindowService.instance.isDesktopWindowActive;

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
          NavTab.games => s.navGames,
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
            ? Icons.sports_esports_rounded
            : Icons.sports_esports_outlined,
        NavTab.relays => selected ? Icons.dns_rounded : Icons.dns_outlined,
        NavTab.settings =>
          selected ? Icons.settings_rounded : Icons.settings_outlined,
        NavTab.liveRoom => Icons.groups_rounded,
      };
      return Icon(iconData);
    }

    Widget currentPage() => switch (effectiveTab) {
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

    final appBarActions = <Widget>[
      if (updateInfo != null && updateInfo.hasUpdate)
        Padding(
          padding: const EdgeInsets.only(right: 4),
          child: FilledButton.tonalIcon(
            style: FilledButton.styleFrom(
              visualDensity: VisualDensity.compact,
              backgroundColor: cs.tertiaryContainer,
              foregroundColor: cs.onTertiaryContainer,
              padding: const EdgeInsets.symmetric(horizontal: 10),
            ),
            onPressed: () => showUpdateDialog(
              context,
              c,
              onExitForUpdate: widget.onExitForUpdate,
            ),
            icon: const Icon(Icons.system_update_alt_rounded, size: 16),
            label: Text(
              showActionLabels
                  ? s.t(
                      '新版 v${updateInfo.latestVersion}',
                      'v${updateInfo.latestVersion}',
                    )
                  : 'v${updateInfo.latestVersion}',
              style: const TextStyle(fontWeight: FontWeight.w700),
            ),
          ),
        ),
      if (showActionLabels)
        TextButton.icon(
          style: TextButton.styleFrom(visualDensity: VisualDensity.compact),
          onPressed: c.coreConnected
              ? () => showNicknameDialog(context, c)
              : null,
          icon: const Icon(Icons.badge_outlined, size: 17),
          label: Text(
            c.settings.nickname,
            overflow: TextOverflow.ellipsis,
          ),
        )
      else
        IconButton(
          tooltip: s.t('修改昵称 (${c.settings.nickname})', 'Nickname'),
          visualDensity: VisualDensity.compact,
          onPressed: c.coreConnected
              ? () => showNicknameDialog(context, c)
              : null,
          icon: const Icon(Icons.badge_outlined, size: 19),
        ),
      IconButton(
        tooltip: isDark
            ? s.t('切换到浅色主题', 'Light Mode')
            : s.t('切换到深色主题', 'Dark Mode'),
        visualDensity: VisualDensity.compact,
        onPressed: () => c.toggleQuickBrightness(isDark),
        icon: Icon(
          isDark ? Icons.light_mode_outlined : Icons.dark_mode_outlined,
          size: 19,
        ),
      ),
    ];

    /// Page header row below the layered desktop caption bar (strictly aligned with NavigationRail top!).
    Widget buildPageHeader({required bool showInlineBrand}) {
      return Container(
        height: 50,
        color: cs.surface,
        padding: const EdgeInsets.only(left: 18, right: 12),
        child: Row(
          children: [
            Expanded(
              child: Row(
                children: [
                  if (showInlineBrand) ...[
                    _buildAppLogo(
                      context,
                      size: 24,
                      isConnected: isConnected,
                      ringColor: cs.surface,
                    ),
                    const SizedBox(width: 10),
                  ],
                  Flexible(
                    child: Text(
                      titleFor(effectiveTab),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.titleLarge?.copyWith(
                        fontWeight: FontWeight.w700,
                        letterSpacing: -0.2,
                      ),
                    ),
                  ),
                ],
              ),
            ),
            ...appBarActions,
          ],
        ),
      );
    }

    final Widget? topCaptionBar = hasDesktopCaptionBar
        ? DesktopCaptionBar(
            isZh: s.isZh,
            leading: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                _buildAppLogo(
                  context,
                  size: 20,
                  isConnected: isConnected,
                  ringColor: cs.surfaceContainerLow,
                ),
                const SizedBox(width: 8),
                Text(
                  'LanLink',
                  style: theme.textTheme.labelMedium?.copyWith(
                    fontWeight: FontWeight.w800,
                    letterSpacing: -0.1,
                    color: cs.onSurface,
                  ),
                ),
              ],
            ),
          )
        : null;

    // Persistent FlClash-style bottom-right Start/Stop capsule FAB on Connect & LiveRoom tabs.
    final showFab =
        effectiveTab == NavTab.connect || effectiveTab == NavTab.liveRoom;
    final Widget? primaryFab = showFab
        ? FloatingActionButton.extended(
            onPressed: (!c.coreConnected || c.busy) ? null : _onToggleFab,
            backgroundColor: isConnected
                ? cs.errorContainer
                : cs.primaryContainer,
            foregroundColor: isConnected
                ? cs.onErrorContainer
                : cs.onPrimaryContainer,
            icon: AnimatedSwitcher(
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
                        color: isConnected
                            ? cs.onErrorContainer
                            : cs.onPrimaryContainer,
                      ),
                    )
                  : Icon(
                      key: ValueKey(isConnected ? 'fab-stop' : 'fab-play'),
                      isConnected
                          ? Icons.stop_rounded
                          : Icons.play_arrow_rounded,
                    ),
            ),
            label: AnimatedSize(
              duration: kMd3ShortDuration,
              curve: kMd3StandardCurve,
              child: Text(
                isConnected
                    ? (c.busy
                        ? s.t('断开中...', 'Stopping...')
                        : s.t('停止联机', 'Stop'))
                    : (session.isStarting || c.busy)
                        ? s.t('连接中...', 'Connecting...')
                        : s.t('启动联机', 'Start LAN'),
                style: const TextStyle(fontWeight: FontWeight.w700),
              ),
            ),
          )
        : null;

    final bodyContent = Column(
      children: [
        if (!c.coreConnected)
          MaterialBanner(
            backgroundColor: cs.errorContainer,
            content: Text(
              c.connectionBannerError ??
                  s.t('正在连接本地核心引擎...', 'Connecting to core...'),
              style: TextStyle(color: cs.onErrorContainer),
            ),
            leading: Icon(
              Icons.warning_amber_rounded,
              color: cs.onErrorContainer,
            ),
            actions: [
              TextButton(
                onPressed: c.busy ? null : c.retryConnect,
                child: Text(s.t('重试', 'Retry')),
              ),
            ],
          ),
        Expanded(
          child: AnimatedSwitcher(
            duration: kMd3MediumDuration,
            reverseDuration: kMd3ShortDuration,
            switchInCurve: kMd3EmphasizedDecelerate,
            switchOutCurve: Curves.easeInCubic,
            transitionBuilder: (child, animation) {
              final slide = Tween<Offset>(
                begin: const Offset(0, 0.018),
                end: Offset.zero,
              ).animate(animation);
              final scale = Tween<double>(
                begin: 0.988,
                end: 1.0,
              ).animate(animation);
              return FadeTransition(
                opacity: animation,
                child: SlideTransition(
                  position: slide,
                  child: ScaleTransition(scale: scale, child: child),
                ),
              );
            },
            child: currentPage(),
          ),
        ),
      ],
    );

    if (isCompactWidth) {
      return Scaffold(
        body: Column(
          children: [
            if (topCaptionBar != null) topCaptionBar,
            buildPageHeader(showInlineBrand: !hasDesktopCaptionBar),
            Expanded(child: bodyContent),
          ],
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
      );
    }

    return Scaffold(
      floatingActionButton: primaryFab,
      body: Column(
        children: [
          if (topCaptionBar != null) topCaptionBar,
          Expanded(
            child: Row(
              children: [
                LayoutBuilder(
                  builder: (ctx, constraints) {
                    return SingleChildScrollView(
                      child: ConstrainedBox(
                        constraints: BoxConstraints(
                          minHeight: constraints.maxHeight,
                        ),
                        child: IntrinsicHeight(
                          child: NavigationRail(
                            labelType: NavigationRailLabelType.all,
                            selectedIndex: selectedIndex,
                            onDestinationSelected: (i) =>
                                _selectTab(visibleTabs[i]),
                            leading: hasDesktopCaptionBar
                                ? const SizedBox(height: 6)
                                : Padding(
                                    padding: const EdgeInsets.only(
                                      top: 2,
                                      bottom: 14,
                                    ),
                                    child: Column(
                                      mainAxisSize: MainAxisSize.min,
                                      children: [
                                        _buildAppLogo(
                                          context,
                                          size: 32,
                                          isConnected: isConnected,
                                          ringColor: cs.surfaceContainerLow,
                                        ),
                                        const SizedBox(height: 5),
                                        Text(
                                          'LanLink',
                                          style: theme.textTheme.labelMedium
                                              ?.copyWith(
                                            fontWeight: FontWeight.w800,
                                            letterSpacing: -0.2,
                                            color: cs.onSurface,
                                          ),
                                        ),
                                        const SizedBox(height: 10),
                                        Container(
                                          width: 28,
                                          height: 1,
                                          color: cs.outlineVariant
                                              .withValues(alpha: 0.55),
                                        ),
                                      ],
                                    ),
                                  ),
                            trailing: Expanded(
                              child: Align(
                                alignment: Alignment.bottomCenter,
                                child: Padding(
                                  padding: const EdgeInsets.only(
                                    top: 8,
                                    bottom: 12,
                                  ),
                                  child: Text(
                                    'v${c.snapshot.coreVersion}',
                                    style: theme.textTheme.labelSmall?.copyWith(
                                      color: cs.onSurfaceVariant,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                            destinations: visibleTabs
                                .map(
                                  (tab) => NavigationRailDestination(
                                    icon: iconFor(tab, selected: false),
                                    selectedIcon: iconFor(tab, selected: true),
                                    label: Text(labelFor(tab)),
                                  ),
                                )
                                .toList(),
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
                      buildPageHeader(showInlineBrand: false),
                      Expanded(child: bodyContent),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
