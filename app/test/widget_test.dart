import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:lanlink_app/main.dart';
import 'package:lanlink_app/state/app_controller.dart';
import 'package:lanlink_app/theme/md3_theme.dart';

void main() {
  testWidgets('LanLinkShell renders FlClash-style MD3 desktop dashboard cleanly',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(1280, 800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final controller = AppController();
    addTearDown(controller.dispose);

    await tester.pumpWidget(
      MaterialApp(
        theme: buildLanLinkTheme(
          seedColor: kSeedColorPresets.first.color,
          brightness: Brightness.light,
        ),
        home: LanLinkShell(controller: controller),
      ),
    );
    await tester.pump();

    expect(find.text('仪表盘'), findsWidgets);
    expect(find.text('启动联机'), findsOneWidget);
  });
}
