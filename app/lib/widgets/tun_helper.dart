import 'dart:io';

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../services/android_bridge.dart';
import '../services/core_client.dart';
import '../state/app_controller.dart';
import '../utils/ui_helpers.dart';
import 'md3_motion.dart';

/// Direct one-click TUN mode switcher (no redundant extra confirmation dialog before Windows UAC):
/// - While disconnected: toggles the room to TUN immediately without nagging; UAC is requested
///   automatically the moment the user clicks "启动联机".
/// - While connected: triggers in-place Windows UAC directly if not yet elevated, then restarts
///   EasyTier seamlessly so TUN <-> No-TUN takes effect right away.
Future<void> handleTunToggle(
  BuildContext context,
  AppController controller,
  bool enable,
) async {
  final s = controller.strings;
  try {
    if (!enable) {
      final restarted = await controller.switchNetworkMode('no_tun');
      if (context.mounted) {
        final modeName = Platform.isAndroid ? '免 VPN 模式' : '免权限模式';
        context.showToast(
          restarted
              ? s.t('已切回$modeName并重连', 'Switched to No-TUN & reconnected')
              : s.t('已切回$modeName', 'Switched to No-TUN'),
        );
      }
      return;
    }

    // Remember whether a session was running BEFORE UAC restarts the core daemon!
    final wasActive = controller.snapshot.session.isActive;
    final wasTempRoom = controller.snapshot.isRunningTemporaryRoom;
    final prevRole = controller.snapshot.session.role;
    InvitePayload? tempRecoveryPayload;
    var elevatedNow = false;

    // On Android, request system VpnService permission before switching an active session to TUN.
    if (wasActive && Platform.isAndroid) {
      final granted = await AndroidBridge.instance.prepareVpn();
      if (!granted) {
        if (context.mounted) {
          context.showToast(
            s.t('未授予 VPN 权限，保持免 VPN 模式', 'VPN permission denied; staying in No-TUN'),
          );
        }
        return;
      }
    }

    // On Linux, grant one-time CAP_NET_ADMIN to easytier-core via pkexec setcap before switching
    // an active session to TUN mode (if not already root or capable).
    if (wasActive &&
        Platform.isLinux &&
        !controller.snapshot.diagnostics.isElevatedAdmin) {
      var granted = false;
      try {
        granted = await controller.grantLinuxTunCapability();
      } catch (e) {
        if (context.mounted) context.showToast(e.toString());
        return;
      }
      if (!granted) {
        if (context.mounted) {
          context.showToast(
            s.t(
              '未授予 Linux TUN 权限，保持免权限模式',
              'Linux TUN permission denied; staying in No-TUN mode',
            ),
          );
        }
        return;
      }
    }

    // If currently connected on Windows without admin rights, elevate directly via native UAC
    if (wasActive &&
        Platform.isWindows &&
        !controller.snapshot.diagnostics.isElevatedAdmin) {
      // Snapshot ephemeral room credentials BEFORE UAC restarts the core daemon so we can
      // seamlessly reconnect the same temporary room in TUN mode afterwards!
      if (wasTempRoom) {
        try {
          final code = await controller.generateInvite(
            includeSecret: true,
            includeRelays: true,
          );
          tempRecoveryPayload = await controller.parseInvite(code);
        } catch (_) {}
      }

      final elevated = await controller.elevateCoreInPlaceWindows();
      if (!elevated) {
        if (context.mounted) {
          context.showToast(
            s.t('已取消系统授权，保持免权限隧道模式', 'UAC cancelled; staying in No-TUN mode'),
          );
        }
        return;
      }
      elevatedNow = true;
    }

    var restarted = await controller.switchNetworkMode('tun');
    // Elevating core restarted the daemon (which cleanly stopped the old No-TUN session),
    // so reconnect automatically — supporting BOTH saved rooms and temporary rooms!
    if (wasActive && elevatedNow && !restarted) {
      if (wasTempRoom &&
          tempRecoveryPayload != null &&
          (tempRecoveryPayload.roomSecret?.isNotEmpty ?? false)) {
        await controller.startTemporarySession(
          role: prevRole,
          roomName: tempRecoveryPayload.roomName,
          roomSecret: tempRecoveryPayload.roomSecret!,
          mode: 'tun',
          peerUris: tempRecoveryPayload.peerUris,
          hostVirtualIp: tempRecoveryPayload.hostVirtualIp,
        );
        restarted = true;
      } else if (!wasTempRoom) {
        await controller.startActiveRoom();
        restarted = true;
      }
    }
    if (context.mounted) {
      context.showToast(
        restarted
            ? s.t('已开启 TUN 并自动重连', 'TUN enabled & reconnected')
            : s.t('已选 TUN 模式，开房时请求授权', 'TUN selected (authorizes on start)'),
      );
    }
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
  }
}

