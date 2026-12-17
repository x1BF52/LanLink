import 'dart:io';
import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import 'common_card.dart';
import 'md3_motion.dart';
import 'tun_helper.dart';

part 'room_dialogs/room_editor_dialog.dart';
part 'room_dialogs/invite_dialogs.dart';

final RegExp kInviteCodePattern = RegExp(r'lanlink://v1/[A-Za-z0-9_-]+');

/// Extracts the first `lanlink://v1/...` invite link from arbitrary text (e.g. a chat message).
String? extractInviteCode(String? raw) {
  if (raw == null || raw.isEmpty) return null;
  return kInviteCodePattern.firstMatch(raw)?.group(0);
}

/// Wraps a raw `lanlink://v1/...` code in a warm, chat-friendly WeChat/QQ invitation message
/// that friends can copy whole-message and LanLink auto-extracts cleanly.
String buildFriendlyInviteMessage(
  String code, {
  required bool isZh,
  String? roomLabel,
}) {
  final cleanLabel = roomLabel?.trim() ?? '';
  if (isZh) {
    final header = cleanLabel.isNotEmpty
        ? '来「$cleanLabel」一起联机啦！复制整条消息打开 LanLink 即可自动进房：'
        : '来一起联机啦！复制整条消息打开 LanLink 即可自动进房：';
    return '$header\n$code';
  }
  final header = cleanLabel.isNotEmpty
      ? 'Join "$cleanLabel" on LanLink! Copy this message and open LanLink to connect:'
      : 'Join my LanLink LAN room! Copy this message and open LanLink to connect:';
  return '$header\n$code';
}

/// Resolves the friendly room label for invite messages (respecting temporary rooms).
String? resolveInviteRoomLabel(
  AppController controller, {
  String? roomId,
}) {
  final snap = controller.snapshot;
  final s = controller.strings;
  if (roomId != null) {
    for (final r in snap.rooms) {
      if (r.id == roomId) return r.label;
    }
  }
  if (snap.isRunningTemporaryRoom) {
    return s.t(
      '临时房间 · ${snap.session.roomName}',
      'Temp Room · ${snap.session.roomName}',
    );
  }
  return snap.runningSavedRoom?.label ?? controller.activeRoom?.label;
}

/// Auto-numbers newly created rooms like desktop folders (`新建房间`, `新建房间 2`, ...).
String nextDefaultRoomLabel(
  List<RoomProfile> existingRooms, {
  required bool isZh,
}) {
  final base = isZh ? '新建房间' : 'New LAN Room';
  final labels = existingRooms.map((r) => r.label.trim()).toSet();
  if (!labels.contains(base)) return base;
  var n = 2;
  while (labels.contains('$base $n')) {
    n++;
  }
  return '$base $n';
}

/// 1-click generate & copy a friendly WeChat/QQ invitation message without modal friction.
Future<void> copyFriendlyInviteMessage(
  BuildContext context,
  AppController controller, {
  String? roomId,
}) async {
  final s = controller.strings;
  // Pin the target roomId and label BEFORE awaiting core RPC so a background focus switch
  // cannot attach room B's label to room A's invite (or vice versa).
  final snap = controller.snapshot;
  final pinnedRoomId = (roomId != null && roomId.isNotEmpty)
      ? roomId
      : (snap.session.isActive
          ? ((snap.session.roomId != null && snap.session.roomId!.isNotEmpty)
              ? snap.session.roomId
              : null)
          : snap.activeRoom?.id);
  final pinnedLabel = resolveInviteRoomLabel(controller, roomId: pinnedRoomId);
  try {
    final code = await controller.generateInvite(
      includeSecret: true,
      includeRelays: true,
      roomId: pinnedRoomId,
    );
    final msg = buildFriendlyInviteMessage(
      code,
      isZh: s.isZh,
      roomLabel: pinnedLabel,
    );
    await Clipboard.setData(ClipboardData(text: msg));
    controller.markInviteCopied(code);
    if (context.mounted) {
      context.showToast(
        s.t(
          '已复制邀请口令，发给好友即可自动进房',
          'Invite link copied — send it to friends',
        ),
      );
    }
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
  }
}

/// Smart 1-click "Join a Friend": auto-reads clipboard first; if a friend's invite link is already
/// copied, opens the direct preview-and-connect dialog immediately; otherwise opens paste modal.
Future<void> joinFriendOneClick(
  BuildContext context,
  AppController controller,
) async {
  try {
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    final extracted = extractInviteCode(clip?.text);
    if (extracted != null && !controller.isSelfCopiedInvite(extracted)) {
      final payload = await controller.parseInvite(extracted);
      if (context.mounted) {
        await showClipboardInvitePromptDialog(context, controller, payload);
        return;
      }
    }
  } catch (_) {
    // Fall back to standard paste dialog.
  }
  if (context.mounted) {
    await showImportInviteDialog(context, controller);
  }
}

final Random _secureRandom = Random.secure();

/// Unambiguous Base31 alphabet (omits `0/1/i/l/o`), matching Rust `SAFE_ROOM_ALPHABET`.
String _randomRoomToken(int len) {
  const chars = 'abcdefghjkmnpqrstuvwxyz23456789';
  return List.generate(len, (_) => chars[_secureRandom.nextInt(chars.length)])
      .join();
}

String _randomRoomName() => 'lan-${_randomRoomToken(6)}';

String _randomRoomSecret() =>
    '${_randomRoomToken(4)}-${_randomRoomToken(4)}-${_randomRoomToken(4)}';

String _presetDisplayName(AppController c, String id) {
  for (final p in c.presets) {
    if (p.id == id) return c.strings.isZh ? p.nameZh : p.nameEn;
  }
  return id;
}

/// Rounded, evenly padded dialog switch row that prevents labels from ever touching card/hover borders.
Widget _buildDialogSwitchRow(
  BuildContext context, {
  required bool value,
  required ValueChanged<bool>? onChanged,
  required String title,
  String? subtitle,
  Widget? extraContent,
}) {
  final cs = Theme.of(context).colorScheme;
  final tt = Theme.of(context).textTheme;
  return Container(
    decoration: BoxDecoration(
      color: cs.surfaceContainerLow,
      borderRadius: BorderRadius.circular(12),
      border: Border.all(
        color: cs.outlineVariant.withValues(alpha: 0.55),
      ),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Material(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(12),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onChanged == null ? null : () => onChanged(!value),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
              child: Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          title,
                          style: tt.titleSmall?.copyWith(
                            fontSize: 14.5,
                            fontWeight: FontWeight.w700,
                            color: cs.onSurface,
                          ),
                        ),
                        if (subtitle != null && subtitle.isNotEmpty) ...[
                          const SizedBox(height: 3),
                          Text(
                            subtitle,
                            style: tt.bodySmall?.copyWith(
                              fontSize: 12.5,
                              height: 1.4,
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                  const SizedBox(width: 12),
                  Switch(
                    value: value,
                    onChanged: onChanged,
                  ),
                ],
              ),
            ),
          ),
        ),
        if (extraContent != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 0, 14, 14),
            child: extraContent,
          ),
      ],
    ),
  );
}
