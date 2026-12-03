import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../widgets/common_card.dart';
import '../widgets/room_dialogs.dart';

/// FlClash "Profiles"-style Room Management page.
/// Select a room card, then click the bottom-right FAB (or card Play button) to connect.
class RoomsPage extends StatelessWidget {
  const RoomsPage({
    super.key,
    required this.controller,
    required this.onConnectedGoDashboard,
  });

  final AppController controller;
  final VoidCallback onConnectedGoDashboard;

  void _toast(BuildContext context, String msg) {
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  @override
  Widget build(BuildContext context) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final snap = c.snapshot;
    final rooms = snap.rooms;
    final activeId = snap.activeRoom?.id;

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20, 8, 20, 96),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1080),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // Quick Action Strip (Create Random / Custom / Paste Invite)
              Wrap(
                spacing: 10,
                runSpacing: 10,
                children: [
                  FilledButton.icon(
                    onPressed: c.coreConnected
                        ? () async {
                            try {
                              final room = await c.createQuickRoom();
                              if (context.mounted) {
                                _toast(
                                  context,
                                  s.t(
                                    '已快速生成房间「${room.label}」，点右下角即可开房！',
                                    'Created room "${room.label}"',
                                  ),
                                );
                              }
                            } catch (e) {
                              if (context.mounted) _toast(context, e.toString());
                            }
                          }
                        : null,
                    icon: const Icon(Icons.auto_awesome_rounded, size: 18),
                    label: Text(s.t('一键随机建房', 'Quick Random Room')),
                  ),
                  FilledButton.tonalIcon(
                    onPressed: c.coreConnected
                        ? () => showRoomEditorDialog(context, c)
                        : null,
                    icon: const Icon(Icons.add_rounded, size: 18),
                    label: Text(s.t('自定义新建房间', 'Custom Room')),
                  ),
                  OutlinedButton.icon(
                    onPressed: c.coreConnected
                        ? () => showImportInviteDialog(context, c)
                        : null,
                    icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                    label: Text(s.t('粘贴邀请码加入', 'Join via Invite')),
                  ),
                ],
              ),
              const SizedBox(height: 18),

              if (rooms.isEmpty)
                CommonCard(
                  padding: const EdgeInsets.all(32),
                  child: Column(
                    children: [
                      Icon(
                        Icons.meeting_room_outlined,
                        size: 40,
                        color: cs.onSurfaceVariant,
                      ),
                      const SizedBox(height: 10),
                      Text(
                        s.t('暂无房间配置，点上方「一键随机建房」或「粘贴邀请码」开始！', 'No rooms yet.'),
                        style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
                      ),
                    ],
                  ),
                )
              else
                LayoutBuilder(
                  builder: (ctx, box) {
                    final cols = box.maxWidth >= 700 ? 2 : 1;
                    return GridView.builder(
                      shrinkWrap: true,
                      physics: const NeverScrollableScrollPhysics(),
                      gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                        crossAxisCount: cols,
                        crossAxisSpacing: 14,
                        mainAxisSpacing: 14,
                        mainAxisExtent: 176,
                      ),
                      itemCount: rooms.length,
                      itemBuilder: (ctx, idx) {
                        final r = rooms[idx];
                        final isSelected = r.id == activeId;
                        final isRunning = isSelected && snap.session.isConnected;
                        return _buildRoomCard(
                          context,
                          r,
                          isSelected: isSelected,
                          isRunning: isRunning,
                        );
                      },
                    );
                  },
                ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildRoomCard(
    BuildContext context,
    RoomProfile r, {
    required bool isSelected,
    required bool isRunning,
  }) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      selected: isSelected,
      onTap: () => c.selectRoom(r.id),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                isSelected
                    ? Icons.radio_button_checked_rounded
                    : Icons.radio_button_unchecked_rounded,
                size: 20,
                color: isSelected ? cs.primary : cs.onSurfaceVariant,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  r.label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                ),
              ),
              if (isRunning)
                TonalBadge(
                  label: s.t('运行中', 'Live'),
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                ),
            ],
          ),
          const SizedBox(height: 6),
          Text(
            '${s.t('房间号', 'Room')}: ${r.roomName}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: tt.bodySmall?.copyWith(
              color: cs.onSurfaceVariant,
              fontFamily: 'monospace',
            ),
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              TonalBadge(
                label: r.role == 'host'
                    ? s.t('房主', 'Host')
                    : s.t('加入者', 'Client'),
              ),
              TonalBadge(
                label: r.mode == 'tun' ? 'TUN' : s.t('免权限', 'No-TUN'),
              ),
              if (r.usePublicRelays)
                TonalBadge(label: s.t('公益节点', 'Public')),
              if (r.civ6Addon)
                TonalBadge(
                  label: s.t('文明6', 'Civ VI'),
                  backgroundColor: cs.tertiaryContainer,
                  foregroundColor: cs.onTertiaryContainer,
                ),
            ],
          ),
          const Spacer(),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              IconButton(
                tooltip: s.t('分享邀请码', 'Share'),
                visualDensity: VisualDensity.compact,
                onPressed: () async {
                  await c.selectRoom(r.id);
                  if (context.mounted) {
                    await showShareInviteDialog(context, c);
                  }
                },
                icon: const Icon(Icons.share_outlined, size: 18),
              ),
              IconButton(
                tooltip: s.t('编辑', 'Edit'),
                visualDensity: VisualDensity.compact,
                onPressed: () =>
                    showRoomEditorDialog(context, c, existing: r),
                icon: const Icon(Icons.edit_outlined, size: 18),
              ),
              IconButton(
                tooltip: s.t('删除', 'Delete'),
                visualDensity: VisualDensity.compact,
                onPressed: c.snapshot.rooms.length <= 1
                    ? null
                    : () => c.deleteRoom(r.id),
                icon: const Icon(Icons.delete_outline_rounded, size: 18),
              ),
              const SizedBox(width: 4),
              FilledButton.tonal(
                style: FilledButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 12),
                ),
                onPressed: c.busy
                    ? null
                    : () async {
                        try {
                          await c.selectRoom(r.id);
                          await c.startActiveRoom(roomId: r.id);
                          onConnectedGoDashboard();
                        } catch (e) {
                          if (context.mounted) _toast(context, e.toString());
                        }
                      },
                child: Text(
                  isRunning ? s.t('重连', 'Restart') : s.t('启动', 'Start'),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