/// Resolves Linux TUN permission for starting in TUN mode. Returns `'tun'` when permitted,
/// `'no_tun'` when the user opts into No-TUN fallback, or `null` when cancelled.
Future<String?> _resolveLinuxTunMode(
  BuildContext context,
  AppController controller, {
  String? roomId,
  required bool downgradeRoomOnFallback,
}) async {
  final s = controller.strings;
  if (controller.snapshot.diagnostics.isElevatedAdmin) {
    return 'tun';
  }

  final choice = await showMd3Dialog<String>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: const Icon(Icons.admin_panel_settings_outlined),
      title: Text(s.t('授予 Linux TUN 网络权限', 'Grant Linux TUN Permission')),
      content: SizedBox(
        width: responsiveDialogWidth(ctx, 500),
        child: Text(
          s.t(
            'Linux 虚拟局域网 (TUN) 需要为 easytier-core 授予一次 CAP_NET_ADMIN 能力（仅需输一次系统密码，之后永久免密）；也可改用「免权限模式」直接连接。',
            'Linux TUN mode needs one-time CAP_NET_ADMIN capability on easytier-core via pkexec (passwordless afterwards), or you can use No-TUN mode.',
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, 'cancel'),
          child: Text(s.t('取消', 'Cancel')),
        ),
        FilledButton.icon(
          onPressed: () => Navigator.pop(ctx, 'no_tun'),
          icon: const Icon(Icons.swap_horiz_rounded, size: 18),
          label: Text(s.t('免权限模式继续', 'Continue in No-TUN')),
        ),
        FilledButton.icon(
          onPressed: () => Navigator.pop(ctx, 'grant'),
          icon: const Icon(Icons.key_rounded, size: 18),
          label: Text(s.t('一键授权 TUN', 'Grant TUN Permission')),
        ),
      ],
    ),
  );

  if (choice == 'no_tun') {
    try {
      if (downgradeRoomOnFallback) {
        await controller.downgradeRoomToNoTun(roomId: roomId);
      } else {
        await controller.updateSettings(
          controller.settings.copyWith(preferredMode: 'no_tun'),
        );
      }
    } catch (_) {}
    if (context.mounted) {
      context.showToast(
        s.t('已切换为免权限模式并继续连接', 'Switched to No-TUN mode'),
      );
    }
    return 'no_tun';
  }

  if (choice == 'grant') {
    var granted = false;
    try {
      granted = await controller.grantLinuxTunCapability();
    } catch (e) {
      if (e is CoreApiException) {
        if (context.mounted) {
          context.showToast(e.message);
        }
        return null;
      }
      granted = false;
    }
    if (granted) {
      if (context.mounted) {
        context.showToast(
          s.t('已获得 TUN 网络权限', 'Linux TUN permission granted'),
        );
      }
      return 'tun';
    }
    if (context.mounted) {
      final easytierPath = controller.snapshot.diagnostics.easytierPath ??
          '/usr/lib/lanlink/bin/easytier-core';
      final cmd =
          'sudo setcap cap_net_admin,cap_net_bind_service+eip $easytierPath';
      context.showToast(
        s.t(
          '授权失败或被取消。可执行 `$cmd`，或改用免权限模式。',
          'Authorization failed or cancelled. Run `$cmd`, or use No-TUN mode.',
        ),
      );
    }
    return null;
  }
  return null;
}

