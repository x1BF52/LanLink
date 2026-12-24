import 'dart:io';

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../services/android_bridge.dart';
import '../services/core_client.dart';
import '../state/app_controller.dart';
import '../utils/ui_helpers.dart';
import 'md3_motion.dart';

/// Direct one-click TUN mode switcher (no redundant extra confirmation dialog before system authorization):
/// - While disconnected: toggles the room to TUN immediately without nagging; authorization is
///   requested automatically the moment the user clicks "启动联机".
/// - While connected: triggers in-place system elevation directly if not yet elevated, then restarts
///   EasyTier seamlessly so TUN <-> No-TUN takes effect right away.
Future<void> handleTunToggle(
  BuildContext context,
  AppController controller,
  bool enable, {
  String? sessionId,
  String? roomId,
}) async {
  final s = controller.strings;
  try {
    final preSnap = controller.snapshot;
    final explicitSessionId =
        (sessionId != null && sessionId.isNotEmpty) ? sessionId : null;
    final explicitRoomId =
        (roomId != null && roomId.isNotEmpty) ? roomId : null;
    ActiveSessionEntry? targetEntry;
    if (explicitSessionId != null) {
      for (final e in preSnap.sessions) {
        if (e.sessionId == explicitSessionId) {
          targetEntry = e;
          break;
        }
      }
    }
    if (targetEntry == null && explicitRoomId != null) {
      for (final e in preSnap.sessions) {
        if (e.roomId == explicitRoomId) {
          targetEntry = e;
          break;
        }
      }
    }
    final targetSession = targetEntry?.session ?? preSnap.session;
    final targetSid =
        (targetEntry != null && targetEntry.sessionId.isNotEmpty)
            ? targetEntry.sessionId
            : (targetSession.sessionId.isNotEmpty
                ? targetSession.sessionId
                : preSnap.session.sessionId);
    final wasActive = targetSession.isActive;
    final prevRole = targetSession.role;
    String? targetSavedRoomId;
    if (targetEntry != null) {
      if (!targetEntry.isEphemeral) {
        final directRoomId =
            (targetEntry.roomId != null && targetEntry.roomId!.isNotEmpty)
                ? targetEntry.roomId
                : ((targetSession.roomId != null &&
                        targetSession.roomId!.isNotEmpty)
                    ? targetSession.roomId
                    : null);
        if (directRoomId != null) {
          targetSavedRoomId = directRoomId;
        } else if (targetSession.roomName.isNotEmpty) {
          for (final r in preSnap.rooms) {
            if (r.roomName == targetSession.roomName) {
              targetSavedRoomId = r.id;
              break;
            }
          }
        }
      }
    } else if (!preSnap.isRunningTemporaryRoom) {
      targetSavedRoomId =
          (preSnap.session.roomId != null &&
                  preSnap.session.roomId!.isNotEmpty)
              ? preSnap.session.roomId
              : (preSnap.runningSavedRoom?.id ?? preSnap.activeRoom?.id);
    }
    final wasTempRoom = targetEntry != null
        ? (targetSession.isActive && targetEntry.isEphemeral)
        : preSnap.isRunningTemporaryRoom;
    final wasCiv6ForThisRoom = preSnap.civ6.enabled &&
        (preSnap.civ6.ownerSessionId == null ||
            preSnap.civ6.ownerSessionId == targetSid);

    if (!enable) {
      final sid = wasActive && targetSid.isNotEmpty ? targetSid : null;
      final restarted =
          await controller.switchNetworkMode('no_tun', sessionId: sid);
      if (context.mounted) {
        final modeNameZh = Platform.isAndroid ? '免 VPN 模式' : '免权限模式';
        final modeNameEn = Platform.isAndroid ? 'No-VPN' : 'No-TUN';
        context.showToast(
          restarted
              ? s.t(
                  '已切回$modeNameZh并重连',
                  'Switched to $modeNameEn & reconnected',
                )
              : s.t('已切回$modeNameZh', 'Switched to $modeNameEn'),
        );
      }
      return;
    }

    // Remember whether a session was running before elevation restarts the core daemon.
    final prevRunningSavedRoomIds = <String>[
      for (final entry in preSnap.sessions)
        if (entry.session.isActive &&
            entry.roomId != null &&
            entry.roomId!.isNotEmpty)
          entry.roomId!,
    ];
    InvitePayload? tempRecoveryPayload;
    var elevatedNow = false;

    // On Android, request system VpnService permission before switching an active session to TUN.
    if (wasActive && Platform.isAndroid) {
      final granted = await AndroidBridge.instance.prepareVpn();
      if (!granted) {
        if (context.mounted) {
          context.showToast(
            s.t(
              '已取消授权，保持免 VPN 模式',
              'Authorization cancelled; staying in No-VPN mode',
            ),
            tone: ToastTone.info,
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
        if (context.mounted) {
          context.showToast(
            e is CoreApiException ? e.message : e.toString(),
          );
        }
        return;
      }
      if (!granted) {
        if (context.mounted) {
          context.showToast(
            s.t(
              '已取消授权，保持免权限模式',
              'Authorization cancelled; staying in No-TUN mode',
            ),
            tone: ToastTone.info,
          );
        }
        return;
      }
    }

    // If currently connected on Windows without admin rights, elevate directly via native UAC.
    if (wasActive &&
        Platform.isWindows &&
        !controller.snapshot.diagnostics.isElevatedAdmin) {
      // Snapshot ephemeral room credentials before elevation restarts the core daemon so we can
      // seamlessly reconnect the same temporary room in TUN mode afterwards.
      if (wasTempRoom) {
        try {
          final code = await controller.generateInvite(
            includeSecret: true,
            includeRelays: true,
          );
          tempRecoveryPayload = await controller.parseInvite(code);
        } catch (e) {
          if (context.mounted) {
            context.showToast(
              s.t(
                '无法备份当前临时房间信息，已取消提权以避免断线：$e',
                'Could not snapshot temporary room before elevation: $e',
              ),
              tone: ToastTone.error,
            );
          }
          return;
        }
      }

      final elevated = await controller.elevateCoreInPlaceWindows();
      if (!elevated) {
        // Core may have been restarted in standard mode after UAC cancel; transparently restore
        // BOTH temporary and saved previously running No-TUN sessions so cancelling UAC never drops any room.
        var failedRestoreCount = 0;
        if (wasActive && !controller.snapshot.session.isActive) {
          var restoredCount = 0;
          if (wasTempRoom &&
              tempRecoveryPayload != null &&
              (tempRecoveryPayload.roomSecret?.isNotEmpty ?? false)) {
            try {
              await controller.startTemporarySession(
                role: prevRole,
                roomName: tempRecoveryPayload.roomName,
                roomSecret: tempRecoveryPayload.roomSecret!,
                mode: 'no_tun',
                peerUris: tempRecoveryPayload.peerUris,
                hostVirtualIp: tempRecoveryPayload.hostVirtualIp,
                broadcastRelay: tempRecoveryPayload.broadcastRelay,
                broadcastPorts: tempRecoveryPayload.broadcastPorts,
                civ6Addon: wasCiv6ForThisRoom,
                gamePresets: tempRecoveryPayload.gamePresets,
                label: tempRecoveryPayload.label,
                usePublicRelays: tempRecoveryPayload.usePublicRelays,
                customPortForwards: tempRecoveryPayload.customPortForwards,
              );
              restoredCount++;
            } catch (_) {
              failedRestoreCount++;
            }
          }
          for (final rid in prevRunningSavedRoomIds) {
            try {
              await controller.startActiveRoom(
                roomId: rid,
                concurrent: restoredCount > 0,
              );
              restoredCount++;
            } catch (_) {
              failedRestoreCount++;
            }
          }
        }
        if (context.mounted) {
          context.showToast(
            failedRestoreCount > 0
                ? s.t(
                    '已取消授权，但有 $failedRestoreCount 个原房间未能自动恢复，请手动重连',
                    'Authorization cancelled; $failedRestoreCount previous room(s) failed to restore',
                  )
                : s.t(
                    '已取消授权，保持免权限模式',
                    'Authorization cancelled; staying in No-TUN mode',
                  ),
            tone: failedRestoreCount > 0 ? ToastTone.warning : ToastTone.info,
          );
        }
        return;
      }
      elevatedNow = true;
    }

    var restarted = false;
    var failedRestarts = 0;
    if (wasActive && elevatedNow) {
      // Elevating core restarted the daemon (which cleanly stopped the old session).
      // ONLY switch the explicitly targeted room to TUN — keep all sibling concurrent saved rooms
      // in their original configured mode instead of silently mutating their profiles!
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
          broadcastRelay: tempRecoveryPayload.broadcastRelay,
          broadcastPorts: tempRecoveryPayload.broadcastPorts,
          civ6Addon: wasCiv6ForThisRoom,
          gamePresets: tempRecoveryPayload.gamePresets,
          label: tempRecoveryPayload.label,
          usePublicRelays: tempRecoveryPayload.usePublicRelays,
          customPortForwards: tempRecoveryPayload.customPortForwards,
        );
        restarted = true;
      }
      if (prevRunningSavedRoomIds.isNotEmpty) {
        var startedCount = restarted ? 1 : 0;
        for (final rid in prevRunningSavedRoomIds) {
          try {
            if (targetSavedRoomId != null && rid == targetSavedRoomId) {
              RoomProfile? room;
              for (final r in controller.snapshot.rooms) {
                if (r.id == rid) {
                  room = r;
                  break;
                }
              }
              if (room != null && room.mode != 'tun') {
                await controller.saveRoom(
                  id: room.id,
                  label: room.label,
                  role: room.role,
                  mode: 'tun',
                  roomName: room.roomName,
                  roomSecret: room.roomSecret,
                  peerUris: room.peerUris,
                  usePublicRelays: room.usePublicRelays,
                  civ6Addon: room.civ6Addon,
                  broadcastRelay: room.broadcastRelay,
                  broadcastPorts: room.broadcastPorts,
                  gamePresets: room.gamePresets,
                  hostVirtualIp: room.hostVirtualIp,
                  localVirtualIp: room.localVirtualIp,
                  proxyNetworks: room.proxyNetworks,
                  acceptRoutes: room.acceptRoutes,
                  allowWolRelay: room.allowWolRelay,
                  wolWhitelistOnly: room.wolWhitelistOnly,
                  wolDevices: room.wolDevices,
                );
              }
            }
            await controller.startActiveRoom(
              roomId: rid,
              concurrent: startedCount > 0,
            );
            startedCount++;
            restarted = true;
          } catch (_) {
            failedRestarts++;
          }
        }
      } else if (!wasTempRoom) {
        if (targetSavedRoomId == null) {
          if (context.mounted) {
            context.showToast(
              s.t(
                '无法确定要重连的目标房间，请手动重连',
                'Could not determine the target room — please reconnect manually',
              ),
              tone: ToastTone.warning,
            );
          }
          return;
        }
        await controller.switchNetworkMode(
          'tun',
          sessionId: targetSid.isNotEmpty ? targetSid : null,
        );
        await controller.startActiveRoom(roomId: targetSavedRoomId);
        restarted = true;
      }
    } else {
      restarted = await controller.switchNetworkMode(
        'tun',
        sessionId: wasActive && targetSid.isNotEmpty ? targetSid : null,
      );
    }
    if (context.mounted) {
      context.showToast(
        failedRestarts > 0
            ? s.t(
                '已开启 TUN，但有 $failedRestarts 个房间未能自动重连，请手动启动',
                'TUN enabled, but $failedRestarts room(s) could not auto-reconnect',
              )
            : (restarted
                ? s.t('已开启 TUN 并自动重连', 'TUN enabled & reconnected')
                : s.t('已选 TUN 模式，开房时请求授权', 'TUN selected (authorizes on start)')),
        tone: failedRestarts > 0 ? ToastTone.warning : ToastTone.auto,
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
            'Linux TUN 模式需要为 easytier-core 授予一次 CAP_NET_ADMIN 能力，仅需输入一次系统密码；也可改用「免权限模式」直接连接。',
            'Linux TUN mode needs one-time CAP_NET_ADMIN capability on easytier-core via pkexec; you can also use No-TUN mode.',
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, 'cancel'),
          child: Text(s.t('取消', 'Cancel')),
        ),
        OutlinedButton.icon(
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
    } catch (e) {
      if (context.mounted) {
        context.showToast(e.toString());
      }
      return null;
    }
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
      if (e is CoreApiException && context.mounted) {
        context.showToast(e.message, tone: ToastTone.warning);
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
      final cmd = 'sudo setcap cap_net_admin+eip $easytierPath';
      final fallback = await _showNoTunFallbackDialog(
        context,
        controller,
        body: s.t(
          '未能获得 Linux TUN 权限（授权失败或已取消）。\n\n可改用「免权限模式」直接连接（仅支持端口映射的联机方式），或稍后手动在终端执行：\n$cmd',
          'Could not obtain Linux TUN permission (failed or cancelled).\n\nSwitch to No-TUN mode to connect via port forwarding, or run:\n$cmd',
        ),
      );
      if (fallback) {
        try {
          if (downgradeRoomOnFallback) {
            await controller.downgradeRoomToNoTun(roomId: roomId);
          } else {
            await controller.updateSettings(
              controller.settings.copyWith(preferredMode: 'no_tun'),
            );
          }
        } catch (e) {
          if (context.mounted) {
            context.showToast(e.toString());
          }
          return null;
        }
        if (context.mounted) {
          context.showToast(
            s.t('已切换为免权限模式并继续连接', 'Switched to No-TUN mode'),
          );
        }
        return 'no_tun';
      }
    }
    return null;
  }
  return null;
}

