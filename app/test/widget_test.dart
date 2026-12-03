import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/main.dart';
import 'package:lanlink_app/state/app_controller.dart';
import 'package:lanlink_app/theme/md3_theme.dart';

void main() {
  testWidgets('LanLinkShell renders 960x680 desktop dashboard with TUN toggle',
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

    expect(find.text('仪表盘'), findsWidgets);
    expect(find.text('启动联机'), findsOneWidget);
    expect(find.text('复制邀请码'), findsOneWidget);
    expect(find.text('虚拟局域网模式 (TUN)'), findsOneWidget);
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
