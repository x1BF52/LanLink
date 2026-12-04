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
import 'state/app_controller.dart';
import 'theme/md3_theme.dart';
import 'utils/ui_helpers.dart';
import 'utils/win_titlebar.dart';
import 'widgets/md3_motion.dart';
import 'widgets/room_dialogs.dart';
import 'widgets/tun_helper.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(const LanLinkApp());
}

/// Strongly typed navigation tabs (avoids fragile integer indexing when the live Room tab appears/disappears).
enum NavTab { connect, liveRoom, games, relays, settings }

class LanLinkApp extends StatefulWidget {
  const LanLinkApp({super.key});

  @override
  State<LanLinkApp> createState() => _LanLinkAppState();
}

class _LanLinkAppState extends State<LanLinkApp> {
  final GlobalKey<NavigatorState> _navKey = GlobalKey<NavigatorState>();
  late final AppController _controller;
  late final AppLifecycleListener _lifecycleListener;
  bool _exitDialogOpen = false;

  @override
  void initState() {
    super.initState();
    _controller = AppController();
    _controller.init();
    _lifecycleListener = AppLifecycleListener(
      onExitRequested: _handleExitRequested,
    );
  }

  Future<AppExitResponse> _handleExitRequested() async {
    if (_controller.snapshot.session.isActive) {
      final ctx = _navKey.currentContext;
      if (ctx != null && ctx.mounted && !_exitDialogOpen) {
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
    }
    await _controller.shutdownCleanly();
    return AppExitResponse.exit;
  }

  @override
  void dispose() {
    _lifecycleListener.dispose();
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: _controller,
      builder: (context, _) {
        final seed = parseSeedColor(_controller.settings.seedColorHex);
        final mode = parseThemeMode(_controller.settings.themeMode);
        return MaterialApp(
          navigatorKey: _navKey,
          title: 'LanLink',
          debugShowCheckedModeBanner: false,
          themeMode: mode,
          theme: buildLanLinkTheme(
            seedColor: seed,
            brightness: Brightness.light,
          ),
          darkTheme: buildLanLinkTheme(
            seedColor: seed,
            brightness: Brightness.dark,
          ),
          home: LanLinkShell(controller: _controller),
        );
      },
    );
  }
}

/// Dynamic MD3 Desktop Shell:
/// - Disconnected: 4 clean tabs (`联机` · `游戏` · `节点` · `设置`)
/// - Connected: dynamically reveals a live `房间` tab with member-count badge right between
///   `联机` and `游戏`, auto-focuses it once on connect, lets user switch freely without disconnecting,
///   and disappears cleanly on stop!
class LanLinkShell extends StatefulWidget {
  const LanLinkShell({super.key, required this.controller});

  final AppController controller;

  @override
  State<LanLinkShell> createState() => _LanLinkShellState();
}