/// Shows the shared fallback prompt when TUN authorization is unavailable or denied.
Future<bool> _showNoTunFallbackDialog(
  BuildContext context,
  AppController controller, {
  required String body,
}) async {
  final s = controller.strings;
  final isAndroid = Platform.isAndroid;
  final choice = await showMd3Dialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: Icon(
        isAndroid
            ? Icons.vpn_lock_outlined
            : Icons.admin_panel_settings_outlined,
      ),
      title: Text(
        isAndroid
            ? s.t('未授予 VPN 权限', 'VPN Permission Needed')
            : s.t('无法开启 TUN 模式', 'Unable to Enable TUN'),
      ),
      content: SizedBox(
        width: responsiveDialogWidth(ctx, 480),
        child: Text(body),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(s.t('取消', 'Cancel')),
        ),
        FilledButton.icon(
          onPressed: () => Navigator.pop(ctx, true),
          icon: const Icon(Icons.swap_horiz_rounded, size: 18),
          label: Text(
            isAndroid
                ? s.t('用免 VPN 模式继续', 'Continue in No-VPN')
                : s.t('用免权限模式继续', 'Continue in No-TUN'),
          ),
        ),
      ],
    ),
  );
  return choice == true;
}

class _PreElevationSessionBackup {
  final List<String> savedRoomIds;
  final List<({String role, String mode, bool civ6, InvitePayload payload})>
      tempSessions;
  final int failedSnapshotCount;

