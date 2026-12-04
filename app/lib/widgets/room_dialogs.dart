import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../utils/ui_helpers.dart';
import 'common_card.dart';
import 'md3_motion.dart';
import 'tun_helper.dart';

final RegExp kInviteCodePattern = RegExp(r'lanlink://v1/[A-Za-z0-9_-]+');

/// Extracts the first `lanlink://v1/...` invite link from arbitrary text (e.g. a chat message).
String? extractInviteCode(String? raw) {
  if (raw == null || raw.isEmpty) return null;
  return kInviteCodePattern.firstMatch(raw)?.group(0);
}

String _randomHex(int len) {
  final rng = Random.secure();
  const chars = '0123456789abcdef';
  return List.generate(len, (_) => chars[rng.nextInt(chars.length)]).join();
}

String _presetDisplayName(AppController c, String id) {
  for (final p in c.presets) {
    if (p.id == id) return c.strings.isZh ? p.nameZh : p.nameEn;
  }
  return id;
}

/// Clean modal dialog for creating or editing a RoomProfile (no Civ6 clutter!).
Future<void> showRoomEditorDialog(
  BuildContext context,
  AppController controller, {
  RoomProfile? existing,
}) async {
  final s = controller.strings;
  final isEdit = existing != null;

  final labelCtrl = TextEditingController(
    text: existing?.label ?? s.t('新的开黑房间', 'New LAN Room'),
  );
  final roomNameCtrl = TextEditingController(
    text: existing?.roomName ?? 'lan-${_randomHex(6)}',
  );
  final secretCtrl = TextEditingController(
    text: existing?.roomSecret ?? '${_randomHex(4)}-${_randomHex(4)}',
  );
  final extraPeerCtrl = TextEditingController();

  var role = existing?.role ?? 'host';
  var mode = existing?.mode ??
      (controller.snapshot.diagnostics.isElevatedAdmin ? 'tun' : 'no_tun');
  var usePublicRelays = existing?.usePublicRelays ?? true;
  var obscure = false;
  final selectedCustomPeers = <String>{
    ...(existing?.peerUris ?? const <String>[]),
  };

  try {
    final saved = await showMd3Dialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setState) {
          final customRelays =
              controller.snapshot.relays.where((r) => !r.isPublic).toList();
          return AlertDialog(
            icon: Icon(isEdit ? Icons.edit_outlined : Icons.add_box_outlined),
            title: Text(
              isEdit
                  ? s.t('编辑房间', 'Edit Room')
                  : s.t('新建自定义房间', 'New Custom Room'),
            ),
            content: SizedBox(
              width: 480,
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    TextField(
                      controller: labelCtrl,
                      decoration: InputDecoration(
                        labelText: s.t('房间备注名', 'Room Label'),
                        hintText: s.t('例如：周末开黑 / 我的世界', 'e.g. Weekend LAN'),
                        prefixIcon: const Icon(Icons.label_outline_rounded),
                      ),
                    ),
                    const SizedBox(height: 14),
                    Row(
                      children: [
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                s.t('身份', 'Role'),
                                style: Theme.of(ctx).textTheme.labelMedium,
                              ),
                              const SizedBox(height: 6),
                              SegmentedButton<String>(
                                showSelectedIcon: false,
                                segments: [
                                  ButtonSegment(
                                    value: 'host',
                                    label: Text(s.t('房主', 'Host')),
                                  ),
                                  ButtonSegment(
                                    value: 'client',
                                    label: Text(s.t('加入者', 'Client')),
                                  ),
                                ],
                                selected: {role},
                                onSelectionChanged: (v) =>
                                    setState(() => role = v.first),
                              ),
                            ],
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                s.t('联机模式', 'Mode'),
                                style: Theme.of(ctx).textTheme.labelMedium,
                              ),
                              const SizedBox(height: 6),
                              SegmentedButton<String>(
                                showSelectedIcon: false,
                                segments: [
                                  ButtonSegment(
                                    value: 'no_tun',
                                    label: Text(s.t('免权限', 'No-TUN')),
                                  ),
                                  ButtonSegment(
                                    value: 'tun',
                                    label: Text(s.t('虚拟网卡', 'TUN')),
                                  ),
                                ],
                                selected: {mode},
                                onSelectionChanged: (v) =>
                                    setState(() => mode = v.first),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 14),
                    Row(
                      children: [
                        Expanded(
                          child: TextField(
                            controller: roomNameCtrl,
                            decoration: InputDecoration(
                              labelText: s.t('房间号 (双方一致)', 'Room Name'),
                              prefixIcon: const Icon(Icons.tag_rounded),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        IconButton.filledTonal(
                          tooltip: s.t('随机生成房间号与密码', 'Randomize'),
                          onPressed: () {
                            roomNameCtrl.text = 'lan-${_randomHex(6)}';
                            secretCtrl.text =
                                '${_randomHex(4)}-${_randomHex(4)}';
                          },
                          icon: const Icon(Icons.casino_outlined),
                        ),
                      ],
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      controller: secretCtrl,
                      obscureText: obscure,
                      decoration: InputDecoration(
                        labelText: s.t('加密口令 (双方一致)', 'Room Secret'),
                        prefixIcon: const Icon(Icons.lock_outline_rounded),
                        suffixIcon: IconButton(
                          onPressed: () => setState(() => obscure = !obscure),
                          icon: Icon(
                            obscure
                                ? Icons.visibility_outlined
                                : Icons.visibility_off_outlined,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),
                    SwitchListTile(
                      contentPadding: EdgeInsets.zero,
                      value: usePublicRelays,
                      onChanged: (v) => setState(() => usePublicRelays = v),
                      title: Text(
                        s.t('自动使用已启用的社区公共节点', 'Use enabled public nodes'),
                      ),
                      subtitle: Text(
                        s.t(
                          '推荐开启，自动并联低延迟可用节点协助打洞或中继',
                          'Recommended; connects to fastest enabled public nodes',
                        ),
                      ),
                    ),
                    if (customRelays.isNotEmpty) ...[
                      const SizedBox(height: 6),
                      Text(
                        s.t('附加指定节点（可选）', 'Extra Custom Nodes'),
                        style: Theme.of(ctx).textTheme.labelMedium,
                      ),
                      const SizedBox(height: 6),
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: customRelays.map((node) {
                          final on = selectedCustomPeers.contains(node.uri);
                          return FilterChip(
                            selected: on,
                            label: Text(node.name),
                            onSelected: (v) {
                              setState(() {
                                if (v) {
                                  selectedCustomPeers.add(node.uri);
                                } else {
                                  selectedCustomPeers.remove(node.uri);
                                }
                              });
                            },
                          );
                        }).toList(),
                      ),
                    ],
                    const SizedBox(height: 10),
                    TextField(
                      controller: extraPeerCtrl,
                      decoration: InputDecoration(
                        labelText: s.t('临时节点地址（可选）', 'Ad-hoc Node URI'),
                        hintText: 'tcp://example.com:11010',
                        prefixIcon: const Icon(Icons.dns_outlined),
                      ),
                    ),
                  ],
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
                child: Text(s.t('保存房间', 'Save')),
              ),
            ],
          );
        },
      ),
    );

    if (saved == true) {
      final peers = <String>[
        ...selectedCustomPeers,
        if (extraPeerCtrl.text.trim().isNotEmpty) extraPeerCtrl.text.trim(),
      ];
      try {
        await controller.saveRoom(
          id: existing?.id,
          label: labelCtrl.text.trim(),
          role: role,
          mode: mode,
          roomName: roomNameCtrl.text.trim(),
          roomSecret: secretCtrl.text.trim(),
          peerUris: peers,
          usePublicRelays: usePublicRelays,
          civ6Addon: existing?.civ6Addon ?? false,
          hostVirtualIp: existing?.hostVirtualIp,
        );
        if (context.mounted) {
          context.showToast(
            isEdit
                ? s.t('房间配置已更新', 'Room updated')
                : s.t('已创建新房间', 'Room created'),
          );
        }
      } catch (e) {
        if (context.mounted) context.showToast(e.toString());
      }
    }
  } finally {
    labelCtrl.dispose();
    roomNameCtrl.dispose();
    secretCtrl.dispose();
    extraPeerCtrl.dispose();
  }
}