/// Requests Windows in-place UAC elevation for a desired mode (`tun` / `no_tun`) without mutating
/// any saved room. Returns the resolved mode (`'tun'` or `'no_tun'`) to start with, or `null` if cancelled.
Future<String?> resolveElevatedModeForTemporarySession(
  BuildContext context,
  AppController controller, {
  required String desiredMode,
}) async {
  if (desiredMode != 'tun') {
    return desiredMode;
  }
  final s = controller.strings;
  if (Platform.isAndroid) {
    final granted = await AndroidBridge.instance.prepareVpn();
    if (granted) return 'tun';
    if (!context.mounted) return null;
    final fallbackNoTun = await showMd3Dialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.vpn_lock_outlined),
        title: Text(s.t('未授予 VPN 权限', 'VPN Permission Needed')),
        content: SizedBox(
          width: responsiveDialogWidth(ctx, 480),
          child: Text(
            s.t(
              '虚拟局域网 (TUN) 需要 Android VPN 授权，仅路由虚拟网段；也可改用免 VPN 模式。',
              'TUN mode needs Android VPN consent (only virtual LAN traffic is routed). You can also join in No-TUN mode.',
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(s.t('取消', 'Cancel')),
          ),
          FilledButton.icon(
            onPressed: () => Navigator.pop(ctx, true),
            icon: const Icon(Icons.swap_horiz_rounded, size: 18),
            label: Text(s.t('免 VPN 模式加入', 'Join in No-TUN Mode')),
          ),
        ],
      ),
    );
    if (fallbackNoTun == true) {
      try {
        await controller.updateSettings(
          controller.settings.copyWith(preferredMode: 'no_tun'),
        );
      } catch (_) {}
      return 'no_tun';
    }
    return null;
  }
  if (Platform.isLinux) {
    return _resolveLinuxTunMode(
      context,
      controller,
      downgradeRoomOnFallback: false,
    );
  }
  if (!Platform.isWindows ||
      controller.snapshot.diagnostics.isElevatedAdmin) {
    return desiredMode;
  }

  var elevated = false;
  try {
    elevated = await controller.elevateCoreInPlaceWindows();
  } catch (_) {
    elevated = false;
  }
  if (elevated) {
    return 'tun';
  }
  if (!context.mounted) return null;

  final fallbackNoTun = await showMd3Dialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: const Icon(Icons.admin_panel_settings_outlined),
      title: Text(s.t('无法开启虚拟局域网 (TUN)', 'Unable to Enable TUN')),
      content: SizedBox(
        width: responsiveDialogWidth(ctx, 480),
        child: Text(
          s.t(
            '未获取到管理员权限。可改用「免权限模式」直接连接。',
            'Administrator access was unavailable or cancelled. You can connect in No-TUN mode without admin rights.',
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(s.t('取消', 'Cancel')),
        ),
        FilledButton.icon(
          onPressed: () => Navigator.pop(ctx, true),
          icon: const Icon(Icons.swap_horiz_rounded, size: 18),
          label: Text(s.t('免权限模式加入', 'Join in No-TUN Mode')),
        ),
      ],
    ),
  );
  if (fallbackNoTun == true) {
    try {
      await controller.updateSettings(
        controller.settings.copyWith(preferredMode: 'no_tun'),
      );
    } catch (_) {}
    if (context.mounted) {
      context.showToast(
        s.t('已切换为免权限模式并继续连接', 'Switched to No-TUN mode'),
      );
    }
    return 'no_tun';
  }
  return null;
}

