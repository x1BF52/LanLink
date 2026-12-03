import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import 'tun_helper.dart';

void _showToast(BuildContext context, String msg) {
  if (!context.mounted) return;
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
}

String _randomHex(int len) {
  final rng = Random.secure();
  const chars = '0123456789abcdef';
  return List.generate(len, (_) => chars[rng.nextInt(chars.length)]).join();
}

/// FlClash-style clean modal dialog for creating or editing a RoomProfile.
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
  var civ6Addon = existing?.civ6Addon ?? false;
  var obscure = false;
  final selectedCustomPeers = <String>{
    ...(existing?.peerUris ?? const <String>[]),
  };

  final saved = await showDialog<bool>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) {
        final customRelays =
            controller.snapshot.relays.where((r) => !r.isPublic).toList();
        return AlertDialog(
          icon: Icon(isEdit ? Icons.edit_outlined : Icons.add_box_outlined),
          title: Text(
            isEdit
                ? s.t('编辑房间配置', 'Edit Room Profile')
                : s.t('新建房间配置', 'New Room Profile'),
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
                      labelText: s.t('卡片备注名称', 'Profile Name'),
                      hintText: s.t('例如：周末文明6 / 我的世界', 'e.g. Weekend LAN'),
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
                          secretCtrl.text = '${_randomHex(4)}-${_randomHex(4)}';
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
                      s.t('自动使用已验证公益 EasyTier 节点', 'Auto-use verified public relays'),
                    ),
                    subtitle: Text(
                      s.t(
                        '无自建 VPS 时强烈建议开启，自动挑选低延迟可用公益节点协助打洞/中继',
                        'Recommended without a VPS; picks fastest reachable public relays',
                      ),
                    ),
                  ),
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    value: civ6Addon,
                    onChanged: (v) => setState(() => civ6Addon = v),
                    title: Text(
                      s.t('启动时同时开启「文明 6 专属增强」', 'Enable Civ VI Add-on on start'),
                    ),
                    subtitle: Text(
                      s.t(
                        '仅玩文明 6 时勾选，其他游戏请保持关闭',
                        'Only check when playing Civilization VI',
                      ),
                    ),
                  ),
                  if (customRelays.isNotEmpty) ...[
                    const SizedBox(height: 6),
                    Text(
                      s.t('附加自建 VPS 节点（可选）', 'Custom VPS Relays'),
                      style: Theme.of(ctx).textTheme.labelMedium,
                    ),
                    const SizedBox(height: 6),
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: customRelays.map((r) {
                        final sel = selectedCustomPeers.contains(r.uri);
                        return FilterChip(
                          selected: sel,
                          label: Text(r.name),
                          onSelected: (v) => setState(() {
                            if (v) {
                              selectedCustomPeers.add(r.uri);
                            } else {
                              selectedCustomPeers.remove(r.uri);
                            }
                          }),
                        );
                      }).toList(),
                    ),
                  ],
                  const SizedBox(height: 10),
                  TextField(
                    controller: extraPeerCtrl,
                    decoration: InputDecoration(
                      labelText: s.t('附加直连/自定义节点（可选）', 'Extra Peer URI (Optional)'),
                      hintText: 'tcp://your-vps.com:11010',
                      prefixIcon: const Icon(Icons.link_rounded),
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
              child: Text(s.t('保存配置', 'Save')),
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
        civ6Addon: civ6Addon,
      );
      if (context.mounted) {
        _showToast(context, s.t('房间配置已保存', 'Room profile saved'));
      }
    } catch (e) {
      if (context.mounted) _showToast(context, e.toString());
    }
  }

  labelCtrl.dispose();
  roomNameCtrl.dispose();
  secretCtrl.dispose();
  extraPeerCtrl.dispose();
}