/// Lightweight saved-room switcher modal (replaces the awkward standalone Rooms page).
Future<void> showSavedRoomsDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  await showDialog<void>(
    context: context,
    builder: (ctx) => ListenableBuilder(
      listenable: controller,
      builder: (ctx, _) {
        final cs = Theme.of(ctx).colorScheme;
        final tt = Theme.of(ctx).textTheme;
        final rooms = controller.snapshot.rooms;
        final activeId = controller.activeRoom?.id;
        final isConnected = controller.snapshot.session.isConnected;

        return AlertDialog(
          icon: const Icon(Icons.meeting_room_outlined),
          title: Text(s.t('常用房间列表', 'Saved Rooms')),
          content: SizedBox(
            width: 480,
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      FilledButton.tonalIcon(
                        onPressed: () async {
                          try {
                            await controller.createQuickRoom();
                          } catch (e) {
                            if (ctx.mounted) ctx.showToast(e.toString());
                          }
                        },
                        icon: const Icon(Icons.auto_awesome_rounded, size: 16),
                        label: Text(s.t('新建随机房', 'Quick Room')),
                      ),
                      const SizedBox(width: 8),
                      OutlinedButton.icon(
                        onPressed: () {
                          Navigator.pop(ctx);
                          showRoomEditorDialog(context, controller);
                        },
                        icon: const Icon(Icons.add_rounded, size: 16),
                        label: Text(s.t('自定义房间', 'Custom')),
                      ),
                    ],
                  ),
                  const SizedBox(height: 12),
                  for (final r in rooms) ...[
                    CommonCard(
                      selected: r.id == activeId,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 10,
                      ),
                      onTap: () => controller.selectRoom(r.id),
                      child: Row(
                        children: [
                          Icon(
                            r.id == activeId
                                ? Icons.radio_button_checked_rounded
                                : Icons.radio_button_unchecked_rounded,
                            size: 18,
                            color: r.id == activeId
                                ? cs.primary
                                : cs.onSurfaceVariant,
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Row(
                                  children: [
                                    Flexible(
                                      child: Text(
                                        r.label,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: tt.titleSmall?.copyWith(
                                          fontWeight: FontWeight.w700,
                                        ),
                                      ),
                                    ),
                                    if (r.id == activeId && isConnected) ...[
                                      const SizedBox(width: 6),
                                      TonalBadge(
                                        label: s.t('运行中', 'Live'),
                                        backgroundColor: cs.primaryContainer,
                                        foregroundColor: cs.onPrimaryContainer,
                                      ),
                                    ],
                                  ],
                                ),
                                const SizedBox(height: 2),
                                Text(
                                  '${r.roomName} · ${r.role == 'host' ? s.t('房主', 'Host') : s.t('加入者', 'Client')} · ${r.mode == 'tun' ? 'TUN' : s.t('免权限', 'No-TUN')}',
                                  style: tt.bodySmall?.copyWith(
                                    color: cs.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          IconButton(
                            tooltip: s.t('编辑', 'Edit'),
                            onPressed: () {
                              Navigator.pop(ctx);
                              showRoomEditorDialog(
                                context,
                                controller,
                                existing: r,
                              );
                            },
                            icon: const Icon(Icons.edit_outlined, size: 18),
                          ),
                          IconButton(
                            tooltip: s.t('删除', 'Delete'),
                            onPressed: rooms.length <= 1
                                ? null
                                : () => controller.deleteRoom(r.id),
                            icon: const Icon(
                              Icons.delete_outline_rounded,
                              size: 18,
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 8),
                  ],
                ],
              ),
            ),
          ),
          actions: [
            FilledButton.tonal(
              onPressed: () => Navigator.pop(ctx),
              child: Text(s.t('完成', 'Done')),
            ),
          ],
        );
      },
    ),
  );
}