/// Automatically requests Windows in-place UAC elevation when starting a TUN room
/// (zero intermediate dialog — goes straight to native UAC prompt once per app session).
/// Returns `true` if caller should proceed to start the room, `false` if user cancelled UAC.
Future<bool> ensureCoreElevatedForRoom(
  BuildContext context,
  AppController controller, {
  String? roomId,
  String? expectedMode,
}) async {
  String? effectiveMode = expectedMode;
  if (effectiveMode == null) {
    RoomProfile? room = controller.activeRoom;
    if (roomId != null) {
      for (final r in controller.snapshot.rooms) {
        if (r.id == roomId) {
          room = r;
          break;
        }
      }
    }
    effectiveMode = room?.mode ?? controller.settings.preferredMode;
  }
  if (effectiveMode != 'tun') {
    return true;
  }

  final s = controller.strings;
  if (Platform.isAndroid) {
    final granted = await AndroidBridge.instance.prepareVpn();
    if (granted) return true;
    if (!context.mounted) return false;
    final fallbackNoTun = await showMd3Dialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.vpn_lock_outlined),
        title: Text(s.t('未授予 VPN 权限', 'VPN Permission Needed')),
        content: SizedBox(
          width: responsiveDialogWidth(ctx, 480),
          child: Text(
            s.t(
              '虚拟局域网 (TUN) 需要 Android VPN 授权，仅路由虚拟网段；也可改用免 VPN 模式。',
              'TUN mode needs Android VPN consent (only virtual LAN traffic is routed). You can also connect in No-TUN mode.',
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(s.t('取消', 'Cancel')),
          ),
          FilledButton.icon(
            onPressed: () => Navigator.pop(ctx, true),
            icon: const Icon(Icons.swap_horiz_rounded, size: 18),
            label: Text(s.t('免 VPN 模式继续', 'Continue in No-TUN')),
          ),
        ],
      ),
    );
    if (fallbackNoTun == true) {
      try {
        await controller.downgradeRoomToNoTun(roomId: roomId);
        if (context.mounted) {
          context.showToast(
            s.t('已切换为免 VPN 模式并继续连接', 'Switched to No-TUN mode'),
          );
        }
        return true;
      } catch (e) {
        if (context.mounted) context.showToast(e.toString());
      }
    }
    return false;
  }
  if (Platform.isLinux) {
    final resolved = await _resolveLinuxTunMode(
      context,
      controller,
      roomId: roomId,
      downgradeRoomOnFallback: true,
    );
    return resolved != null;
  }

  if (!Platform.isWindows || controller.snapshot.diagnostics.isElevatedAdmin) {
    return true;
  }

  var elevated = false;
  try {
    elevated = await controller.elevateCoreInPlaceWindows();
  } catch (_) {
    elevated = false;
  }
  if (elevated) {
    return true;
  }
  if (!context.mounted) return false;

  // Seamless fallback for non-admin accounts or cancelled UAC: offer 1-click No-TUN join!
  final fallbackNoTun = await showMd3Dialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: const Icon(Icons.admin_panel_settings_outlined),
      title: Text(s.t('无法开启虚拟局域网 (TUN)', 'Unable to Enable TUN')),
      content: SizedBox(
        width: responsiveDialogWidth(ctx, 480),
        child: Text(
          s.t(
            '未获取到管理员权限。可改用「免权限模式」直接连接。',
            'Administrator access was unavailable or cancelled. You can connect in No-TUN mode without admin rights.',
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(s.t('取消', 'Cancel')),
        ),
        FilledButton.icon(
          onPressed: () => Navigator.pop(ctx, true),
          icon: const Icon(Icons.swap_horiz_rounded, size: 18),
          label: Text(s.t('免权限模式加入', 'Join in No-TUN Mode')),
        ),
      ],
    ),
  );

  if (fallbackNoTun == true) {
    try {
      await controller.downgradeRoomToNoTun(roomId: roomId);
      if (context.mounted) {
        context.showToast(
          s.t('已切换为免权限模式并继续连接', 'Switched to No-TUN mode'),
        );
      }
      return true;
    } catch (e) {
      if (context.mounted) context.showToast(e.toString());
    }
  }
  return false;
}
