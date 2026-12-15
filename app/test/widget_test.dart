import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/main.dart';
import 'package:lanlink_app/models/app_models.dart';
import 'package:lanlink_app/pages/games_page.dart';
import 'package:lanlink_app/pages/live_room_page.dart';
import 'package:lanlink_app/pages/settings_page.dart';
import 'package:lanlink_app/state/app_controller.dart';
import 'package:lanlink_app/theme/breakpoints.dart';
import 'package:lanlink_app/theme/md3_theme.dart';
import 'package:lanlink_app/utils/ui_helpers.dart';
import 'package:lanlink_app/widgets/room_dialogs.dart';

void main() {
  test('extractInviteCode parses link embedded inside chat text', () {
    final msg = buildFriendlyInviteMessage(
      'lanlink://v1/eyJyb29tX25hbWUiOiJ0ZXN0In0',
      isZh: true,
      roomLabel: '周末开黑',
    );
    expect(msg, contains('周末开黑'));
    expect(
      extractInviteCode(msg),
      'lanlink://v1/eyJyb29tX25hbWUiOiJ0ZXN0In0',
    );
    expect(extractInviteCode('https://example.com'), isNull);
  });

  test('nextDefaultRoomLabel auto-numbers duplicate default names', () {
    expect(nextDefaultRoomLabel(const [], isZh: true), '新建房间');
    const r1 = RoomProfile(
      id: '1',
      label: '新建房间',
      role: 'host',
      mode: 'tun',
      roomName: 'lan-1',
      roomSecret: 's',
    );
    const r2 = RoomProfile(
      id: '2',
      label: '新建房间 2',
      role: 'host',
      mode: 'tun',
      roomName: 'lan-2',
      roomSecret: 's',
    );
    expect(nextDefaultRoomLabel(const [r1], isZh: true), '新建房间 2');
    expect(nextDefaultRoomLabel(const [r1, r2], isZh: true), '新建房间 3');
  });

  testWidgets(
      'Disconnected LanLinkShell shows persistent FAB, Active Room + Join Friend & zero Civ6 clutter',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(960, 680);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final controller = AppController();
    addTearDown(controller.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: buildLanLinkTheme(
          seedColor: kSeedColorPresets.first.color,
          brightness: Brightness.dark,
        ),
        home: LanLinkShell(controller: controller),
      ),
    );
    await tester.pump();

    expect(find.text('联机'), findsWidgets);
    expect(find.text('启动连接'), findsOneWidget);
    expect(find.text('加入好友房间'), findsOneWidget);
    expect(find.text('新建房间'), findsOneWidget);
    // Live Room tab is hidden while disconnected
    expect(find.text('房间'), findsNothing);
    // Zero Civ6 clutter on main screen
    expect(find.textContaining('文明'), findsNothing);
  });

  testWidgets('LiveRoomPage renders cleanly at 960x680 without overflow',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(960, 680);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final controller = AppController();
    addTearDown(controller.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: buildLanLinkTheme(
          seedColor: kSeedColorPresets.first.color,
          brightness: Brightness.dark,
        ),
        home: Scaffold(body: LiveRoomPage(controller: controller)),
      ),
    );
    await tester.pump();

    expect(tester.takeException(), isNull);
    expect(find.text('房间成员 (0)'), findsOneWidget);
    expect(find.text('复制邀请口令'), findsWidgets);
  });

  testWidgets('LanLinkShell shrinks to 400x480 without RenderFlex overflow',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(400, 480);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final controller = AppController();
    addTearDown(controller.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: buildLanLinkTheme(
          seedColor: kSeedColorPresets.first.color,
          brightness: Brightness.dark,
        ),
        home: LanLinkShell(controller: controller),
      ),
    );
    await tester.pump();

    expect(tester.takeException(), isNull);
    expect(find.text('启动连接'), findsOneWidget);
  });

  testWidgets('LiveRoomPage renders cleanly at narrow 400x520 without overflow',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(400, 520);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final controller = AppController();
    addTearDown(controller.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: buildLanLinkTheme(
          seedColor: kSeedColorPresets.first.color,
          brightness: Brightness.dark,
        ),
        home: Scaffold(body: LiveRoomPage(controller: controller)),
      ),
    );
    await tester.pump();

    expect(tester.takeException(), isNull);
    expect(find.text('复制邀请口令'), findsWidgets);
  });

  testWidgets(
      'Connected LiveRoomPage, SettingsPage, GamesPage & RoomEditorDialog render cleanly at 320x400 (400x500 @ 125% scale)',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(320, 400);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    const richSnapshot = AppSnapshot(
      coreVersion: '0.9.1',
      session: ActiveSessionInfo(
        status: 'connected',
        role: 'host',
        mode: 'tun',
        nickname: '房主小明',
        roomName: 'lan-8899aa',
        virtualIp: '10.144.144.1',
        hostVirtualIp: '10.144.144.1',
        connectedRelayName: 'PublicServer_cn',
        connectedRelayRttMs: 28,
        totalRxBytes: 1024 * 512,
        totalTxBytes: 1024 * 256,
        subnetAvoidedConflict: true,
      ),
      peers: [
        PeerInfo(
          id: '1',
          hostname: '房主小明',
          virtualIp: '10.144.144.1',
          routeType: 'local',
          tunnelProto: 'local',
          isSelf: true,
        ),
        PeerInfo(
          id: '2',
          hostname: '超长昵称队友Alpha',
          virtualIp: '10.144.144.2',
          routeType: 'p2p',
          tunnelProto: 'udp',
          latencyMs: 18,
        ),
        PeerInfo(
          id: '3',
          hostname: '中继队友Beta',
          virtualIp: '10.144.144.3',
          routeType: 'relay',
          tunnelProto: 'tcp',
          latencyMs: 65,
        ),
        PeerInfo(
          id: '4',
          hostname: '队友Gamma',
          virtualIp: '10.144.144.4',
          routeType: 'p2p',
          tunnelProto: 'udp',
          latencyMs: 24,
        ),
      ],
      broadcastRelay: BroadcastRelayStatus(
        enabled: true,
        ports: [4445],
        boundPorts: [4445],
        forwardedPackets: 42,
        lastActivity: '已发现局域网世界：周末生存服 (:51234) 已自动代理',
        detectedGames: [
          DetectedLanGame(
            game: 'Minecraft Java',
            motd: '周末生存服',
            hostIp: '10.144.144.1',
            remotePort: 51234,
            localProxyPort: 54321,
          ),
        ],
      ),
      adapters: [
        AdapterSummary(
          id: 'civ6',
          nameZh: '文明 6 (Civilization VI) 局域网适配',
          nameEn: 'Civilization VI LAN Adapter',
          descriptionZh: '托管 UDP 62900/62056 探房与桥接',
          descriptionEn: 'Bridges UDP 62900/62056',
          enabled: true,
          actions: [
            AdapterActionSpec(id: 'probe', labelZh: '探测房间', labelEn: 'Probe'),
          ],
        ),
      ],
      diagnostics: DiagnosticReport(
        easytierFound: true,
        proxyTunDetected: true,
        logFilePath: 'C:/LanLink/lanlink-core.log',
      ),
      settings: UserSettings(uiScale: 1.25),
    );

    const samplePresets = [
      GamePreset(
        id: 'minecraft_java',
        nameZh: '我的世界 Java 版',
        nameEn: 'Minecraft Java',
        descriptionZh: '自动嗅探随机端口',
        descriptionEn: 'Auto-sniff random port',
        category: 'sandbox',
        broadcastPort: 4445,
      ),
    ];

    final controller = AppController(
      initialSnapshot: richSnapshot,
      initialPresets: samplePresets,
      initialCoreConnected: true,
    );
    addTearDown(controller.dispose);

    final theme = buildLanLinkTheme(
      seedColor: kSeedColorPresets.first.color,
      brightness: Brightness.dark,
    );

    // 1. LiveRoomPage with 4 peers + MC detected game + Civ6 adapter
    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: Scaffold(body: LiveRoomPage(controller: controller)),
      ),
    );
    await tester.pump();
    expect(tester.takeException(), isNull);

    // 2. SettingsPage with proxy TUN warning + log folder + UI scale
    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: Scaffold(body: SettingsPage(controller: controller)),
      ),
    );
    await tester.pump();
    expect(tester.takeException(), isNull);

    // 3. GamesPage with preset + enabled Civ6 adapter
    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: Scaffold(body: GamesPage(controller: controller)),
      ),
    );
    await tester.pump();
    expect(tester.takeException(), isNull);

    // 4. Room Editor Dialog at 320x400
    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: Scaffold(
          body: Builder(
            builder: (ctx) => ElevatedButton(
              onPressed: () => showRoomEditorDialog(ctx, controller),
              child: const Text('Open'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'Dashboard top stays pinned (1 room vs 4 rooms), Waiting Room & 5-tab Rail have zero needless scroll',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(920, 640);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final theme = buildLanLinkTheme(
      seedColor: kSeedColorPresets.first.color,
      brightness: Brightness.dark,
    );

    RoomProfile makeRoom(int i) => RoomProfile(
          id: 'r$i',
          label: '开黑房间 $i',
          role: 'host',
          mode: 'tun',
          roomName: 'lan-00$i',
          roomSecret: 'sec$i',
        );

    // 1. Dashboard with 1 room vs 4 rooms (2 rows): top hero card Y must stay identical!
    final ctrlOne = AppController(
      initialSnapshot: AppSnapshot(
        coreVersion: '0.9.1',
        rooms: [makeRoom(1)],
        activeRoomId: 'r1',
      ),
      initialCoreConnected: true,
    );
    addTearDown(ctrlOne.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(
          key: const ValueKey('one-room-shell'),
          controller: ctrlOne,
        ),
      ),
    );
    await tester.pump();
    final topYOneRoom = tester.getTopLeft(find.text('加入好友房间')).dy;
    // Header theme toggle icon should be removed (only in Settings now)
    expect(find.byIcon(Icons.light_mode_outlined), findsNothing);
    expect(find.byIcon(Icons.dark_mode_outlined), findsNothing);

    final ctrlFour = AppController(
      initialSnapshot: AppSnapshot(
        coreVersion: '0.9.1',
        rooms: [makeRoom(1), makeRoom(2), makeRoom(3), makeRoom(4)],
        activeRoomId: 'r1',
      ),
      initialCoreConnected: true,
    );
    addTearDown(ctrlFour.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(
          key: const ValueKey('four-rooms-shell'),
          controller: ctrlFour,
        ),
      ),
    );
    await tester.pump();
    final topYFourRooms = tester.getTopLeft(find.text('加入好友房间')).dy;
    expect(
      (topYOneRoom - topYFourRooms).abs(),
      lessThan(0.5),
      reason: 'Dashboard hero cards must stay top-pinned regardless of room count',
    );

    // 2. Connected LiveRoomPage with only self (1 player) + waiting invite card:
    //    member panel Scrollable must have maxScrollExtent == 0 at 920x640,
    //    and 5-tab NavigationRail must also have maxScrollExtent == 0!
    final ctrlConnected = AppController(
      initialSnapshot: const AppSnapshot(
        coreVersion: '0.9.1',
        session: ActiveSessionInfo(
          status: 'connected',
          role: 'host',
          mode: 'tun',
          nickname: '房主小明',
          roomName: 'lan-solo',
          virtualIp: '10.144.144.1',
          hostVirtualIp: '10.144.144.1',
        ),
        peers: [
          PeerInfo(
            id: 'self-1',
            hostname: '房主小明',
            virtualIp: '10.144.144.1',
            routeType: 'local',
            tunnelProto: 'local',
            isSelf: true,
          ),
        ],
        broadcastRelay: BroadcastRelayStatus(
          enabled: true,
          ports: [4445],
          boundPorts: [4445],
          lastActivity: '局域网广播转发运行中 · 监听 UDP 4445',
        ),
      ),
      initialCoreConnected: true,
    );
    addTearDown(ctrlConnected.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(
          key: const ValueKey('connected-shell'),
          controller: ctrlConnected,
        ),
      ),
    );
    await tester.pump();
    expect(tester.takeException(), isNull);
    expect(find.text('房间已就绪，等待好友加入…'), findsOneWidget);

    // Verify left sidebar rail wrapper does not scroll even with 5 tabs active
    final railScrollFinder = find.ancestor(
      of: find.byKey(const ValueKey('desktop-sidebar-rail')),
      matching: find.byType(Scrollable),
    );
    expect(railScrollFinder, findsOneWidget);
    final railScrollState = tester.state<ScrollableState>(railScrollFinder);
    expect(
      railScrollState.position.maxScrollExtent,
      equals(0.0),
      reason: '5-tab NavigationRail should not scroll at 920x640',
    );

    // Verify member panel waiting card does not cause needless vertical scrolling
    final waitingScrollFinder = find.ancestor(
      of: find.text('房间已就绪，等待好友加入…'),
      matching: find.byType(Scrollable),
    );
    expect(waitingScrollFinder, findsOneWidget);
    final waitingScrollState =
        tester.state<ScrollableState>(waitingScrollFinder);
    expect(
      waitingScrollState.position.maxScrollExtent,
      equals(0.0),
      reason: 'Waiting onboarding card in 1-player room should not cause scroll',
    );

    // 3. Verify 5-tab NavigationRail still does NOT scroll at 125% UI scale (736x512 logical)
    tester.view.physicalSize = const Size(736, 512);
    await tester.pump();
    final railScroll125 = tester.state<ScrollableState>(railScrollFinder);
    expect(
      railScroll125.position.maxScrollExtent,
      equals(0.0),
      reason: '5-tab NavigationRail should not scroll even at 125% UI scale',
    );
  });

  testWidgets('Desktop floating toast stays above NavigationBar on compact widths',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(480, 640);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    final theme = buildLanLinkTheme(
      seedColor: kSeedColorPresets.first.color,
      brightness: Brightness.dark,
    );

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: Scaffold(
          body: Builder(
            builder: (ctx) => Center(
              child: FilledButton(
                onPressed: () => ctx.showToast('已复制邀请口令'),
                child: const Text('触发提示'),
              ),
            ),
          ),
          bottomNavigationBar: NavigationBar(
            height: 66,
            destinations: const [
              NavigationDestination(icon: Icon(Icons.home), label: '首页'),
              NavigationDestination(icon: Icon(Icons.settings), label: '设置'),
            ],
          ),
        ),
      ),
    );
    await tester.pump();

    await tester.tap(find.text('触发提示'));
    await tester.pump(const Duration(milliseconds: 250));

    final toastFinder = find.text('已复制邀请口令');
    expect(toastFinder, findsOneWidget);
    final toastRect = tester.getRect(toastFinder);
    final navRect = tester.getRect(find.byType(NavigationBar));
    expect(
      toastRect.bottom,
      lessThanOrEqualTo(navRect.top),
      reason: 'Compact floating toast must sit above bottom NavigationBar',
    );
    // Let auto-dismiss timer finish cleanly before teardown
    await tester.pump(const Duration(seconds: 3));
    await tester.pumpAndSettle();
  });

  testWidgets(
      'Dashboard error banner and Settings log card render cleanly at narrow width',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(420, 720);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final controller = AppController(
      initialSnapshot: const AppSnapshot(
        coreVersion: '0.9.1',
        session: ActiveSessionInfo(
          status: 'error',
          role: 'host',
          mode: 'tun',
          roomName: 'friday-lan',
          errorMessage:
              'easytier-core 启动失败：无法创建 LanLink 虚拟网卡，请确认管理员权限或切换至免权限端口隧道模式重试。',
        ),
        recentLogs: [
          LogEntry(
            id: 1,
            timestamp: '2026-12-05T10:00:01Z',
            level: 'ok',
            source: 'room',
            message: '成员「好友A」(10.144.144.8) 已进入房间（P2P 直连 16ms）',
          ),
          LogEntry(
            id: 2,
            timestamp: '2026-12-05T10:00:15Z',
            level: 'warn',
            source: 'easytier',
            message: 'peer handshake retry timeout on relay node',
            repeatCount: 8,
          ),
          LogEntry(
            id: 3,
            timestamp: '2026-12-05T10:00:30Z',
            level: 'error',
            source: 'session',
            message: 'easytier-core 意外退出 (exit code 1)',
          ),
        ],
      ),
      initialCoreConnected: true,
    );
    addTearDown(controller.dispose);

    final theme = buildLanLinkTheme(
      seedColor: parseSeedColor('#1A73E8'),
      brightness: Brightness.light,
    );

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(controller: controller),
      ),
    );
    await tester.pump();
    expect(find.text('复制错误'), findsOneWidget);
    expect(tester.takeException(), isNull);

    // Switch to Settings tab and verify log filter chips + folded entries render without overflow
    await tester.tap(find.text('设置'));
    await tester.pumpAndSettle();
    expect(find.text('导出报告'), findsOneWidget);
    expect(find.textContaining('(×8)'), findsOneWidget);

    await tester.ensureVisible(find.textContaining('异常 ('));
    await tester.pumpAndSettle();
    await tester.tap(find.textContaining('异常 ('));
    await tester.pumpAndSettle();
    expect(find.textContaining('easytier-core 意外退出'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'Ultra-narrow 280x720 phone renders all 5 tabs cleanly without overflow',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(280, 720);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final controller = AppController(
      initialSnapshot: const AppSnapshot(
        coreVersion: '0.9.1',
        session: ActiveSessionInfo(
          status: 'connected',
          role: 'host',
          mode: 'tun',
          nickname: '超级长的测试昵称玩家12345',
          roomName: 'lan-skinny',
          virtualIp: '10.144.144.1',
          hostVirtualIp: '10.144.144.1',
          totalTxBytes: 12000,
          totalRxBytes: 34000,
          connectedRelayRttMs: 42,
        ),
        settings: UserSettings(
          nickname: '超级长的测试昵称玩家12345',
          nicknameCustomized: true,
        ),
        diagnostics: DiagnosticReport(
          easytierFound: true,
          hasPublicIpv6: true,
          localIpv6s: ['2408:8445:15f0:3699:8cae:60ff:fe69:f42e'],
          stunPublicAddr: '220.205.253.132:34633',
          natHint: '对称型 NAT（自动走节点中继）',
        ),
        rooms: [
          RoomProfile(
            id: 'r1',
            label: '默认开黑房间',
            role: 'host',
            mode: 'tun',
            roomName: 'lan-skinny',
            roomSecret: 'secret123',
          ),
        ],
        peers: [
          PeerInfo(
            id: 'self',
            hostname: '超级长的测试昵称玩家12345',
            virtualIp: '10.144.144.1',
            routeType: 'local',
            tunnelProto: '-',
            isSelf: true,
            natType: 'Symmetric',
          ),
        ],
        relays: [
          RelayNode(
            id: 'pub1',
            name: '社区 · 重庆电信 (Zkitefly)',
            uri: 'tcp://183.66.27.22:11010',
            isPublic: true,
            isBuiltin: true,
            enabled: true,
            reachable: true,
            lastRttMs: 57,
          ),
        ],
      ),
      initialCoreConnected: true,
    );
    addTearDown(controller.dispose);

    final theme = buildLanLinkTheme(
      seedColor: parseSeedColor('#1A73E8'),
      brightness: Brightness.light,
    );

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(controller: controller),
      ),
    );
    await tester.pump();
    expect(tester.takeException(), isNull);

    for (final tabLabel in ['房间', '应用', '节点', '设置', '联机']) {
      await tester.tap(find.text(tabLabel).last);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 280));
      expect(
        tester.takeException(),
        isNull,
        reason: 'Tab "$tabLabel" overflowed at 280x720',
      );
    }
  });

  testWidgets('LanLinkShell rebuilds immediately on language setting change',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(920, 640);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    final controller = AppController(
      initialSnapshot: const AppSnapshot(
        settings: UserSettings(
          nickname: 'Tester',
          nicknameCustomized: true,
          language: 'zh',
        ),
      ),
      initialCoreConnected: false,
    );
    addTearDown(controller.dispose);

    final theme = buildLanLinkTheme(
      seedColor: parseSeedColor('#1A73E8'),
      brightness: Brightness.dark,
    );

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(controller: controller),
      ),
    );
    await tester.pump();
    expect(find.text('联机'), findsWidgets);
    expect(find.text('应用'), findsWidgets);

    // Offline optimistic update should immediately rebuild LanLinkShell in English
    await controller.updateSettings(
      controller.settings.copyWith(language: 'en'),
    );
    await tester.pump();
    expect(find.text('Connect'), findsWidgets);
    expect(find.text('Apps'), findsWidgets);
    expect(tester.takeException(), isNull);
  });

  testWidgets('LanLinkApp updates root MaterialApp locale and UI when language switches to English',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(920, 640);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    final controller = AppController(
      initialSnapshot: const AppSnapshot(
        settings: UserSettings(
          nickname: 'Tester',
          nicknameCustomized: true,
          language: 'zh',
        ),
      ),
      initialCoreConnected: false,
    );
    addTearDown(controller.dispose);

    await tester.pumpWidget(LanLinkApp(controller: controller));
    await tester.pump();
    expect(tester.widget<MaterialApp>(find.byType(MaterialApp)).locale, isNull);
    expect(find.text('联机'), findsWidgets);

    await controller.updateSettings(
      controller.settings.copyWith(language: 'en'),
    );
    await tester.pump();

    expect(
      tester.widget<MaterialApp>(find.byType(MaterialApp)).locale,
      const Locale('en'),
    );
    expect(find.text('Connect'), findsWidgets);
    expect(find.text('Apps'), findsWidgets);
    expect(find.text('Nodes'), findsWidgets);
    expect(find.text('Settings'), findsWidgets);
    expect(find.text('Join a Friend'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('FAB shows Connecting while starting and Dashboard shows all multi-connect rooms',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(980, 680);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    final theme = buildLanLinkTheme(
      seedColor: parseSeedColor('#1A73E8'),
      brightness: Brightness.dark,
    );

    // 1. Starting session must show "正在连接" (never "正在断开"!)
    final startingCtrl = AppController(
      initialSnapshot: const AppSnapshot(
        session: ActiveSessionInfo(
          sessionId: 's1',
          status: 'starting',
          role: 'host',
          mode: 'tun',
          roomName: 'lan-start1',
          label: '房间 A',
        ),
        sessions: [
          ActiveSessionEntry(
            sessionId: 's1',
            label: '房间 A',
            session: ActiveSessionInfo(
              sessionId: 's1',
              status: 'starting',
              role: 'host',
              mode: 'tun',
              roomName: 'lan-start1',
              label: '房间 A',
            ),
          ),
        ],
        focusedSessionId: 's1',
        supportsMultiSession: true,
      ),
      initialCoreConnected: true,
    );
    addTearDown(startingCtrl.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(controller: startingCtrl),
      ),
    );
    await tester.pump();
    expect(find.text('正在连接'), findsOneWidget);
    expect(find.text('正在断开'), findsNothing);
    expect(tester.takeException(), isNull);

    // 2. Multi-connect (2 active rooms) shows "断开当前" FAB and lists both rooms on Connect tab
    const s1 = ActiveSessionInfo(
      sessionId: 's1',
      status: 'connected',
      role: 'host',
      mode: 'tun',
      roomName: 'lan-aaa',
      label: '办公室远程',
      virtualIp: '10.144.144.1',
      hostVirtualIp: '10.144.144.1',
    );
    const s2 = ActiveSessionInfo(
      sessionId: 's2',
      status: 'connected',
      role: 'host',
      mode: 'tun',
      roomName: 'lan-bbb',
      label: '家庭局域网',
      virtualIp: '10.144.145.1',
      hostVirtualIp: '10.144.145.1',
    );
    final multiCtrl = AppController(
      initialSnapshot: const AppSnapshot(
        session: s1,
        sessions: [
          ActiveSessionEntry(sessionId: 's1', label: '办公室远程', session: s1),
          ActiveSessionEntry(sessionId: 's2', label: '家庭局域网', session: s2),
        ],
        focusedSessionId: 's1',
        supportsMultiSession: true,
      ),
      initialCoreConnected: true,
    );
    addTearDown(multiCtrl.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(controller: multiCtrl),
      ),
    );
    await tester.pump();
    expect(find.text('断开当前'), findsOneWidget);

    // Switch to Connect tab and verify both rooms appear in the Live Overview card
    await tester.tap(find.text('联机').first);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 280));
    expect(find.text('正在联机 · 2 个房间'), findsOneWidget);
    expect(find.text('办公室远程'), findsWidgets);
    expect(find.text('家庭局域网'), findsWidgets);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'Host sorts first above self client, starting room does not flash Live badge, and 4-room wrap switcher has zero overflow',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(760, 620);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final theme = buildLanLinkTheme(
      seedColor: kSeedColorPresets.first.color,
      brightness: Brightness.dark,
    );

    const roomA = RoomProfile(
      id: 'ra',
      label: '开黑房 A',
      role: 'host',
      mode: 'tun',
      roomName: 'lan-ra',
      roomSecret: 'sec',
    );
    const startingSnap = AppSnapshot(
      rooms: [roomA],
      activeRoomId: 'ra',
      session: ActiveSessionInfo(
        sessionId: 's-start',
        roomId: 'ra',
        status: 'starting',
        roomName: 'lan-ra',
      ),
      sessions: [
        ActiveSessionEntry(
          sessionId: 's-start',
          roomId: 'ra',
          label: '开黑房 A',
          session: ActiveSessionInfo(
            sessionId: 's-start',
            roomId: 'ra',
            status: 'starting',
            roomName: 'lan-ra',
          ),
        ),
      ],
    );
    expect(startingSnap.isRoomRunning(roomA), isFalse);
    expect(startingSnap.isRoomStarting(roomA), isTrue);

    const hostPeer = PeerInfo(
      id: 'p-host',
      hostname: '房主大哥',
      virtualIp: '10.144.144.1',
      routeType: 'p2p',
      tunnelProto: 'udp',
      latencyMs: 18.0,
      isSelf: false,
    );
    const selfClientPeer = PeerInfo(
      id: 'p-self',
      hostname: '我的客户端',
      virtualIp: '10.144.144.23',
      routeType: 'local',
      tunnelProto: 'local',
      isSelf: true,
    );
    const liveSess = ActiveSessionInfo(
      sessionId: 's1',
      status: 'connected',
      role: 'client',
      mode: 'tun',
      roomName: 'lan-1',
      label: '房间一名称很长很长',
      virtualIp: '10.144.144.23',
      hostVirtualIp: '10.144.144.1',
    );
    final fourRoomCtrl = AppController(
      initialSnapshot: AppSnapshot(
        session: liveSess,
        peers: const [selfClientPeer, hostPeer],
        sessions: [
          for (var i = 1; i <= 4; i++)
            ActiveSessionEntry(
              sessionId: 's$i',
              label: '联机房 $i 号测试',
              session: ActiveSessionInfo(
                sessionId: 's$i',
                status: 'connected',
                role: 'client',
                mode: 'tun',
                roomName: 'lan-$i',
                label: '联机房 $i 号测试',
                virtualIp: '10.144.${143 + i}.23',
                hostVirtualIp: '10.144.${143 + i}.1',
              ),
              peers: const [selfClientPeer, hostPeer],
            ),
        ],
        focusedSessionId: 's1',
        supportsMultiSession: true,
      ),
      initialCoreConnected: true,
    );
    addTearDown(fourRoomCtrl.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: Scaffold(body: LiveRoomPage(controller: fourRoomCtrl)),
      ),
    );
    await tester.pump();
    expect(tester.takeException(), isNull);

    final hostTop = tester.getTopLeft(find.text('房主大哥')).dy;
    final selfTop = tester.getTopLeft(find.text('我的客户端')).dy;
    expect(hostTop, lessThanOrEqualTo(selfTop));
  });

  testWidgets(
      'Breakpoints and 360x780 phone render Live Room and Pro Settings cleanly',
      (WidgetTester tester) async {
    // Boundary behavior for responsive breakpoints.
    expect(AppBreakpoints.isMobileWidth(599), isTrue);
    expect(AppBreakpoints.isMobileWidth(600), isFalse);
    expect(AppBreakpoints.isCompactToolbar(459), isTrue);
    expect(AppBreakpoints.isCompactToolbar(460), isFalse);

    tester.view.physicalSize = const Size(360, 780);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    const room = RoomProfile(
      id: 'r1',
      label: '周末开黑房',
      role: 'host',
      mode: 'tun',
      roomName: 'lan-360',
      roomSecret: 'secret360',
    );
    const selfPeer = PeerInfo(
      id: 'p-self',
      hostname: '测试玩家',
      virtualIp: '10.144.144.1',
      routeType: 'local',
      tunnelProto: '-',
      isSelf: true,
    );
    const remotePeer = PeerInfo(
      id: 'p-remote',
      hostname: '远端队友阿明',
      virtualIp: '10.144.144.2',
      routeType: 'p2p',
      tunnelProto: 'udp',
      latencyMs: 23.0,
    );

    final controller = AppController(
      initialSnapshot: const AppSnapshot(
        coreVersion: '0.9.1',
        rooms: [room],
        activeRoomId: 'r1',
        session: ActiveSessionInfo(
          sessionId: 's1',
          roomId: 'r1',
          label: '周末开黑房',
          status: 'connected',
          role: 'host',
          mode: 'tun',
          nickname: '测试玩家',
          roomName: 'lan-360',
          virtualIp: '10.144.144.1',
          hostVirtualIp: '10.144.144.1',
          connectedRelayRttMs: 31,
          startedAt: '2026-01-01T00:00:00Z',
        ),
        peers: [selfPeer, remotePeer],
        settings: UserSettings(
          nickname: '测试玩家',
          nicknameCustomized: true,
          proMode: true,
          language: 'zh',
        ),
        recentLogs: [
          LogEntry(
            id: 1,
            timestamp: '2026-01-01 00:00:01',
            level: 'info',
            source: 'core',
            message: 'Tunnel established with peer 10.144.144.2',
          ),
        ],
      ),
      initialCoreConnected: true,
    );
    addTearDown(controller.dispose);

    final theme = buildLanLinkTheme(
      seedColor: parseSeedColor('#1A73E8'),
      brightness: Brightness.light,
    );

    await tester.pumpWidget(
      MaterialApp(
        theme: theme,
        home: LanLinkShell(controller: controller),
      ),
    );
    await tester.pump();
    expect(tester.takeException(), isNull);

    // Switch to Live Room tab (live_room/*.dart partitioned page).
    await tester.tap(find.text('房间').last);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 280));
    expect(
      tester.takeException(),
      isNull,
      reason: 'Live Room tab overflowed at 360x780',
    );
    expect(find.byType(LiveRoomPage), findsOneWidget);
    expect(find.text('远端队友阿明'), findsOneWidget);
    expect(find.text('复制邀请口令'), findsWidgets);

    // Switch to Settings tab (settings/*.dart partitioned page).
    await tester.tap(find.text('设置').last);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 280));
    expect(
      tester.takeException(),
      isNull,
      reason: 'Settings tab overflowed at 360x780',
    );
    expect(find.byType(SettingsPage), findsOneWidget);
    expect(find.text('专业组网'), findsOneWidget);
    expect(find.textContaining('子网路由'), findsWidgets);

    // Unmount the shell so keep-alive tab timers/tickers are disposed cleanly.
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump();
    expect(tester.takeException(), isNull);
  });
}
