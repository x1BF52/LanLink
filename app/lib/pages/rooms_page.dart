import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../widgets/common_card.dart';
import '../widgets/room_dialogs.dart';

/// Compact FlClash "Profiles"-style Room Management page.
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
      padding: const EdgeInsets.fromLTRB(14, 4, 14, 80),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                    ),
                    onPressed: c.coreConnected
                        ? () async {
                            try {
                              final room = await c.createQuickRoom();
                              if (context.mounted) {
                                _toast(
                                  context,
                                  s.t(
                                    '已生成房间「${room.label}」，点右下角即可开房！',
                                    'Created room "${room.label}"',
                                  ),
                                );
                              }
                            } catch (e) {
                              if (context.mounted) _toast(context, e.toString());
                            }
                          }
                        : null,
                    icon: const Icon(Icons.auto_awesome_rounded, size: 16),
                    label: Text(s.t('一键随机建房', 'Quick Room')),
                  ),
                  FilledButton.tonalIcon(
                    style: FilledButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                    ),
                    onPressed: c.coreConnected
                        ? () => showRoomEditorDialog(context, c)
                        : null,
                    icon: const Icon(Icons.add_rounded, size: 16),
                    label: Text(s.t('自定义房间', 'Custom')),
                  ),
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                    ),
                    onPressed: c.coreConnected
                        ? () => showImportInviteDialog(context, c)
                        : null,
                    icon: const Icon(Icons.qr_code_scanner_rounded, size: 16),
                    label: Text(s.t('粘贴邀请码加入', 'Join Invite')),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              if (rooms.isEmpty)
                CommonCard(
                  padding: const EdgeInsets.all(24),
                  child: Center(
                    child: Text(
                      s.t('暂无房间配置，点上方「一键随机建房」开始！', 'No rooms yet.'),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ),
                )
              else
                LayoutBuilder(
                  builder: (ctx, box) {
                    final twoCols = box.maxWidth >= 560;
                    final cardWidth =
                        twoCols ? (box.maxWidth - 10) / 2 : box.maxWidth;
                    return Wrap(
                      spacing: 10,
                      runSpacing: 10,
                      children: rooms.map((r) {
                        final isSelected = r.id == activeId;
                        final isRunning =
                            isSelected && snap.session.isConnected;
                        return SizedBox(
                          width: cardWidth,
                          child: _buildRoomCard(
                            context,
                            r,
                            isSelected: isSelected,
                            isRunning: isRunning,
                          ),
                        );
                      }).toList(),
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
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                isSelected
                    ? Icons.radio_button_checked_rounded
                    : Icons.radio_button_unchecked_rounded,
                size: 18,
                color: isSelected ? cs.primary : cs.onSurfaceVariant,
              ),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  r.label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w700),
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
          const SizedBox(height: 4),
          Text(
            '${s.t('房间号', 'Room')}: ${r.roomName}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: tt.labelSmall?.copyWith(
              color: cs.onSurfaceVariant,
              fontFamily: 'monospace',
            ),
          ),
          const SizedBox(height: 8),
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
          const SizedBox(height: 8),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              IconButton(
                tooltip: s.t('复制邀请码', 'Share Invite'),
                visualDensity: VisualDensity.compact,
                onPressed: () async {
                  await c.selectRoom(r.id);
                  if (context.mounted) {
                    await showShareInviteDialog(context, c);
                  }
                },
                icon: const Icon(Icons.share_outlined, size: 17),
              ),
              IconButton(
                tooltip: s.t('编辑', 'Edit'),
                visualDensity: VisualDensity.compact,
                onPressed: () =>
                    showRoomEditorDialog(context, c, existing: r),
                icon: const Icon(Icons.edit_outlined, size: 17),
              ),
              IconButton(
                tooltip: s.t('删除', 'Delete'),
                visualDensity: VisualDensity.compact,
                onPressed: c.snapshot.rooms.length <= 1
                    ? null
                    : () => c.deleteRoom(r.id),
                icon: const Icon(Icons.delete_outline_rounded, size: 17),
              ),
              const SizedBox(width: 4),
              FilledButton.tonal(
                style: FilledButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 10),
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
