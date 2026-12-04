import 'dart:io';

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../utils/ui_helpers.dart';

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
        context.showToast(
          restarted
              ? s.t('已切回免权限隧道，并已自动重连生效', 'Switched to No-TUN & reconnected')
              : s.t('已切回免权限隧道模式', 'Switched to No-TUN mode'),
        );
      }
      return;
    }

    // Remember whether a session was running BEFORE UAC restarts the core daemon!
    final wasActive = controller.snapshot.session.isActive;
    var elevatedNow = false;

    // If currently connected on Windows without admin rights, elevate directly via native UAC
    if (wasActive &&
        Platform.isWindows &&
        !controller.snapshot.diagnostics.isElevatedAdmin) {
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
    // so reconnect automatically to make mid-session No-TUN -> TUN switching truly seamless.
    if (wasActive && elevatedNow && !restarted) {
      await controller.startActiveRoom();
      restarted = true;
    }
    if (context.mounted) {
      context.showToast(
        restarted
            ? s.t('已开启虚拟局域网 (TUN)，并已自动重连生效！', 'TUN enabled & reconnected!')
            : s.t('已切换为 TUN 模式，点「启动联机」时将自动请求授权', 'TUN mode selected'),
      );
    }
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
  }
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
  if (!Platform.isWindows || controller.snapshot.diagnostics.isElevatedAdmin) {
    return true;
  }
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
    effectiveMode = room?.mode;
  }
  if (effectiveMode != 'tun') {
    return true;
  }

  final s = controller.strings;
  try {
    final ok = await controller.elevateCoreInPlaceWindows();
    if (!ok && context.mounted) {
      context.showToast(
        s.t(
          '已取消 TUN 授权（如需免权限运行，可关闭 TUN 开关后再启动）',
          'TUN UAC cancelled (turn off TUN for driver-free mode)',
        ),
      );
    }
    return ok;
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
    return false;
  }
}