/// One-step Import Invite dialog with immediate auto-connect option.
Future<void> showImportInviteDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  final inputCtrl = TextEditingController();
  final secretCtrl = TextEditingController();
  InvitePayload? parsed;
  String? errorMsg;

  // Auto-read clipboard if it already looks like a LanLink invite!
  try {
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    final text = clip?.text?.trim() ?? '';
    if (text.startsWith('lanlink://v1/')) {
      inputCtrl.text = text;
      parsed = await controller.parseInvite(text);
    }
  } catch (_) {}

  if (!context.mounted) return;

  final action = await showDialog<String>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) {
        Future<void> tryParse() async {
          setState(() {
            errorMsg = null;
            parsed = null;
          });
          final raw = inputCtrl.text.trim();
          if (raw.isEmpty) return;
          try {
            final res = await controller.parseInvite(raw);
            setState(() => parsed = res);
          } catch (e) {
            setState(() => errorMsg = e.toString());
          }
        }

        final needsSecret = parsed != null &&
            (parsed!.roomSecret == null || parsed!.roomSecret!.isEmpty);

        return AlertDialog(
          icon: const Icon(Icons.qr_code_scanner_rounded),
          title: Text(s.t('粘贴邀请码一键加入', 'Join via Invite Code')),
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
                    labelText: s.t('邀请码 (lanlink://v1/...)', 'Invite Code'),
                    hintText: 'lanlink://v1/...',
                    errorText: errorMsg,
                  ),
                ),
                if (parsed != null) ...[
                  const SizedBox(height: 14),
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(14),
                    decoration: BoxDecoration(
                      color: Theme.of(ctx).colorScheme.secondaryContainer,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          s.t('已识别房间：${parsed!.roomName}', 'Room: ${parsed!.roomName}'),
                          style: Theme.of(ctx).textTheme.titleSmall?.copyWith(
                                fontWeight: FontWeight.w700,
                                color: Theme.of(ctx)
                                    .colorScheme
                                    .onSecondaryContainer,
                              ),
                        ),
                        const SizedBox(height: 4),
                        Text(
                          '${s.t('推荐模式', 'Mode')}: ${parsed!.recommendedMode == 'tun' ? 'TUN' : 'No-TUN'}'
                          '  ·  ${s.t('中继节点', 'Relays')}: ${parsed!.peerUris.isEmpty ? s.t('自动公益节点', 'Auto Public') : '${parsed!.peerUris.length} 个'}'
                          '${parsed!.civ6AddonSuggested ? '  ·  ${s.t('含文明6增强', 'Civ VI Add-on')}' : ''}',
                          style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                                color: Theme.of(ctx)
                                    .colorScheme
                                    .onSecondaryContainer,
                              ),
                        ),
                      ],
                    ),
                  ),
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
                child: Text(s.t('仅保存房间', 'Save Only')),
              ),
              FilledButton.icon(
                onPressed: () => Navigator.pop(ctx, 'connect'),
                icon: const Icon(Icons.bolt_rounded, size: 18),
                label: Text(s.t('保存并立即连接', 'Save & Connect')),
              ),
            ],
          ],
        );
      },
    ),
  );

  if (parsed != null && (action == 'save' || action == 'connect')) {
    try {
      final room = await controller.importInviteAsRoom(
        parsed!,
        secretOverride: secretCtrl.text.trim(),
        autoConnect: false,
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
        _showToast(
          context,
          action == 'connect'
              ? s.t('已保存房间并正在建立连接！', 'Room saved and connecting!')
              : s.t('已将好友房间保存到「房间」列表', 'Room saved to Rooms'),
        );
      }
    } catch (e) {
      if (context.mounted) _showToast(context, e.toString());
    }
  }

  inputCtrl.dispose();
  secretCtrl.dispose();
}

/// Share Invite dialog with safe secret toggle.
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

  await showDialog<void>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) {
        Future<void> regenerate() async {
          setState(() => errorMsg = null);
          try {
            final code = await buildNow();
            setState(() => generated = code);
          } catch (e) {
            setState(() => errorMsg = e.toString());
          }
        }

        return AlertDialog(
          icon: const Icon(Icons.share_rounded),
          title: Text(s.t('分享房间邀请码', 'Share Room Invite')),
          content: SizedBox(
            width: 460,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  value: includeSecret,
                  onChanged: (v) {
                    setState(() => includeSecret = v);
                    regenerate();
                  },
                  title: Text(s.t('包含房间密码（好友一键免输密码）', 'Include room secret')),
                  subtitle: Text(
                    s.t('若发到公开大群建议关闭，私聊发好友可开启', 'Turn off for public chats'),
                  ),
                ),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  value: includeRelays,
                  onChanged: (v) {
                    setState(() => includeRelays = v);
                    regenerate();
                  },
                  title: Text(s.t('附带当前中继节点地址', 'Include relay nodes')),
                ),
                const SizedBox(height: 10),
                if (errorMsg != null)
                  Text(
                    errorMsg!,
                    style: TextStyle(color: Theme.of(ctx).colorScheme.error),
                  )
                else if (generated != null)
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: Theme.of(ctx).colorScheme.surfaceContainerLowest,
                      borderRadius: BorderRadius.circular(12),
                      border: Border.all(
                        color: Theme.of(ctx).colorScheme.outlineVariant,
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
            if (generated != null)
              FilledButton.icon(
                onPressed: () async {
                  await Clipboard.setData(ClipboardData(text: generated!));
                  if (ctx.mounted) Navigator.pop(ctx);
                  if (context.mounted) {
                    _showToast(
                      context,
                      s.t('邀请码已复制，直接发给好友即可！', 'Invite code copied!'),
                    );
                  }
                },
                icon: const Icon(Icons.copy_rounded, size: 18),
                label: Text(s.t('复制邀请码', 'Copy Code')),
              ),
          ],
        );
      },
    ),
  );
}