Widget _buildInvitePreviewCard(
  BuildContext ctx,
  AppController controller,
  InvitePayload payload,
) {
  final s = controller.strings;
  final cs = Theme.of(ctx).colorScheme;
  final tt = Theme.of(ctx).textTheme;

  return Container(
    width: double.infinity,
    padding: const EdgeInsets.all(14),
    decoration: BoxDecoration(
      color: cs.secondaryContainer.withValues(alpha: 0.72),
      borderRadius: BorderRadius.circular(14),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          s.t('房间号：${payload.roomName}', 'Room: ${payload.roomName}'),
          style: tt.titleSmall?.copyWith(
            fontWeight: FontWeight.w700,
            color: cs.onSecondaryContainer,
          ),
        ),
        const SizedBox(height: 8),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            TonalBadge(
              icon: payload.recommendedMode == 'tun'
                  ? Icons.router_outlined
                  : Icons.swap_horiz_rounded,
              backgroundColor: cs.primaryContainer,
              foregroundColor: cs.onPrimaryContainer,
              label: payload.recommendedMode == 'tun'
                  ? 'TUN 虚拟局域网'
                  : s.t('免权限隧道', 'No-TUN'),
            ),
            TonalBadge(
              icon: Icons.dns_outlined,
              label: payload.peerUris.isEmpty
                  ? s.t('自动公共节点', 'Auto Public')
                  : s.t('${payload.peerUris.length} 个同步节点', '${payload.peerUris.length} nodes'),
            ),
            if (payload.broadcastRelay)
              TonalBadge(
                icon: Icons.campaign_outlined,
                label: s.t('含局域网广播', 'LAN Broadcast'),
              ),
            for (final pid in payload.gamePresets)
              TonalBadge(
                icon: Icons.sports_esports_outlined,
                label: _presetDisplayName(controller, pid),
              ),
            if (payload.civ6AddonSuggested)
              TonalBadge(
                icon: Icons.extension_outlined,
                label: s.t('文明 6 插件', 'Civ VI Plugin'),
              ),
          ],
        ),
      ],
    ),
  );
}