class _LanLinkShellState extends State<LanLinkShell>
    with WidgetsBindingObserver {
  NavTab _activeTab = NavTab.connect;
  bool _wasConnected = false;
  Brightness? _lastSyncedBrightness;
  int? _lastSyncedSurfaceArgb;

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
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onControllerUpdated);
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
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
    if (isNowConnected != _wasConnected) {
      _wasConnected = isNowConnected;
      if (mounted) {
        setState(() {
          if (isNowConnected) {
            // Auto-focus the newly appeared live Room tab once on connect
            _activeTab = NavTab.liveRoom;
          } else if (_activeTab == NavTab.liveRoom) {
            // Return cleanly to Connect lobby when session stops
            _activeTab = NavTab.connect;
          }
        });
      }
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
      if (code == c.lastSelfGeneratedInvite) return;
      if (code == _lastPromptedClipboardCode) return;

      final payload = await c.parseInvite(code);
      if (!mounted) return;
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

  void _syncNativeTitleBarIfNeeded(ThemeData theme) {
    if (!Platform.isWindows) return;
    final brightness = theme.brightness;
    final surface = theme.colorScheme.surface;
    final argb = surface.toARGB32();
    if (_lastSyncedBrightness == brightness && _lastSyncedSurfaceArgb == argb) {
      return;
    }
    _lastSyncedBrightness = brightness;
    _lastSyncedSurfaceArgb = argb;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      applyWindowsTitleBarTheme(
        isDark: brightness == Brightness.dark,
        surfaceColor: surface,
      );
    });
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

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    _syncNativeTitleBarIfNeeded(theme);

    final c = widget.controller;
    final s = c.strings;
    final cs = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    final session = c.snapshot.session;
    final isConnected = session.isConnected;
    final playerCount = c.snapshot.playerPeers.length;
    final screenWidth = MediaQuery.sizeOf(context).width;
    final isCompactWidth = screenWidth < 660;
    final showActionLabels = screenWidth >= 820;

    final visibleTabs = <NavTab>[
      NavTab.connect,
      if (isConnected) NavTab.liveRoom,
      NavTab.games,
      NavTab.relays,
      NavTab.settings,
    ];

    final effectiveTab =
        visibleTabs.contains(_activeTab) ? _activeTab : NavTab.connect;
    final selectedIndex = visibleTabs.indexOf(effectiveTab);

    String titleFor(NavTab tab) => switch (tab) {
          NavTab.connect => s.navConnect,
          NavTab.liveRoom =>
            c.activeRoom?.label ?? s.navLiveRoom,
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
            ),
        };

    final appBarActions = <Widget>[
      if (showActionLabels)
        TextButton.icon(
          onPressed: c.coreConnected
              ? () => showNicknameDialog(context, c)
              : null,
          icon: const Icon(Icons.badge_outlined, size: 18),
          label: Text(
            c.settings.nickname,
            overflow: TextOverflow.ellipsis,
          ),
        )
      else
        IconButton(
          tooltip: s.t('修改昵称 (${c.settings.nickname})', 'Nickname'),
          onPressed: c.coreConnected
              ? () => showNicknameDialog(context, c)
              : null,
          icon: const Icon(Icons.badge_outlined, size: 20),
        ),
      if (showActionLabels)
        TextButton.icon(
          onPressed: c.coreConnected && c.activeRoom != null
              ? () => showShareInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.share_rounded, size: 18),
          label: Text(s.t('分享链接', 'Share')),
        )
      else
        IconButton(
          tooltip: s.t('分享联机链接', 'Share Invite'),
          onPressed: c.coreConnected && c.activeRoom != null
              ? () => showShareInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.share_rounded, size: 20),
        ),
      if (showActionLabels)
        TextButton.icon(
          onPressed: c.coreConnected
              ? () => showImportInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.content_paste_go_rounded, size: 18),
          label: Text(s.t('粘贴链接', 'Join')),
        )
      else
        IconButton(
          tooltip: s.t('粘贴链接加入', 'Join via Invite'),
          onPressed: c.coreConnected
              ? () => showImportInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.content_paste_go_rounded, size: 20),
        ),
      IconButton(
        tooltip: isDark
            ? s.t('切换到浅色主题', 'Light Mode')
            : s.t('切换到深色主题', 'Dark Mode'),
        onPressed: () => c.toggleQuickBrightness(isDark),
        icon: Icon(
          isDark ? Icons.light_mode_outlined : Icons.dark_mode_outlined,
          size: 20,
        ),
      ),
      const SizedBox(width: 8),
    ];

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
                    ? s.t('停止联机', 'Stop')
                    : session.isStarting
                        ? s.t('连接中...', 'Starting...')
                        : s.t('启动联机', 'Start'),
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
        appBar: AppBar(
          title: Text(titleFor(effectiveTab)),
          actions: appBarActions,
        ),
        body: bodyContent,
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
      body: Row(
        children: [
          LayoutBuilder(
            builder: (ctx, constraints) {
              return SingleChildScrollView(
                child: ConstrainedBox(
                  constraints: BoxConstraints(minHeight: constraints.maxHeight),
                  child: IntrinsicHeight(
                    child: NavigationRail(
                      labelType: NavigationRailLabelType.all,
                      selectedIndex: selectedIndex,
                      onDestinationSelected: (i) => _selectTab(visibleTabs[i]),
                      leading: Padding(
                        padding: const EdgeInsets.only(top: 12, bottom: 8),
                        child: Tooltip(
                          message: 'LanLink · EasyTier',
                          child: Stack(
                            clipBehavior: Clip.none,
                            children: [
                              AnimatedContainer(
                                duration: kMd3MediumDuration,
                                curve: kMd3EmphasizedDecelerate,
                                width: 42,
                                height: 42,
                                decoration: BoxDecoration(
                                  color: isConnected
                                      ? cs.primary
                                      : cs.primaryContainer,
                                  borderRadius: BorderRadius.circular(14),
                                ),
                                child: Icon(
                                  Icons.lan_rounded,
                                  size: 22,
                                  color: isConnected
                                      ? cs.onPrimary
                                      : cs.onPrimaryContainer,
                                ),
                              ),
                              if (isConnected)
                                Positioned(
                                  right: -3,
                                  top: -3,
                                  child: Md3PulseDot(
                                    active: true,
                                    color: cs.tertiary,
                                    size: 8,
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
                      trailing: Expanded(
                        child: Align(
                          alignment: Alignment.bottomCenter,
                          child: Padding(
                            padding: const EdgeInsets.only(top: 8, bottom: 12),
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
                AppBar(
                  title: Text(titleFor(effectiveTab)),
                  actions: appBarActions,
                ),
                Expanded(child: bodyContent),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