  const _PreElevationSessionBackup({
    required this.savedRoomIds,
    required this.tempSessions,
    this.failedSnapshotCount = 0,
  });

  bool get isEmpty => savedRoomIds.isEmpty && tempSessions.isEmpty;
}

Future<_PreElevationSessionBackup> _snapshotRunningSessionsForElevation(
  AppController controller,
) async {
  final snap = controller.snapshot;
  final savedIds = <String>[];
  final temps =
      <({String role, String mode, bool civ6, InvitePayload payload})>[];
  var failedSnapshotCount = 0;
  final entries = snap.sessions.where((e) => e.session.isActive).toList();
  final origFocus = snap.focusedSessionId;
  try {
    for (final e in entries) {
      final rid = e.roomId;
      if (rid != null && rid.isNotEmpty) {
        if (!savedIds.contains(rid)) savedIds.add(rid);
      } else if (e.isEphemeral) {
        try {
          if (e.sessionId.isNotEmpty &&
              controller.snapshot.focusedSessionId != e.sessionId) {
            await controller.focusSession(e.sessionId);
          }
          final code = await controller.generateInvite(
            includeSecret: true,
            includeRelays: true,
          );
          final payload = await controller.parseInvite(code);
          if (payload.roomSecret?.isNotEmpty ?? false) {
            final isCiv6Owner = snap.civ6.enabled &&
                (snap.civ6.ownerSessionId == null ||
                    snap.civ6.ownerSessionId == e.sessionId);
            temps.add((
              role: e.session.role,
              mode: e.session.mode,
              civ6: isCiv6Owner,
              payload: payload,
            ));
          } else {
            failedSnapshotCount++;
          }
        } catch (_) {
          failedSnapshotCount++;
        }
      }
    }
  } finally {
    if (origFocus != null &&
        origFocus.isNotEmpty &&
        controller.snapshot.focusedSessionId != origFocus) {
      try {
        await controller.focusSession(origFocus);
      } catch (_) {}
    }
  }
  return _PreElevationSessionBackup(
    savedRoomIds: savedIds,
    tempSessions: temps,
    failedSnapshotCount: failedSnapshotCount,
  );
}