/// Shared execution flow after user confirms joining an InvitePayload.
Future<void> _executeImportAction(
  BuildContext context,
  AppController controller,
  InvitePayload payload, {
  required String action,
  required String secretOverride,
}) async {
  final s = controller.strings;
  try {
    final room = await controller.importInviteAsRoom(
      payload,
      secretOverride: secretOverride,
    );
    if (action == 'connect' && context.mounted) {
      final ready = await ensureCoreElevatedForRoom(
        context,
        controller,
        roomId: room.id,
      );
      if (ready) {
        await controller.startActiveRoom(roomId: room.id);
      }
    }
    if (context.mounted) {
      context.showToast(
        action == 'connect'
            ? s.t('已同步房间与游戏配置并正在连接！', 'Room & game settings synced — connecting!')
            : s.t('已保存好友房间到常用列表', 'Friend room saved'),
      );
    }
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
  }
}

/// Auto-prompt dialog shown when LanLink detects a fresh `lanlink://v1/...` link in the clipboard!
Future<void> showClipboardInvitePromptDialog(
  BuildContext context,
  AppController controller,
  InvitePayload payload,
) async {
  final s = controller.strings;
  final needsSecret =
      payload.roomSecret == null || payload.roomSecret!.isEmpty;
  final secretCtrl = TextEditingController();

  try {
    final action = await showMd3Dialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.content_paste_go_rounded),
        title: Text(s.t('检测到剪贴板联机链接', 'Invite Link Detected in Clipboard')),
        content: SizedBox(
          width: 460,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                s.t(
                  '是否立即加入好友房间？将自动同步对方的模式、节点及游戏预设：',
                  'Join this room now? Mode, nodes, and game presets will sync automatically:',
                ),
                style: Theme.of(ctx).textTheme.bodyMedium?.copyWith(
                      color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                    ),
              ),
              const SizedBox(height: 12),
              _buildInvitePreviewCard(ctx, controller, payload),
              if (needsSecret) ...[
                const SizedBox(height: 12),
                TextField(
                  controller: secretCtrl,
                  decoration: InputDecoration(
                    labelText: s.t('请输入好友告知的房间密码', 'Room Password from Host'),
                    prefixIcon: const Icon(Icons.lock_outline_rounded),
                  ),
                ),
              ],
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(s.t('忽略', 'Ignore')),
          ),
          OutlinedButton(
            onPressed: () => Navigator.pop(ctx, 'save'),
            child: Text(s.t('仅保存', 'Save')),
          ),
          FilledButton.icon(
            onPressed: () => Navigator.pop(ctx, 'connect'),
            icon: const Icon(Icons.bolt_rounded, size: 18),
            label: Text(s.t('立即连接', 'Connect Now')),
          ),
        ],
      ),
    );

    if ((action == 'save' || action == 'connect') && context.mounted) {
      await _executeImportAction(
        context,
        controller,
        payload,
        action: action!,
        secretOverride: secretCtrl.text.trim(),
      );
    }
  } finally {
    secretCtrl.dispose();
  }
}

