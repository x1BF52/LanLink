import 'dart:ffi';
import 'dart:io';
import 'dart:ui' show Color;

import 'package:ffi/ffi.dart';

typedef _FindWindowWNative = IntPtr Function(
  Pointer<Utf16> lpClassName,
  Pointer<Utf16> lpWindowName,
);
typedef _FindWindowWDart = int Function(
  Pointer<Utf16> lpClassName,
  Pointer<Utf16> lpWindowName,
);

typedef _GetActiveWindowNative = IntPtr Function();
typedef _GetActiveWindowDart = int Function();

typedef _DwmSetWindowAttributeNative = Int32 Function(
  IntPtr hwnd,
  Uint32 dwAttribute,
  Pointer<Uint32> pvAttribute,
  Uint32 cbAttribute,
);
typedef _DwmSetWindowAttributeDart = int Function(
  int hwnd,
  int dwAttribute,
  Pointer<Uint32> pvAttribute,
  int cbAttribute,
);

/// Syncs the native Windows 10/11 title bar with Flutter's active MD3 light/dark theme
/// and surface color so dark mode never leaves a glaring white caption bar at the top.
void applyWindowsTitleBarTheme({
  required bool isDark,
  required Color surfaceColor,
  String windowTitle = 'LanLink',
}) {
  if (!Platform.isWindows) return;

  try {
    final user32 = DynamicLibrary.open('user32.dll');
    final dwmapi = DynamicLibrary.open('dwmapi.dll');

    final findWindowW =
        user32.lookupFunction<_FindWindowWNative, _FindWindowWDart>(
      'FindWindowW',
    );
    final getActiveWindow =
        user32.lookupFunction<_GetActiveWindowNative, _GetActiveWindowDart>(
      'GetActiveWindow',
    );
    final dwmSetWindowAttribute = dwmapi.lookupFunction<
        _DwmSetWindowAttributeNative, _DwmSetWindowAttributeDart>(
      'DwmSetWindowAttribute',
    );

    final titlePtr = windowTitle.toNativeUtf16();
    int hwnd = 0;
    try {
      hwnd = findWindowW(nullptr, titlePtr);
    } finally {
      calloc.free(titlePtr);
    }
    if (hwnd == 0) {
      hwnd = getActiveWindow();
    }
    if (hwnd == 0) return;

    // 1. Toggle DWMWA_USE_IMMERSIVE_DARK_MODE (attr 20 on Win10 20H1+/Win11, attr 19 on older Win10)
    final darkFlag = calloc<Uint32>()..value = isDark ? 1 : 0;
    try {
      final hr = dwmSetWindowAttribute(hwnd, 20, darkFlag, sizeOf<Uint32>());
      if (hr != 0) {
        dwmSetWindowAttribute(hwnd, 19, darkFlag, sizeOf<Uint32>());
      }
    } finally {
      calloc.free(darkFlag);
    }

    // 2. Match Windows 11 caption color (DWMWA_CAPTION_COLOR = 35, COLORREF = 0x00BBGGRR)
    //    Harmlessly ignored on Windows 10.
    final r = (surfaceColor.r * 255).round() & 0xFF;
    final g = (surfaceColor.g * 255).round() & 0xFF;
    final b = (surfaceColor.b * 255).round() & 0xFF;
    final colorRef = (b << 16) | (g << 8) | r;
    final colorPtr = calloc<Uint32>()..value = colorRef;
    try {
      dwmSetWindowAttribute(hwnd, 35, colorPtr, sizeOf<Uint32>());
    } finally {
      calloc.free(colorPtr);
    }
  } catch (_) {
    // Non-fatal fallback if DWM API is unavailable on older Windows builds.
  }
}