Future<int> _restoreRunningSessionsAfterElevation(
  AppController controller,
  _PreElevationSessionBackup backup, {
  String? skipSavedRoomId,
}) async {
  var startedCount = 0;
  var failedCount = 0;
  for (final t in backup.tempSessions) {
    try {
      await controller.startTemporarySession(
        role: t.role,
        roomName: t.payload.roomName,
        roomSecret: t.payload.roomSecret!,
        mode: t.mode == 'tun' ? 'tun' : 'no_tun',
        peerUris: t.payload.peerUris,
        hostVirtualIp: t.payload.hostVirtualIp,
        broadcastRelay: t.payload.broadcastRelay,
        broadcastPorts: t.payload.broadcastPorts,
        civ6Addon: t.civ6,
        gamePresets: t.payload.gamePresets,
        label: t.payload.label,
        usePublicRelays: t.payload.usePublicRelays,
        customPortForwards: t.payload.customPortForwards,
        concurrent: startedCount > 0,
      );
      startedCount++;
    } catch (_) {
      failedCount++;
    }
  }
  for (final rid in backup.savedRoomIds) {
    if (skipSavedRoomId != null && rid == skipSavedRoomId) continue;
    try {
      await controller.startActiveRoom(
        roomId: rid,
        concurrent: startedCount > 0,
      );
      startedCount++;
    } catch (_) {
      failedCount++;
    }
  }
  return failedCount;
}