/// Paste-Invite dialog (auto-reads clipboard if it already holds an invite link!).
Future<void> showImportInviteDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  final inputCtrl = TextEditingController();
  final secretCtrl = TextEditingController();
  InvitePayload? parsed;
  String? errorMsg;

  // Pre-fill directly from clipboard if it contains a valid lanlink://v1/... link
  try {
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    final extracted = extractInviteCode(clip?.text);
    if (extracted != null) {
      inputCtrl.text = extracted;
      parsed = await controller.parseInvite(extracted);
    }
  } catch (_) {}

  if (!context.mounted) {
    inputCtrl.dispose();
    secretCtrl.dispose();
    return;
  }

  try {
    final action = await showMd3Dialog<String>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setState) {
          Future<void> tryParse() async {
            final raw = extractInviteCode(inputCtrl.text) ?? inputCtrl.text.trim();
            if (raw.isEmpty) {
              setState(() {
                parsed = null;
                errorMsg = null;
              });
              return;
            }
            try {
              final res = await controller.parseInvite(raw);
              setState(() {
                parsed = res;
                errorMsg = null;
              });
            } catch (e) {
              setState(() {
                parsed = null;
                errorMsg = e.toString();
              });
            }
          }

          final needsSecret = parsed != null &&
              (parsed!.roomSecret == null || parsed!.roomSecret!.isEmpty);

          return AlertDialog(
            icon: const Icon(Icons.content_paste_go_rounded),
            title: Text(s.t('粘贴链接一键加入', 'Join via Invite Link')),
            content: SizedBox(
              width: 460,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  TextField(
                    controller: inputCtrl,
                    maxLines: 3,
                    onChanged: (_) => tryParse(),
                    decoration: InputDecoration(
                      labelText: s.t('联机链接 (lanlink://v1/...)', 'Invite Link'),
                      hintText: 'lanlink://v1/...',
                      errorText: errorMsg,
                      suffixIcon: IconButton(
                        tooltip: s.t('从剪贴板粘贴', 'Paste'),
                        onPressed: () async {
                          final clip =
                              await Clipboard.getData(Clipboard.kTextPlain);
                          final txt = clip?.text?.trim();
                          if (txt != null && txt.isNotEmpty) {
                            inputCtrl.text = extractInviteCode(txt) ?? txt;
                            await tryParse();
                          }
                        },
                        icon: const Icon(Icons.content_paste_rounded, size: 18),
                      ),
                    ),
                  ),
                  if (parsed != null) ...[
                    const SizedBox(height: 14),
                    _buildInvitePreviewCard(ctx, controller, parsed!),
                  ],
                  if (needsSecret) ...[
                    const SizedBox(height: 12),
                    TextField(
                      controller: secretCtrl,
                      decoration: InputDecoration(
                        labelText: s.t('好友口头告知的房间密码', 'Room Password from Host'),
                        prefixIcon: const Icon(Icons.lock_outline_rounded),
                      ),
                    ),
                  ],
                ],
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(ctx),
                child: Text(s.t('取消', 'Cancel')),
              ),
              if (parsed != null) ...[
                OutlinedButton(
                  onPressed: () => Navigator.pop(ctx, 'save'),
                  child: Text(s.t('仅保存', 'Save')),
                ),
                FilledButton.icon(
                  onPressed: () => Navigator.pop(ctx, 'connect'),
                  icon: const Icon(Icons.bolt_rounded, size: 18),
                  label: Text(s.t('立即连接', 'Connect')),
                ),
              ],
            ],
          );
        },
      ),
    );

    if (parsed != null &&
        (action == 'save' || action == 'connect') &&
        context.mounted) {
      await _executeImportAction(
        context,
        controller,
        parsed!,
        action: action!,
        secretOverride: secretCtrl.text.trim(),
      );
    }
  } finally {
    inputCtrl.dispose();
    secretCtrl.dispose();
  }
}

