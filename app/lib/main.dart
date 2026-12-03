import 'package:flutter/material.dart';

import 'pages/games_page.dart';
import 'pages/lobby_page.dart';
import 'pages/relays_page.dart';
import 'pages/settings_page.dart';
import 'state/app_controller.dart';
import 'theme/md3_theme.dart';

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

  @override
  void initState() {
    super.initState();
    _controller = AppController();
    _controller.init();
  }

  @override
  void dispose() {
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

class LanLinkShell extends StatefulWidget {
  const LanLinkShell({super.key, required this.controller});

  final AppController controller;

  @override
  State<LanLinkShell> createState() => _LanLinkShellState();
}

class _LanLinkShellState extends State<LanLinkShell> {
  int _selectedIndex = 0;

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final width = MediaQuery.sizeOf(context).width;
    final isCompact = width < 680;
    final isExpanded = width >= 1120;

    final pages = [
      LobbyPage(controller: c),
      GamesPage(controller: c),
      RelaysPage(controller: c),
      SettingsPage(controller: c),
    ];

    final navItems = [
      (Icons.hub_outlined, Icons.hub_rounded, s.navLobby),
      (Icons.sports_esports_outlined, Icons.sports_esports_rounded, s.navGames),
      (Icons.dns_outlined, Icons.dns_rounded, s.navRelays),
      (Icons.tune_outlined, Icons.tune_rounded, s.navSettings),
    ];

    final bodyContent = Column(
      children: [
        if (!c.coreConnected && c.connectionBannerError != null)
          MaterialBanner(
            backgroundColor: cs.errorContainer,
            leading: Icon(Icons.link_off_rounded, color: cs.onErrorContainer),
            content: Text(
              c.connectionBannerError!,
              style: TextStyle(color: cs.onErrorContainer),
            ),
            actions: [
              TextButton(
                onPressed: c.retryConnect,
                child: Text(s.t('重试连接', 'Retry')),
              ),
            ],
          ),
        Expanded(
          child: IndexedStack(
            index: _selectedIndex,
            children: pages,
          ),
        ),
      ],
    );

    if (isCompact) {
      return Scaffold(
        appBar: AppBar(
          title: Text(s.appTitle),
          actions: [_buildSessionStatusChip(context, c)],
        ),
        body: bodyContent,
        bottomNavigationBar: NavigationBar(
          selectedIndex: _selectedIndex,
          onDestinationSelected: (idx) => setState(() => _selectedIndex = idx),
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
      body: Row(
        children: [
          NavigationRail(
            extended: isExpanded,
            selectedIndex: _selectedIndex,
            onDestinationSelected: (idx) =>
                setState(() => _selectedIndex = idx),
            leading: Padding(
              padding: const EdgeInsets.symmetric(vertical: 16, horizontal: 12),
              child: isExpanded
                  ? Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        CircleAvatar(
                          backgroundColor: cs.primaryContainer,
                          foregroundColor: cs.onPrimaryContainer,
                          child: const Icon(Icons.lan_rounded),
                        ),
                        const SizedBox(width: 12),
                        Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              s.appTitle,
                              style: Theme.of(context)
                                  .textTheme
                                  .titleMedium
                                  ?.copyWith(fontWeight: FontWeight.w700),
                            ),
                            Text(
                              'EasyTier LAN',
                              style: Theme.of(context)
                                  .textTheme
                                  .labelSmall
                                  ?.copyWith(color: cs.onSurfaceVariant),
                            ),
                          ],
                        ),
                      ],
                    )
                  : CircleAvatar(
                      backgroundColor: cs.primaryContainer,
                      foregroundColor: cs.onPrimaryContainer,
                      child: const Icon(Icons.lan_rounded),
                    ),
            ),
            trailing: Expanded(
              child: Align(
                alignment: Alignment.bottomCenter,
                child: Padding(
                  padding: const EdgeInsets.only(bottom: 16),
                  child: _buildSessionStatusChip(context, c, compact: !isExpanded),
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
          const VerticalDivider(width: 1),
          Expanded(child: bodyContent),
        ],
      ),
    );
  }

  Widget _buildSessionStatusChip(
    BuildContext context,
    AppController c, {
    bool compact = false,
  }) {
    final cs = Theme.of(context).colorScheme;
    final active = c.snapshot.session.isConnected;
    final bg = active ? cs.primaryContainer : cs.surfaceContainerHighest;
    final fg = active ? cs.onPrimaryContainer : cs.onSurfaceVariant;

    if (compact) {
      return Tooltip(
        message: active
            ? '${c.snapshot.session.roomName} (${c.snapshot.session.virtualIp})'
            : c.strings.statusDisconnected,
        child: CircleAvatar(
          radius: 16,
          backgroundColor: bg,
          foregroundColor: fg,
          child: Icon(
            active ? Icons.check_circle_rounded : Icons.radio_button_unchecked,
            size: 18,
          ),
        ),
      );
    }

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        decoration: BoxDecoration(
          color: bg,
          borderRadius: BorderRadius.circular(999),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              active ? Icons.wifi_tethering_rounded : Icons.portable_wifi_off,
              size: 16,
              color: fg,
            ),
            const SizedBox(width: 6),
            Text(
              active
                  ? c.snapshot.session.virtualIp
                  : c.strings.statusDisconnected,
              style: Theme.of(context)
                  .textTheme
                  .labelMedium
                  ?.copyWith(color: fg, fontWeight: FontWeight.w600),
            ),
          ],
        ),
      ),
    );
  }
}
