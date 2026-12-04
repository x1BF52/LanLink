import 'package:flutter/material.dart';

import '../models/app_models.dart';

/// Shared UI helpers to avoid repeating SnackBar & formatting logic across pages.
extension LanLinkUiX on BuildContext {
  void showToast(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(this)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(message)));
  }
}

/// Formats byte counts compactly (`0 B`, `1.2 KB`, `4.5 MB`, `1.10 GB`).
String formatCompactBytes(int bytes) => formatBytes(bytes);