/// Share Invite dialog showing everything packed into the link (mode, presets, broadcast, relays).
Future<void> showShareInviteDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  var includeSecret = true;
  var includeRelays = true;
  String? generated;
  String? errorMsg;

  Future<String?> buildNow() async {
    return controller.generateInvite(
      includeSecret: includeSecret,
      includeRelays: includeRelays,
    );
  }

  try {
    generated = await buildNow();
  } catch (e) {
    errorMsg = e.toString();
  }
  if (!context.mounted) return;

  final activePresets = controller.activeGenericPresets;
  final broadcastOn = controller.snapshot.broadcastRelay.enabled;
  final civ6On = controller.snapshot.civ6.enabled;
  final isTun = controller.isTunEnabled;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) {
        final cs = Theme.of(ctx).colorScheme;
        final tt = Theme.of(ctx).textTheme;

        Future<void> regen() async {
          try {
            final code = await buildNow();
            setState(() {
              generated = code;
              errorMsg = null;
            });
          } catch (e) {
            setState(() => errorMsg = e.toString());
          }
        }

        return AlertDialog(
          icon: const Icon(Icons.share_rounded),
          title: Text(s.t('分享一键联机链接', 'Share Invite Link')),
          content: SizedBox(
            width: 480,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  s.t(
                    '链接会自动打包当前联机配置，好友复制后打开 LanLink 即可弹窗一键对齐加入：',
                    'Friends just copy this link — LanLink auto-detects it and syncs your setup in one click:',
                  ),
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                ),
                const SizedBox(height: 10),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    TonalBadge(
                      icon: isTun
                          ? Icons.router_outlined
                          : Icons.swap_horiz_rounded,
                      backgroundColor: cs.primaryContainer,
                      foregroundColor: cs.onPrimaryContainer,
                      label: isTun ? 'TUN 模式' : s.t('免权限模式', 'No-TUN'),
                    ),
                    if (broadcastOn)
                      TonalBadge(
                        icon: Icons.campaign_outlined,
                        label: s.t('局域网广播', 'Broadcast'),
                      ),
                    for (final p in activePresets)
                      TonalBadge(
                        icon: Icons.sports_esports_outlined,
                        label: s.isZh ? p.nameZh : p.nameEn,
                      ),
                    if (civ6On)
                      TonalBadge(
                        icon: Icons.extension_outlined,
                        label: s.t('文明 6 插件', 'Civ VI'),
                      ),
                  ],
                ),
                const SizedBox(height: 12),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  dense: true,
                  value: includeSecret,
                  onChanged: (v) async {
                    includeSecret = v;
                    await regen();
                  },
                  title: Text(s.t('包含房间密码（免手动输入）', 'Include room password')),
                  subtitle: Text(
                    s.t(
                      '关闭后仅分享房间号，密码可语音告知好友',
                      'Disable to share password separately',
                    ),
                  ),
                ),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  dense: true,
                  value: includeRelays,
                  onChanged: (v) async {
                    includeRelays = v;
                    await regen();
                  },
                  title: Text(s.t('同步最优可用节点（推荐）', 'Sync fastest nodes')),
                  subtitle: Text(
                    s.t(
                      '确保双方连入相同节点以便快速发现与打洞',
                      'Ensures both sides share common nodes for fast discovery',
                    ),
                  ),
                ),
                const SizedBox(height: 10),
                if (errorMsg != null)
                  Text(errorMsg!, style: TextStyle(color: cs.error))
                else if (generated != null)
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: cs.surfaceContainerLow,
                      borderRadius: BorderRadius.circular(12),
                      border: Border.all(
                        color: cs.outlineVariant.withValues(alpha: 0.7),
                      ),
                    ),
                    child: SelectableText(
                      generated!,
                      maxLines: 4,
                      style: const TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                      ),
                    ),
                  ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: Text(s.t('关闭', 'Close')),
            ),
            FilledButton.icon(
              onPressed: generated == null
                  ? null
                  : () async {
                      controller.lastSelfGeneratedInvite = generated;
                      await Clipboard.setData(ClipboardData(text: generated!));
                      if (ctx.mounted) {
                        Navigator.pop(ctx);
                      }
                      if (context.mounted) {
                        context.showToast(
                          s.t('已复制联机链接！发给好友即可一键加入', 'Invite link copied!'),
                        );
                      }
                    },
              icon: const Icon(Icons.copy_rounded, size: 18),
              label: Text(s.t('复制链接', 'Copy Link')),
            ),
          ],
        );
      },
    ),
  );
}
