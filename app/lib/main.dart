import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:flutter/material.dart';

import 'pages/dashboard_page.dart';
import 'pages/games_page.dart';
import 'pages/relays_page.dart';
import 'pages/rooms_page.dart';
import 'pages/settings_page.dart';
import 'state/app_controller.dart';
import 'theme/md3_theme.dart';
import 'utils/win_titlebar.dart';
import 'widgets/room_dialogs.dart';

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
  late final AppController _controller;
  late final AppLifecycleListener _lifecycleListener;

  @override
  void initState() {
    super.initState();
    _controller = AppController();
    _controller.init();
    _lifecycleListener = AppLifecycleListener(
      onExitRequested: () async {
        await _controller.shutdownCleanly();
        return AppExitResponse.exit;
      },
    );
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

/// FlClash 0.8.x-inspired compact MD3 Desktop Shell:
/// Syncs native Windows dark title bar, supports shrinking cleanly in both axes,
/// and keeps a single dominant primary FAB.
class LanLinkShell extends StatefulWidget {
  const LanLinkShell({super.key, required this.controller});

  final AppController controller;

  @override
  State<LanLinkShell> createState() => _LanLinkShellState();
}

class _LanLinkShellState extends State<LanLinkShell> {
  int _selectedIndex = 0;
  Brightness? _lastSyncedBrightness;
  int? _lastSyncedSurfaceArgb;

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
      await c.toggleConnection();
    } catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(e.toString())),
      );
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
    final size = MediaQuery.sizeOf(context);
    final isCompactWidth = size.width < 600;
    final showActionLabels = size.width >= 760;
    final session = c.snapshot.session;
    final diag = c.snapshot.diagnostics;

    final navItems = [
      (Icons.dashboard_outlined, Icons.dashboard_rounded, s.navDashboard),
      (Icons.meeting_room_outlined, Icons.meeting_room_rounded, s.navRooms),
      (Icons.sports_esports_outlined, Icons.sports_esports_rounded, s.navGames),
      (Icons.dns_outlined, Icons.dns_rounded, s.navRelays),
      (Icons.settings_outlined, Icons.settings_rounded, s.navSettings),
    ];

    final pageTitles = [
      s.navDashboard,
      s.navRooms,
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
          return RoomsPage(
            key: const ValueKey(1),
            controller: c,
            onConnectedGoDashboard: () => _goTo(0),
          );
        case 2:
          return GamesPage(key: const ValueKey(2), controller: c);
        case 3:
          return RelaysPage(key: const ValueKey(3), controller: c);
        default:
          return SettingsPage(key: const ValueKey(4), controller: c);
      }
    }

    final appBarActions = <Widget>[
      if (Platform.isWindows && !diag.isElevatedAdmin)
        showActionLabels
            ? TextButton.icon(
                style: TextButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                ),
                onPressed: () => c.elevateAndRestartWindows(),
                icon: const Icon(Icons.shield_outlined, size: 16),
                label: Text(s.t('管理员重启', 'Admin')),
              )
            : IconButton(
                tooltip: s.t('以管理员身份重启', 'Run as Admin'),
                visualDensity: VisualDensity.compact,
                onPressed: () => c.elevateAndRestartWindows(),
                icon: const Icon(Icons.shield_outlined, size: 19),
              ),
      if (showActionLabels)
        TextButton.icon(
          style: TextButton.styleFrom(visualDensity: VisualDensity.compact),
          onPressed: c.coreConnected && c.activeRoom != null
              ? () => showShareInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.share_rounded, size: 16),
          label: Text(s.t('分享邀请码', 'Share')),
        )
      else
        IconButton(
          tooltip: s.t('分享/复制邀请码', 'Share Invite'),
          visualDensity: VisualDensity.compact,
          onPressed: c.coreConnected && c.activeRoom != null
              ? () => showShareInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.share_rounded, size: 19),
        ),
      if (showActionLabels)
        TextButton.icon(
          style: TextButton.styleFrom(visualDensity: VisualDensity.compact),
          onPressed: c.coreConnected
              ? () => showImportInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.qr_code_scanner_rounded, size: 16),
          label: Text(s.t('粘贴邀请码', 'Join')),
        )
      else
        IconButton(
          tooltip: s.t('粘贴邀请码加入', 'Join via Invite'),
          visualDensity: VisualDensity.compact,
          onPressed: c.coreConnected
              ? () => showImportInviteDialog(context, c)
              : null,
          icon: const Icon(Icons.qr_code_scanner_rounded, size: 19),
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
      const SizedBox(width: 6),
    ];

    final showFab = _selectedIndex == 0 || _selectedIndex == 1;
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
                    width: 17,
                    height: 17,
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
                    size: 20,
                  ),
            label: Text(
              (c.busy || session.isStarting)
                  ? s.t('连接中...', 'Connecting...')
                  : session.isConnected
                      ? s.t('断开联机', 'Disconnect')
                      : s.t('启动联机', 'Start LAN'),
              style: const TextStyle(fontWeight: FontWeight.w700),
            ),
          )
        : null;

    final bodyContent = Column(
      children: [
        if (!c.coreConnected && c.connectionBannerError != null)
          MaterialBanner(
            backgroundColor: cs.errorContainer,
            leading: Icon(Icons.link_off_rounded, color: cs.onErrorContainer),
            content: Text(
              c.connectionBannerError!,
              style: TextStyle(color: cs.onErrorContainer, fontSize: 12.5),
            ),
            actions: [
              TextButton(
                onPressed: c.retryConnect,
                child: Text(s.t('重试连接', 'Retry')),
              ),
            ],
          ),
        Expanded(
          child: AnimatedSwitcher(
            duration: const Duration(milliseconds: 180),
            switchInCurve: Curves.easeOutCubic,
            switchOutCurve: Curves.easeInCubic,
            transitionBuilder: (child, anim) => FadeTransition(
              opacity: anim,
              child: child,
            ),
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
          // Scroll-safe NavigationRail: shrinking window height never triggers overflow stripes!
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
                        padding: const EdgeInsets.only(top: 10, bottom: 6),
                        child: Tooltip(
                          message: 'LanLink · EasyTier',
                          child: Container(
                            width: 38,
                            height: 38,
                            decoration: BoxDecoration(
                              color: session.isConnected
                                  ? cs.primary
                                  : cs.primaryContainer,
                              borderRadius: BorderRadius.circular(12),
                            ),
                            child: Icon(
                              Icons.lan_rounded,
                              size: 20,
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
                            padding: const EdgeInsets.only(top: 8, bottom: 10),
                            child: Text(
                              'v${c.snapshot.coreVersion}',
                              style: theme.textTheme.labelSmall?.copyWith(
                                color: cs.onSurfaceVariant,
                                fontSize: 10.5,
                              ),
                            ),
                          ),
                        ),
                      ),
                      destinations: navItems
                          .map(
                            (item) => NavigationRailDestination(
                              padding: const EdgeInsets.symmetric(vertical: 2),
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
