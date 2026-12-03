import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/main.dart';
import 'package:lanlink_app/state/app_controller.dart';
import 'package:lanlink_app/theme/md3_theme.dart';

void main() {
  testWidgets('LanLinkShell renders compact 920x620 desktop dashboard cleanly',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(920, 620);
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
