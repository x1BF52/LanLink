import 'package:flutter/material.dart';

/// Shared responsive viewport breakpoints and dialog spacing tokens for LanLink.
class AppBreakpoints {
  const AppBreakpoints._();

  /// Desktop navigation rail vs mobile bottom navigation bar threshold.
  static const double mobile = 600.0;

  /// Compact toolbar / single-row action collapse threshold on portrait phones.
  static const double compactToolbar = 460.0;

  /// Member search / filter bar vertical stack threshold.
  static const double narrowFilter = 480.0;

  /// Warning / tip banner vertical stack threshold on narrow screens.
  static const double narrowBanner = 380.0;

  /// Standard mobile dialog outer margin on viewports narrower than [mobile].
  static const EdgeInsets mobileDialogInsetPadding = EdgeInsets.symmetric(
    horizontal: 14,
    vertical: 20,
  );

  /// Standard desktop dialog outer margin.
  static const EdgeInsets desktopDialogInsetPadding = EdgeInsets.symmetric(
    horizontal: 40,
    vertical: 24,
  );

  static bool isMobileWidth(double width) => width < mobile;

  static bool isCompactToolbar(double width) => width < compactToolbar;

  static EdgeInsets dialogInsetPadding(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    return isMobileWidth(width)
        ? mobileDialogInsetPadding
        : desktopDialogInsetPadding;
  }
}