/// Requests Windows in-place UAC elevation for a desired mode (`tun` / `no_tun`) without mutating
/// any saved room. Returns the resolved mode (`'tun'` or `'no_tun'`) to start with, or `null` if cancelled.
Future<String?> resolveElevatedModeForTemporarySession(
  BuildContext context,
  AppController controller, {
  required String desiredMode,
  bool preserveRunningSessions = false,
}) async {
  if (desiredMode != 'tun') {
    return desiredMode;
  }
  final s = controller.strings;
  if (Platform.isAndroid) {
    final granted = await AndroidBridge.instance.prepareVpn();
    if (granted) return 'tun';
    if (!context.mounted) return null;
    final fallbackNoTun = await _showNoTunFallbackDialog(
      context,
      controller,
      body: s.t(
        '虚拟局域网 (TUN) 需要 Android VPN 授权，仅路由虚拟网段；也可改用免 VPN 模式。',
        'TUN mode needs Android VPN consent (only virtual LAN traffic is routed). You can also join in No-VPN mode.',
      ),
    );
    if (fallbackNoTun) {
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

  final backup = await _snapshotRunningSessionsForElevation(controller);
  if (preserveRunningSessions && backup.failedSnapshotCount > 0) {
    if (context.mounted) {
      context.showToast(
        s.t(
          '无法备份 ${backup.failedSnapshotCount} 个在线临时房间，已取消提权以避免断线',
          'Could not snapshot ${backup.failedSnapshotCount} temporary room(s); elevation cancelled',
        ),
        tone: ToastTone.error,
      );
    }
    return null;
  }
  var elevated = false;
  try {
    elevated = await controller.elevateCoreInPlaceWindows();
  } catch (_) {
    elevated = false;
  }
  if (elevated) {
    if (preserveRunningSessions && !backup.isEmpty) {
      if (!context.mounted) return null;
      final failed = await _restoreRunningSessionsAfterElevation(
        controller,
        backup,
      );
      if (failed > 0 && context.mounted) {
        context.showToast(
          s.t(
            '提权成功，但有 $failed 个原在线房间未能自动恢复，请手动重连',
            'Elevated, but $failed previous room(s) failed to restore',
          ),
          tone: ToastTone.warning,
        );
      }
    }
    return 'tun';
  }
  if (!backup.isEmpty && !controller.snapshot.session.isActive) {
    if (!context.mounted) return null;
    final failed = await _restoreRunningSessionsAfterElevation(controller, backup);
    if (failed > 0 && context.mounted) {
      context.showToast(
        s.t(
          '已取消提权，但有 $failed 个原在线房间未能自动恢复，请手动重连',
          'Elevation cancelled, but $failed previous room(s) failed to restore',
        ),
        tone: ToastTone.warning,
      );
    }
  }
  if (!context.mounted) return null;

  final fallbackNoTun = await _showNoTunFallbackDialog(
    context,
    controller,
    body: s.t(
      '未获取到管理员权限。可改用「免权限模式」直接连接。',
      'Administrator access was unavailable or cancelled. You can connect in No-TUN mode without admin rights.',
    ),
  );
  if (fallbackNoTun) {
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
  bool preserveRunningSessions = false,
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
    final fallbackNoTun = await _showNoTunFallbackDialog(
      context,
      controller,
      body: s.t(
        '虚拟局域网 (TUN) 需要 Android VPN 授权，仅路由虚拟网段；也可改用免 VPN 模式。',
        'TUN mode needs Android VPN consent (only virtual LAN traffic is routed). You can also connect in No-TUN mode.',
      ),
    );
    if (fallbackNoTun) {
      try {
        await controller.downgradeRoomToNoTun(roomId: roomId);
        if (context.mounted) {
          context.showToast(
            s.t('已切换为免 VPN 模式并继续连接', 'Switched to No-VPN mode'),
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

  final backup = await _snapshotRunningSessionsForElevation(controller);
  if (preserveRunningSessions && backup.failedSnapshotCount > 0) {
    if (context.mounted) {
      context.showToast(
        s.t(
          '无法备份 ${backup.failedSnapshotCount} 个在线临时房间，已取消提权以避免断线',
          'Could not snapshot ${backup.failedSnapshotCount} temporary room(s); elevation cancelled',
        ),
        tone: ToastTone.error,
      );
    }
    return false;
  }
  var elevated = false;
  try {
    elevated = await controller.elevateCoreInPlaceWindows();
  } catch (_) {
    elevated = false;
  }
  if (elevated) {
    if (preserveRunningSessions && !backup.isEmpty) {
      if (!context.mounted) return false;
      final failed = await _restoreRunningSessionsAfterElevation(
        controller,
        backup,
        skipSavedRoomId: roomId,
      );
      if (failed > 0 && context.mounted) {
        context.showToast(
          s.t(
            '提权成功，但有 $failed 个原在线房间未能自动恢复，请手动重连',
            'Elevated, but $failed previous room(s) failed to restore',
          ),
          tone: ToastTone.warning,
        );
      }
    }
    return true;
  }
  if (!backup.isEmpty && !controller.snapshot.session.isActive) {
    if (!context.mounted) return false;
    final failed = await _restoreRunningSessionsAfterElevation(controller, backup);
    if (failed > 0 && context.mounted) {
      context.showToast(
        s.t(
          '已取消提权，但有 $failed 个原在线房间未能自动恢复，请手动重连',
          'Elevation cancelled, but $failed previous room(s) failed to restore',
        ),
        tone: ToastTone.warning,
      );
    }
  }
  if (!context.mounted) return false;

  // Seamless fallback for non-admin accounts or cancelled UAC: offer 1-click No-TUN join.
  final fallbackNoTun = await _showNoTunFallbackDialog(
    context,
    controller,
    body: s.t(
      '未获取到管理员权限。可改用「免权限模式」直接连接。',
      'Administrator access was unavailable or cancelled. You can connect in No-TUN mode without admin rights.',
    ),
  );

  if (fallbackNoTun) {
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
