import 'dart:async';
import 'dart:ffi';
import 'dart:io';
import 'dart:ui' show Color;

import 'package:ffi/ffi.dart';
import 'package:flutter/foundation.dart' show debugPrint;

typedef _FindWindowWNative = IntPtr Function(
  Pointer<Utf16> lpClassName,
  Pointer<Utf16> lpWindowName,
);
typedef _FindWindowWDart = int Function(
  Pointer<Utf16> lpClassName,
  Pointer<Utf16> lpWindowName,
);

typedef _FindWindowExWNative = IntPtr Function(
  IntPtr hWndParent,
  IntPtr hWndChildAfter,
  Pointer<Utf16> lpszClass,
  Pointer<Utf16> lpszWindow,
);
typedef _FindWindowExWDart = int Function(
  int hWndParent,
  int hWndChildAfter,
  Pointer<Utf16> lpszClass,
  Pointer<Utf16> lpszWindow,
);

typedef _GetWindowThreadProcessIdNative = Uint32 Function(
  IntPtr hWnd,
  Pointer<Uint32> lpdwProcessId,
);
typedef _GetWindowThreadProcessIdDart = int Function(
  int hWnd,
  Pointer<Uint32> lpdwProcessId,
);

typedef _SetWindowPosNative = Int32 Function(
  IntPtr hWnd,
  IntPtr hWndInsertAfter,
  Int32 x,
  Int32 y,
  Int32 cx,
  Int32 cy,
  Uint32 uFlags,
);
typedef _SetWindowPosDart = int Function(
  int hWnd,
  int hWndInsertAfter,
  int x,
  int y,
  int cx,
  int cy,
  int uFlags,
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

typedef _ShowWindowNative = Int32 Function(IntPtr hwnd, Int32 nCmdShow);
typedef _ShowWindowDart = int Function(int hwnd, int nCmdShow);

typedef _IsIconicNative = Int32 Function(IntPtr hwnd);
typedef _IsIconicDart = int Function(int hwnd);

typedef _AllowSetForegroundWindowNative = Int32 Function(Uint32 dwProcessId);
typedef _AllowSetForegroundWindowDart = int Function(int dwProcessId);

typedef _SetForegroundWindowNative = Int32 Function(IntPtr hwnd);
typedef _SetForegroundWindowDart = int Function(int hwnd);

typedef _CreateMutexWNative = IntPtr Function(
  Pointer<Void> lpMutexAttributes,
  Int32 bInitialOwner,
  Pointer<Utf16> lpName,
);
typedef _CreateMutexWDart = int Function(
  Pointer<Void> lpMutexAttributes,
  int bInitialOwner,
  Pointer<Utf16> lpName,
);

typedef _SetLastErrorNative = Void Function(Uint32 dwErrCode);
typedef _SetLastErrorDart = void Function(int dwErrCode);

typedef _GetLastErrorNative = Uint32 Function();
typedef _GetLastErrorDart = int Function();

typedef _CloseHandleNative = Int32 Function(IntPtr hObject);
typedef _CloseHandleDart = int Function(int hObject);

typedef _ShellExecuteWNative = IntPtr Function(
  IntPtr hwnd,
  Pointer<Utf16> lpOperation,
  Pointer<Utf16> lpFile,
  Pointer<Utf16> lpParameters,
  Pointer<Utf16> lpDirectory,
  Int32 nShowCmd,
);
typedef _ShellExecuteWDart = int Function(
  int hwnd,
  Pointer<Utf16> lpOperation,
  Pointer<Utf16> lpFile,
  Pointer<Utf16> lpParameters,
  Pointer<Utf16> lpDirectory,
  int nShowCmd,
);

typedef _ShellNotifyIconWNative = Int32 Function(
  Uint32 dwMessage,
  Pointer<Uint8> lpData,
);
typedef _ShellNotifyIconWDart = int Function(
  int dwMessage,
  Pointer<Uint8> lpData,
);

typedef _SendMessageWNative = IntPtr Function(
  IntPtr hWnd,
  Uint32 msg,
  IntPtr wParam,
  IntPtr lParam,
);
typedef _SendMessageWDart = int Function(
  int hWnd,
  int msg,
  int wParam,
  int lParam,
);

typedef _LoadIconWNative = IntPtr Function(
  IntPtr hInstance,
  IntPtr lpIconName,
);
typedef _LoadIconWDart = int Function(
  int hInstance,
  int lpIconName,
);

/// Locates THIS process's own Flutter Win32 window (`FLUTTER_RUNNER_WIN32_WINDOW` matching `pid`),
/// guaranteeing we never accidentally target an Explorer folder or browser tab titled "LanLink".
int _findOwnFlutterHwndWindows(DynamicLibrary user32, String windowTitle) {
  final findWindowExW =
      user32.lookupFunction<_FindWindowExWNative, _FindWindowExWDart>(
    'FindWindowExW',
  );
  final getWindowThreadProcessId = user32.lookupFunction<
      _GetWindowThreadProcessIdNative, _GetWindowThreadProcessIdDart>(
    'GetWindowThreadProcessId',
    isLeaf: true,
  );
  final getActiveWindow =
      user32.lookupFunction<_GetActiveWindowNative, _GetActiveWindowDart>(
    'GetActiveWindow',
    isLeaf: true,
  );

  final classPtr = 'FLUTTER_RUNNER_WIN32_WINDOW'.toNativeUtf16();
  final pidPtr = calloc<Uint32>();
  try {
    var cursor = 0;
    for (var i = 0; i < 64; i++) {
      final hwnd = findWindowExW(0, cursor, classPtr, nullptr);
      if (hwnd == 0) break;
      pidPtr.value = 0;
      getWindowThreadProcessId(hwnd, pidPtr);
      if (pidPtr.value == pid) {
        return hwnd;
      }
      cursor = hwnd;
    }
    final active = getActiveWindow();
    if (active != 0) {
      pidPtr.value = 0;
      getWindowThreadProcessId(active, pidPtr);
      if (pidPtr.value == pid) {
        return active;
      }
    }
  } finally {
    calloc.free(classPtr);
    calloc.free(pidPtr);
  }
  return 0;
}

/// Syncs the native Windows 10/11 title bar & DWM outer frame with Flutter's active MD3 theme.
// Cache Windows system DLL handles per-isolate so repeated theme/window calls never leak LoadLibrary refcounts.
// Top-level final variables in Dart are lazily initialized on first access automatically.
final DynamicLibrary _user32Dll = DynamicLibrary.open('user32.dll');
final DynamicLibrary _dwmapiDll = DynamicLibrary.open('dwmapi.dll');
final DynamicLibrary _shell32Dll = DynamicLibrary.open('shell32.dll');
final DynamicLibrary _kernel32Dll = DynamicLibrary.open('kernel32.dll');

/// Cloaks or uncloaks this Flutter HWND via `DWMWA_CLOAK` (attr 13, Win8/10/11).
/// Cloaking lets `ShowWindow` make the window logically visible so Flutter's GPU compositor
/// renders and presents its first real frames while keeping the window 100% invisible on screen
/// — completely eliminating the startup black box & white DWM top-bar flash.
bool setWindowsCloaked(bool cloaked, {String windowTitle = 'LanLink'}) {
  if (!Platform.isWindows) return false;
  try {
    final hwnd = _findOwnFlutterHwndWindows(_user32Dll, windowTitle);
    if (hwnd == 0) return false;
    final dwmSetWindowAttribute = _dwmapiDll.lookupFunction<
        _DwmSetWindowAttributeNative, _DwmSetWindowAttributeDart>(
      'DwmSetWindowAttribute',
    );
    final flag = calloc<Uint32>()..value = cloaked ? 1 : 0;
    try {
      // DWMWA_CLOAK = 13
      return dwmSetWindowAttribute(hwnd, 13, flag, sizeOf<Uint32>()) == 0;
    } finally {
      calloc.free(flag);
    }
  } catch (_) {
    return false;
  }
}

/// Returns `true` if our own Flutter HWND was located and styled (false if window isn't ready yet).
bool applyWindowsTitleBarTheme({
  required bool isDark,
  required Color surfaceColor,
  String windowTitle = 'LanLink',
}) {
  if (!Platform.isWindows) return false;

  try {
    final user32 = _user32Dll;
    final dwmapi = _dwmapiDll;

    final dwmSetWindowAttribute = dwmapi.lookupFunction<
        _DwmSetWindowAttributeNative, _DwmSetWindowAttributeDart>(
      'DwmSetWindowAttribute',
    );
    final setWindowPos =
        user32.lookupFunction<_SetWindowPosNative, _SetWindowPosDart>(
      'SetWindowPos',
    );

    final hwnd = _findOwnFlutterHwndWindows(user32, windowTitle);
    if (hwnd == 0) return false;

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

    // 2. Keep Win11 rounded corners (DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2),
    //    match caption color (DWMWA_CAPTION_COLOR = 35, COLORREF = 0x00BBGGRR), and strip the
    //    1px dark U-shaped left/bottom/right frame border via DWMWA_BORDER_COLOR = 34
    //    (0xFFFFFFFE = DWMWA_COLOR_NONE on Win11; falls back to surface COLORREF if unsupported).
    final r = (surfaceColor.r * 255).round() & 0xFF;
    final g = (surfaceColor.g * 255).round() & 0xFF;
    final b = (surfaceColor.b * 255).round() & 0xFF;
    final colorRef = (b << 16) | (g << 8) | r;
    final cornerRoundPtr = calloc<Uint32>()..value = 2;
    final colorPtr = calloc<Uint32>()..value = colorRef;
    final borderNonePtr = calloc<Uint32>()..value = 0xFFFFFFFE;
    try {
      dwmSetWindowAttribute(hwnd, 33, cornerRoundPtr, sizeOf<Uint32>());
      dwmSetWindowAttribute(hwnd, 35, colorPtr, sizeOf<Uint32>());
      final borderHr = dwmSetWindowAttribute(
        hwnd,
        34,
        borderNonePtr,
        sizeOf<Uint32>(),
      );
      if (borderHr != 0) {
        dwmSetWindowAttribute(hwnd, 34, colorPtr, sizeOf<Uint32>());
      }
      // Force DWM to re-composite the non-client frame immediately (SWP_NOSIZE|SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE|SWP_FRAMECHANGED = 0x0037)
      setWindowPos(hwnd, 0, 0, 0, 0, 0, 0x0037);
    } finally {
      calloc.free(cornerRoundPtr);
      calloc.free(colorPtr);
      calloc.free(borderNonePtr);
    }
    return true;
  } catch (_) {
    // Non-fatal fallback if DWM API is unavailable on older Windows builds.
    return false;
  }
}

/// Launches a Windows executable with Administrator privileges via native `ShellExecuteW("runas")`.
/// Zero console window flash; returns true if UAC was accepted and process launched (`HINSTANCE > 32`).
bool launchElevatedProcessWindows({
  required String executablePath,
  required String arguments,
  required String workingDirectory,
}) {
  if (!Platform.isWindows) return false;

  try {
    final shell32 = _shell32Dll;
    final shellExecuteW =
        shell32.lookupFunction<_ShellExecuteWNative, _ShellExecuteWDart>(
      'ShellExecuteW',
    );

    final opPtr = 'runas'.toNativeUtf16();
    final filePtr = executablePath.toNativeUtf16();
    final paramsPtr = arguments.toNativeUtf16();
    final dirPtr = workingDirectory.toNativeUtf16();
    try {
      // SW_HIDE = 0 (lanlink-core.exe is already windows_subsystem="windows")
      final res = shellExecuteW(0, opPtr, filePtr, paramsPtr, dirPtr, 0);
      return res > 32;
    } finally {
      calloc.free(opPtr);
      calloc.free(filePtr);
      calloc.free(paramsPtr);
      calloc.free(dirPtr);
    }
  } catch (_) {
    return false;
  }
}

// Keep the single-instance Windows Mutex handle alive for the lifetime of `lanlink_app.exe`.
// Windows automatically releases it when the process exits (even on crash).
int _singleInstanceMutexHandle = 0;

/// Explicitly releases the single-instance mutex right before tearing down the window on exit,
/// preventing an `--after-update` relaunch from racing with the dying process.
void releaseSingleInstanceWindows() {
  if (!Platform.isWindows || _singleInstanceMutexHandle == 0) return;
  final handle = _singleInstanceMutexHandle;
  _singleInstanceMutexHandle = 0;
  try {
    final kernel32 = _kernel32Dll;
    final closeHandle = kernel32.lookupFunction<_CloseHandleNative, _CloseHandleDart>(
      'CloseHandle',
      isLeaf: true,
    );
    closeHandle(handle);
  } catch (_) {}
}

/// Acquires a process-lifetime Windows named mutex so warm double-clicks of `LanLink.exe`
/// activate the already-running window instead of spawning a second GUI racing for port 17890.
/// Returns `true` if this is the primary instance, or `false` if another instance is already active.
///
/// Uses `isLeaf: true` for `SetLastError` -> `CreateMutexW` -> `GetLastError` so Dart VM
/// safepoints/GC never clobber Win32's thread-local `LastError` between calls.
/// When launched via `--after-update` (`LANLINK_AFTER_UPDATE=1`), waits up to 15s for the
/// previous instance to finish exiting instead of spawning a competing instance. If the mutex
/// is still marked owned after 15s but no surviving old Flutter window exists, allows takeover
/// so the relaunched app never silently disappears.
bool acquireSingleInstanceWindows({String windowTitle = 'LanLink'}) {
  if (!Platform.isWindows) return true;
  if (_singleInstanceMutexHandle != 0) return true;

  try {
    final kernel32 = _kernel32Dll;
    final setLastError =
        kernel32.lookupFunction<_SetLastErrorNative, _SetLastErrorDart>(
      'SetLastError',
      isLeaf: true,
    );
    final createMutexW =
        kernel32.lookupFunction<_CreateMutexWNative, _CreateMutexWDart>(
      'CreateMutexW',
      isLeaf: true,
    );
    final getLastError =
        kernel32.lookupFunction<_GetLastErrorNative, _GetLastErrorDart>(
      'GetLastError',
      isLeaf: true,
    );
    final closeHandle =
        kernel32.lookupFunction<_CloseHandleNative, _CloseHandleDart>(
      'CloseHandle',
      isLeaf: true,
    );

    final isAfterUpdate = Platform.environment['LANLINK_AFTER_UPDATE'] == '1';
    final maxAttempts = isAfterUpdate ? 75 : 1;
    final mutexName = 'Local\\LanLink_App_SingleInstance_v1'.toNativeUtf16();
    try {
      for (var attempt = 0; attempt < maxAttempts; attempt++) {
        setLastError(0);
        final handle = createMutexW(nullptr, 0, mutexName);
        final lastErr = getLastError();

        // ERROR_ALREADY_EXISTS = 183: judge ownership by LastError, not handle alone,
        // so a null handle paired with 183 never falls through to a competing instance.
        if (lastErr == 183) {
          if (handle != 0) {
            closeHandle(handle);
          } else {
            debugPrint(
              '[LanLink] CreateMutexW returned handle=0 with ERROR_ALREADY_EXISTS (183).',
            );
          }
          if (isAfterUpdate && attempt + 1 < maxAttempts) {
            sleep(const Duration(milliseconds: 200));
            continue;
          }
          final activated = _bringExistingWindowToFrontWindows(windowTitle);
          if (isAfterUpdate && !activated) {
            debugPrint(
              '[LanLink] --after-update mutex still held after retries, but no live old '
              'window exists; taking over startup instead of exiting.',
            );
            break;
          }
          debugPrint(
            '[LanLink] Single-instance mutex already exists (183); '
            'brought existing window to front: $activated.',
          );
          return false;
        }

        if (handle != 0) {
          _singleInstanceMutexHandle = handle;
          return true;
        }

        // handle == 0 with lastErr != 183: mutex creation genuinely failed (ACL, security
        // software hook, etc.) — never confuse this with ERROR_ALREADY_EXISTS. Log loudly;
        // avoid killing a legitimate normal startup solely because AV blocked CreateMutexW.
        debugPrint(
          '[LanLink] CreateMutexW failed (handle=0, lastError=$lastErr, '
          'isAfterUpdate=$isAfterUpdate).',
        );
        if (isAfterUpdate && attempt + 1 < maxAttempts) {
          sleep(const Duration(milliseconds: 200));
          continue;
        }
        break;
      }
    } finally {
      calloc.free(mutexName);
    }
    return true;
  } catch (e, st) {
    debugPrint('[LanLink] acquireSingleInstanceWindows error: $e\n$st');
    return true;
  }
}

bool _bringExistingWindowToFrontWindows(String windowTitle) {
  try {
    final user32 = _user32Dll;
    final findWindowW =
        user32.lookupFunction<_FindWindowWNative, _FindWindowWDart>(
      'FindWindowW',
    );
    final allowSetForegroundWindow = user32.lookupFunction<
        _AllowSetForegroundWindowNative, _AllowSetForegroundWindowDart>(
      'AllowSetForegroundWindow',
      isLeaf: true,
    );
    final showWindow = user32.lookupFunction<_ShowWindowNative, _ShowWindowDart>(
      'ShowWindow',
      isLeaf: true,
    );
    final isIconic = user32.lookupFunction<_IsIconicNative, _IsIconicDart>(
      'IsIconic',
      isLeaf: true,
    );
    final setForegroundWindow = user32.lookupFunction<
        _SetForegroundWindowNative, _SetForegroundWindowDart>(
      'SetForegroundWindow',
      isLeaf: true,
    );

    final classPtr = 'FLUTTER_RUNNER_WIN32_WINDOW'.toNativeUtf16();
    final titlePtr = windowTitle.toNativeUtf16();
    int hwnd = 0;
    try {
      // Strictly match Flutter's window class so an Explorer folder or browser tab
      // titled "LanLink" can never be falsely focused as an existing instance.
      hwnd = findWindowW(classPtr, titlePtr);
    } finally {
      calloc.free(classPtr);
      calloc.free(titlePtr);
    }
    if (hwnd != 0) {
      // ASFW_ANY = 0xFFFFFFFF; SW_SHOW = 5 (resurrects tray-hidden windows); SW_RESTORE = 9.
      allowSetForegroundWindow(0xFFFFFFFF);
      showWindow(hwnd, 5);
      if (isIconic(hwnd) != 0) {
        showWindow(hwnd, 9);
      }
      setForegroundWindow(hwnd);
      return true;
    }
  } catch (e) {
    debugPrint('[LanLink] Failed to activate existing window: $e');
  }
  return false;
}

/// Opens Windows Explorer and highlights [filePath], falling back to opening its parent folder.
Future<void> revealFileInOsManager(String filePath) async {
  final file = File(filePath);
  final parentPath = file.parent.path;
  // Reject embedded quotes for Explorer `/select,"..."` so a crafted filename cannot
  // terminate the quoted token and inject extra Explorer switches. Fall back to parent dir.
  final hasQuote = filePath.contains('"');
  if (hasQuote) {
    debugPrint(
      '[LanLink] revealFileInOsManager: path contains double quotes; '
      'opening parent directory without /select.',
    );
  }
  try {
    if (Platform.isWindows) {
      if (!hasQuote && file.existsSync()) {
        // Use ShellExecuteW so Explorer receives the exact `/select,"<path>"` token cleanly
        // even when filePath contains spaces or special characters.
        final shell32 = _shell32Dll;
        final shellExecuteW =
            shell32.lookupFunction<_ShellExecuteWNative, _ShellExecuteWDart>(
          'ShellExecuteW',
        );
        final opPtr = 'open'.toNativeUtf16();
        final exePtr = 'explorer.exe'.toNativeUtf16();
        final paramsPtr = '/select,"$filePath"'.toNativeUtf16();
        final dirPtr = parentPath.toNativeUtf16();
        try {
          // SW_SHOWNORMAL = 1
          final res = shellExecuteW(0, opPtr, exePtr, paramsPtr, dirPtr, 1);
          if (res > 32) return;
        } finally {
          calloc.free(opPtr);
          calloc.free(exePtr);
          calloc.free(paramsPtr);
          calloc.free(dirPtr);
        }
      }
      await Process.start('explorer.exe', [parentPath], runInShell: false);
    } else if (Platform.isMacOS) {
      if (file.existsSync()) {
        await Process.start('open', ['-R', filePath], runInShell: false);
      } else {
        await Process.start('open', [parentPath], runInShell: false);
      }
    } else if (Platform.isLinux) {
      await Process.start('xdg-open', [parentPath], runInShell: false);
    }
  } catch (_) {
    try {
      if (Platform.isWindows) {
        await Process.start('explorer.exe', [parentPath], runInShell: false);
      }
    } catch (_) {}
  }
}

const int _kWinNotifyIconId = 0x4C4B50; // Distinct uID so it never collides with tray_manager
const int _kNotifyIconDataWSizeX64 = 976;
int _winNotifyHwnd = 0;
bool _winNotifyIconAdded = false;
Timer? _winNotifyCleanupTimer;

void _writeUtf16Fixed(Pointer<Uint8> base, int byteOffset, int maxCodeUnits, String text) {
  final out = Pointer<Uint16>.fromAddress(base.address + byteOffset);
  final limit = maxCodeUnits - 1;
  var written = 0;
  // Walk Unicode scalar values (runes) so truncation never splits a UTF-16 surrogate pair
  // and embedded NUL characters are stripped cleanly.
  for (final rune in text.runes) {
    if (rune == 0) continue;
    if (rune <= 0xFFFF) {
      if (rune >= 0xD800 && rune <= 0xDFFF) continue;
      if (written + 1 > limit) break;
      out[written] = rune;
      written += 1;
    } else {
      if (written + 2 > limit) break;
      final adj = rune - 0x10000;
      out[written] = 0xD800 + (adj >> 10);
      out[written + 1] = 0xDC00 + (adj & 0x3FF);
      written += 2;
    }
  }
  out[written] = 0;
}

/// Displays a native Windows 10/11 Action Center toast notification via Win32 `Shell_NotifyIconW`
/// (`NIF_INFO`), using zero child processes and zero shell/PowerShell invocation.
bool showWindowsSystemNotification({
  required String title,
  required String body,
  String windowTitle = 'LanLink',
}) {
  if (!Platform.isWindows || sizeOf<IntPtr>() != 8) return false;
  try {
    final user32 = _user32Dll;
    final shell32 = _shell32Dll;
    final hwnd = _findOwnFlutterHwndWindows(user32, windowTitle);
    if (hwnd == 0) return false;

    final shellNotifyIconW =
        shell32.lookupFunction<_ShellNotifyIconWNative, _ShellNotifyIconWDart>(
      'Shell_NotifyIconW',
    );
    final sendMessageW =
        user32.lookupFunction<_SendMessageWNative, _SendMessageWDart>(
      'SendMessageW',
    );
    final loadIconW =
        user32.lookupFunction<_LoadIconWNative, _LoadIconWDart>(
      'LoadIconW',
      isLeaf: true,
    );

    // Reuse LanLink's own window icon (WM_GETICON = 0x007F, ICON_SMALL = 0 / ICON_BIG = 1)
    var hIcon = sendMessageW(hwnd, 0x007F, 0, 0);
    if (hIcon == 0) {
      hIcon = sendMessageW(hwnd, 0x007F, 1, 0);
    }
    if (hIcon == 0) {
      // IDI_APPLICATION = 32512
      hIcon = loadIconW(0, 32512);
    }

    final data = calloc<Uint8>(_kNotifyIconDataWSizeX64);
    try {
      // x64 NOTIFYICONDATAW exact offsets:
      // 0: cbSize (u32), 8: hWnd (u64), 16: uID (u32), 20: uFlags (u32),
      // 32: hIcon (u64), 40: szTip[128], 304: szInfo[256], 816: uTimeout (u32),
      // 820: szInfoTitle[64], 948: dwInfoFlags (u32)
      final baseAddr = data.address;
      Pointer<Uint32>.fromAddress(baseAddr).value = _kNotifyIconDataWSizeX64;
      Pointer<IntPtr>.fromAddress(baseAddr + 8).value = hwnd;
      Pointer<Uint32>.fromAddress(baseAddr + 16).value = _kWinNotifyIconId;
      // NIF_ICON (0x02) | NIF_TIP (0x04) | NIF_INFO (0x10)
      Pointer<Uint32>.fromAddress(baseAddr + 20).value = 0x02 | 0x04 | 0x10;
      Pointer<IntPtr>.fromAddress(baseAddr + 32).value = hIcon;
      _writeUtf16Fixed(data, 40, 128, 'LanLink');
      _writeUtf16Fixed(data, 304, 256, body.trim());
      Pointer<Uint32>.fromAddress(baseAddr + 816).value = 0;
      _writeUtf16Fixed(data, 820, 64, title.trim().isEmpty ? 'LanLink' : title.trim());
      // NIIF_INFO (0x01)
      Pointer<Uint32>.fromAddress(baseAddr + 948).value = 0x01;

      // NIM_ADD = 0, NIM_MODIFY = 1, NIM_SETVERSION = 4 (NOTIFYICON_VERSION_4 = 4)
      var ok = false;
      if (_winNotifyIconAdded && _winNotifyHwnd == hwnd) {
        ok = shellNotifyIconW(1, data) != 0;
        if (!ok) {
          // Recover automatically if explorer.exe restarted and dropped our shell icon slot.
          _winNotifyIconAdded = false;
          _winNotifyHwnd = 0;
        }
      }
      if (!ok) {
        ok = shellNotifyIconW(0, data) != 0;
        if (ok) {
          Pointer<Uint32>.fromAddress(baseAddr + 816).value = 4; // NOTIFYICON_VERSION_4
          shellNotifyIconW(4, data);
        }
      }
      if (ok) {
        _winNotifyIconAdded = true;
        _winNotifyHwnd = hwnd;
        _winNotifyCleanupTimer?.cancel();
        _winNotifyCleanupTimer = Timer(const Duration(seconds: 15), () {
          cleanupWindowsSystemNotification();
        });
      }
      return ok;
    } finally {
      calloc.free(data);
    }
  } catch (_) {
    return false;
  }
}

/// Cleans up the temporary Win32 balloon notification slot if still registered.
void cleanupWindowsSystemNotification() {
  _winNotifyCleanupTimer?.cancel();
  _winNotifyCleanupTimer = null;
  if (!Platform.isWindows || !_winNotifyIconAdded || _winNotifyHwnd == 0) {
    _winNotifyIconAdded = false;
    return;
  }
  try {
    final shellNotifyIconW = _shell32Dll
        .lookupFunction<_ShellNotifyIconWNative, _ShellNotifyIconWDart>(
      'Shell_NotifyIconW',
    );
    final data = calloc<Uint8>(_kNotifyIconDataWSizeX64);
    try {
      final baseAddr = data.address;
      Pointer<Uint32>.fromAddress(baseAddr).value = _kNotifyIconDataWSizeX64;
      Pointer<IntPtr>.fromAddress(baseAddr + 8).value = _winNotifyHwnd;
      Pointer<Uint32>.fromAddress(baseAddr + 16).value = _kWinNotifyIconId;
      // NIM_DELETE = 2
      shellNotifyIconW(2, data);
    } finally {
      calloc.free(data);
    }
  } catch (_) {}
  _winNotifyIconAdded = false;
  _winNotifyHwnd = 0;
}
