import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/main.dart';
import 'package:lanlink_app/pages/live_room_page.dart';
import 'package:lanlink_app/state/app_controller.dart';
import 'package:lanlink_app/theme/md3_theme.dart';
import 'package:lanlink_app/widgets/room_dialogs.dart';

void main() {
  test('extractInviteCode parses link embedded inside chat text', () {
    expect(
      extractInviteCode('快来玩！ lanlink://v1/eyJyb29tX25hbWUiOiJ0ZXN0In0 复制进房'),
      'lanlink://v1/eyJyb29tX25hbWUiOiJ0ZXN0In0',
    );
    expect(extractInviteCode('https://example.com'), isNull);
  });

  testWidgets(
      'Disconnected LanLinkShell shows 4 tabs + Saved Rooms grid & zero Civ6 clutter',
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
    expect(find.text('启动联机'), findsOneWidget);
    expect(find.text('新建固定房'), findsOneWidget);
    expect(find.text('随机开一局'), findsOneWidget);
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
    expect(find.text('分享链接'), findsOneWidget);
  });

  testWidgets('LanLinkShell shrinks to 520x380 without RenderFlex overflow',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(520, 380);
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
    expect(find.text('启动联机'), findsOneWidget);
  });
}
