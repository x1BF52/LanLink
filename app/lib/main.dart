import 'dart:async';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'pages/dashboard_page.dart';
import 'pages/games_page.dart';
import 'pages/relays_page.dart';
import 'pages/settings_page.dart';
import 'state/app_controller.dart';
import 'theme/md3_theme.dart';
import 'utils/ui_helpers.dart';
import 'utils/win_titlebar.dart';
import 'widgets/room_dialogs.dart';
import 'widgets/tun_helper.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(const LanLinkApp());
}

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
        final confirm = await showDialog<bool>(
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

/// Streamlined 4-tab MD3 Desktop Shell:
/// - Native Windows dark title bar sync
/// - Auto-clipboard invite link detection on launch & window focus (zero self-prompting)
/// - Scroll-safe responsive rail + single dominant primary FAB
class LanLinkShell extends StatefulWidget {
  const LanLinkShell({super.key, required this.controller});

  final AppController controller;

  @override
  State<LanLinkShell> createState() => _LanLinkShellState();
}

class _LanLinkShellState extends State<LanLinkShell>
    with WidgetsBindingObserver {
  int _selectedIndex = 0;
  Brightness? _lastSyncedBrightness;
  int? _lastSyncedSurfaceArgb;

  bool _didInitialClipboardCheck = false;
  bool _checkingClipboard = false;
  bool _clipboardDialogOpen = false;
  String? _lastPromptedClipboardCode;

  @override
  void initState() {
    super.initState();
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
    if (!_didInitialClipboardCheck && widget.controller.coreConnected) {
      _didInitialClipboardCheck = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        unawaited(_checkClipboardForInvite());
      });
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_checkClipboardForInvite());
    }
  }

  /// Automatically checks clipboard for a fresh `lanlink://v1/...` invite link when
  /// LanLink launches or regains window focus, and prompts the user to connect in 1 click.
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

  void _goTo(int index) {
    if (_selectedIndex != index) {
      setState(() => _selectedIndex = index);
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
    final screenWidth = MediaQuery.sizeOf(context).width;
    final isCompactWidth = screenWidth < 660;
    final showActionLabels = screenWidth >= 820;

    final navItems = <(IconData, IconData, String)>[
      (Icons.hub_outlined, Icons.hub_rounded, s.navConnect),
      (Icons.sports_esports_outlined, Icons.sports_esports_rounded, s.navGames),
      (Icons.dns_outlined, Icons.dns_rounded, s.navRelays),
      (Icons.settings_outlined, Icons.settings_rounded, s.navSettings),
    ];

    final pageTitles = [
      s.navConnect,
      s.navGames,
      s.navRelays,
      s.navSettings,
    ];

    Widget currentPage() {
      switch (_selectedIndex) {
        case 0:
          return DashboardPage(
            key: const ValueKey(0),
            controller: c,
            onNavigate: _goTo,
          );
        case 1:
          return GamesPage(key: const ValueKey(1), controller: c);
        case 2:
          return RelaysPage(key: const ValueKey(2), controller: c);
        default:
          return SettingsPage(key: const ValueKey(3), controller: c);
      }
    }

    final appBarActions = <Widget>[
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

    final showFab = _selectedIndex == 0;
    final Widget? primaryFab = showFab
        ? FloatingActionButton.extended(
            onPressed: (!c.coreConnected || c.busy) ? null : _onToggleFab,
            backgroundColor: session.isConnected
                ? cs.errorContainer
                : cs.primaryContainer,
            foregroundColor: session.isConnected
                ? cs.onErrorContainer
                : cs.onPrimaryContainer,
            icon: (c.busy || session.isStarting)
                ? SizedBox(
                    width: 18,
                    height: 18,
                    child: CircularProgressIndicator(
                      strokeWidth: 2.2,
                      color: session.isConnected
                          ? cs.onErrorContainer
                          : cs.onPrimaryContainer,
                    ),
                  )
                : Icon(
                    session.isConnected
                        ? Icons.stop_rounded
                        : Icons.play_arrow_rounded,
                  ),
            label: Text(
              session.isConnected
                  ? s.t('停止联机', 'Stop')
                  : session.isStarting
                      ? s.t('连接中...', 'Starting...')
                      : s.t('启动联机', 'Start'),
              style: const TextStyle(fontWeight: FontWeight.w700),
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
            duration: const Duration(milliseconds: 180),
            child: currentPage(),
          ),
        ),
      ],
    );

    if (isCompactWidth) {
      return Scaffold(
        appBar: AppBar(
          title: Text(pageTitles[_selectedIndex]),
          actions: appBarActions,
        ),
        body: bodyContent,
        floatingActionButton: primaryFab,
        bottomNavigationBar: NavigationBar(
          selectedIndex: _selectedIndex,
          onDestinationSelected: _goTo,
          destinations: navItems
              .map(
                (item) => NavigationDestination(
                  icon: Icon(item.$1),
                  selectedIcon: Icon(item.$2),
                  label: item.$3,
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
                      selectedIndex: _selectedIndex,
                      onDestinationSelected: _goTo,
                      leading: Padding(
                        padding: const EdgeInsets.only(top: 12, bottom: 8),
                        child: Tooltip(
                          message: 'LanLink · EasyTier',
                          child: Container(
                            width: 42,
                            height: 42,
                            decoration: BoxDecoration(
                              color: session.isConnected
                                  ? cs.primary
                                  : cs.primaryContainer,
                              borderRadius: BorderRadius.circular(14),
                            ),
                            child: Icon(
                              Icons.lan_rounded,
                              size: 22,
                              color: session.isConnected
                                  ? cs.onPrimary
                                  : cs.onPrimaryContainer,
                            ),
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
                      destinations: navItems
                          .map(
                            (item) => NavigationRailDestination(
                              icon: Icon(item.$1),
                              selectedIcon: Icon(item.$2),
                              label: Text(item.$3),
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
                  title: Text(pageTitles[_selectedIndex]),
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
