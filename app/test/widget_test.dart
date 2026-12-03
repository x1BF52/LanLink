import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/main.dart';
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
      'LanLinkShell renders 960x680 4-tab dashboard with Members visible & zero Civ6 clutter',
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
    expect(find.text('复制邀请链接'), findsOneWidget);
    expect(find.text('已连接成员 (0)'), findsOneWidget);
    // Civ VI should have zero presence on the main dashboard unless explicitly enabled
    expect(find.textContaining('文明'), findsNothing);
    // Old standalone Rooms nav destination is gone
    expect(find.text('房间'), findsNothing);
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
