import 'dart:io';

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';

void _toast(BuildContext context, String msg) {
  if (!context.mounted) return;
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
}

/// FlClash-style one-click TUN mode switcher:
/// - On Windows without admin rights, shows a short friendly prompt and elevates ONLY
///   the background `lanlink-core.exe` in-place via native UAC (the window stays open!).
/// - Automatically restarts EasyTier if currently connected so TUN <-> No-TUN takes effect immediately.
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
        _toast(
          context,
          restarted
              ? s.t('已切回免权限隧道，并已自动重连生效', 'Switched to No-TUN & reconnected')
              : s.t('已切回免权限隧道模式', 'Switched to No-TUN mode'),
        );
      }
      return;
    }

    if (Platform.isWindows && !controller.snapshot.diagnostics.isElevatedAdmin) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          icon: const Icon(Icons.verified_user_outlined),
          title: Text(s.t('一键开启虚拟局域网 (TUN)', 'Enable Virtual LAN (TUN)')),
          content: SizedBox(
            width: 420,
            child: Text(
              s.t(
                '开启 TUN 虚拟网卡后，所有局域网游戏均可直接联机，无需配置端口转发。\n\n'
                'Windows 创建虚拟网卡需要授权一次后台核心进程：点下方按钮后，在系统弹窗点「是」即可（本窗口不会关闭，关闭软件后仍会自动彻底清理无残留）。',
                'TUN creates a virtual LAN adapter so almost all LAN games work with zero port forwarding.\n\n'
                'Windows requires a one-time UAC approval for the background core (this window stays open and cleans up automatically on exit).',
              ),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: Text(s.t('暂不开启', 'Cancel')),
            ),
            FilledButton.icon(
              onPressed: () => Navigator.pop(ctx, true),
              icon: const Icon(Icons.shield_outlined, size: 18),
              label: Text(s.t('授权并开启 TUN', 'Authorize & Enable')),
            ),
          ],
        ),
      );
      if (confirmed != true) return;

      final elevated = await controller.elevateCoreInPlaceWindows();
      if (!elevated) {
        if (context.mounted) {
          _toast(
            context,
            s.t('已取消系统授权，保持免权限隧道模式', 'UAC cancelled; staying in No-TUN mode'),
          );
        }
        return;
      }
    }

    final restarted = await controller.switchNetworkMode('tun');
    if (context.mounted) {
      _toast(
        context,
        restarted
            ? s.t('已开启虚拟局域网 (TUN)，并已自动重连生效！', 'TUN enabled & reconnected!')
            : s.t('已开启虚拟局域网 (TUN) 模式，点右下角启动联机即可生效', 'TUN mode enabled'),
      );
    }
  } catch (e) {
    if (context.mounted) _toast(context, e.toString());
  }
}

/// Ensures the background core is elevated if the room being started uses TUN mode on Windows.
/// Returns `true` if caller should proceed to start the room, `false` if user cancelled UAC.
Future<bool> ensureCoreElevatedForRoom(
  BuildContext context,
  AppController controller, {
  String? roomId,
}) async {
  if (!Platform.isWindows || controller.snapshot.diagnostics.isElevatedAdmin) {
    return true;
  }
  RoomProfile? room = controller.activeRoom;
  if (roomId != null) {
    for (final r in controller.snapshot.rooms) {
      if (r.id == roomId) {
        room = r;
        break;
      }
    }
  }
  if (room == null || room.mode != 'tun') {
    return true;
  }

  final s = controller.strings;
  final confirmed = await showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: const Icon(Icons.shield_outlined),
      title: Text(s.t('当前房间使用 TUN 模式', 'Room Uses TUN Mode')),
      content: SizedBox(
        width: 420,
        child: Text(
          s.t(
            '该房间配置为虚拟局域网 (TUN) 模式，需要授权后台核心一次才能创建虚拟网卡。\n'
            '点「授权并启动」后在系统弹窗点「是」即可直接开玩！',
            'This room uses Virtual LAN (TUN) mode. Approve the one-time UAC prompt to start immediately.',
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(s.t('取消', 'Cancel')),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(ctx, true),
          child: Text(s.t('授权并启动', 'Authorize & Start')),
        ),
      ],
    ),
  );
  if (confirmed != true) return false;

  final ok = await controller.elevateCoreInPlaceWindows();
  if (!ok && context.mounted) {
    _toast(context, s.t('未完成系统授权，已取消启动', 'UAC authorization cancelled'));
  }
  return ok;
}
