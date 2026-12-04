import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/tun_helper.dart';

/// Connect Lobby Dashboard:
/// - Row 1: Compact Status & TUN toggle | Network & Game Add-on summary
/// - Row 2 (Center Stage): Permanent / Saved Rooms Grid ("固定车队大厅") so friend squads
///   connect in 1 click without ever re-typing room credentials, while live squad members
///   get their own full-viewport dynamic `房间` tab once connected!
class DashboardPage extends StatelessWidget {
  const DashboardPage({
    super.key,
    required this.controller,
    required this.onOpenLiveRoom,
    required this.onOpenGames,
    required this.onOpenRelays,
  });

  final AppController controller;
  final VoidCallback onOpenLiveRoom;
  final VoidCallback onOpenGames;
  final VoidCallback onOpenRelays;

  @override
  Widget build(BuildContext context) {
    final snap = controller.snapshot;
    final session = snap.session;

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 6, 18, 88),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Md3FadeSlideReveal(
                visible: session.isError && session.errorMessage != null,
                child: Padding(
                  padding: const EdgeInsets.only(bottom: 12),
                  child: _buildErrorBanner(
                    context,
                    session.errorMessage ?? '',
                  ),
                ),
              ),
              Md3FadeSlideReveal(
                visible: controller.shouldPromptNickname,
                child: Padding(
                  padding: const EdgeInsets.only(bottom: 12),
                  child: _buildNicknameNudgeBanner(context),
                ),
              ),

              // Row 1: Compact Status + TUN | Network & Add-on Overview
              LayoutBuilder(
                builder: (ctx, box) {
                  final wide = box.maxWidth >= 640;
                  final statusCard = _buildStatusCard(context, snap);
                  final envCard = _buildEnvAndAddonsCard(context, snap);
                  if (wide) {
                    return IntrinsicHeight(
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Expanded(child: statusCard),
                          const SizedBox(width: 14),
                          Expanded(child: envCard),
                        ],
                      ),
                    );
                  }
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      statusCard,
                      const SizedBox(height: 12),
                      envCard,
                    ],
                  );
                },
              ),
              const SizedBox(height: 14),

              // Row 2 (Center Stage): Permanent / Saved Squad Rooms Grid
              _buildSavedRoomsSection(context, snap),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildNicknameNudgeBanner(BuildContext context) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      color: cs.secondaryContainer.withValues(alpha: 0.55),
      borderColor: cs.primary.withValues(alpha: 0.35),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      child: Row(
        children: [
          Icon(Icons.badge_outlined, size: 20, color: cs.primary),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              s.t(
                '当前联机昵称还是默认电脑名（${c.settings.nickname}），起个好认的昵称方便队友认出你？',
                'Your display name is still "${c.settings.nickname}". Set a friendly nickname so friends recognize you?',
              ),
              style: tt.bodySmall?.copyWith(
                color: cs.onSecondaryContainer,
                fontWeight: FontWeight.w500,
              ),
            ),
          ),
          const SizedBox(width: 10),
          TextButton(
            onPressed: () async {
              try {
                await c.updateSettings(
                  c.settings.copyWith(nicknameCustomized: true),
                );
              } catch (e) {
                if (context.mounted) context.showToast(e.toString());
              }
            },
            child: Text(s.t('暂不修改', 'Later')),
          ),
          const SizedBox(width: 4),
          FilledButton.tonal(
            onPressed: () => showNicknameDialog(context, c),
            child: Text(s.t('设置昵称', 'Set Name')),
          ),
        ],
      ),
    );
  }

  Widget _buildErrorBanner(BuildContext context, String message) {
    final cs = Theme.of(context).colorScheme;
    return CommonCard(
      color: cs.errorContainer,
      borderColor: cs.error.withValues(alpha: 0.45),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      child: Row(
        children: [
          Icon(
            Icons.error_outline_rounded,
            size: 20,
            color: cs.onErrorContainer,
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              message,
              style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                    color: cs.onErrorContainer,
                    fontWeight: FontWeight.w500,
                  ),
            ),
          ),
        ],
      ),
    );
  }

  /// Compact Status + 1-click TUN + quick jump to Live Room when connected.
  Widget _buildStatusCard(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final tunOn = c.isTunEnabled;
    final playersCount = snap.playerPeers.length;

    final statusLabel = switch (session.status) {
      'connected' => s.statusConnected,
      'starting' => s.statusStarting,
      'error' => s.statusError,
      _ => s.statusDisconnected,
    };

    final statusBg = session.isConnected
        ? cs.primaryContainer
        : session.isError
            ? cs.errorContainer
            : cs.surfaceContainerHighest;
    final statusFg = session.isConnected
        ? cs.onPrimaryContainer
        : session.isError
            ? cs.onErrorContainer
            : cs.onSurfaceVariant;

    final activeRoomLabel = snap.activeRoom?.label ?? s.t('未选择房间', 'No room');

    return CommonCard(
      selected: session.isConnected,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              if (session.isConnected)
                Md3PulseDot(active: true, color: cs.primary)
              else
                Icon(Icons.hub_outlined, size: 20, color: cs.primary),
              const SizedBox(width: 8),
              TonalBadge(
                label: statusLabel,
                backgroundColor: statusBg,
                foregroundColor: statusFg,
              ),
              const Spacer(),
              Tooltip(
                message: tunOn
                    ? s.t('虚拟局域网 (TUN) 已开启，所有游戏直连虚拟 IP', 'TUN active')
                    : s.t('一键开启虚拟局域网 (TUN)，免配端口通吃局域网游戏', 'One-click TUN'),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      'TUN',
                      style: tt.labelLarge?.copyWith(
                        fontWeight: FontWeight.w700,
                        color: tunOn ? cs.primary : cs.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(width: 4),
                    SizedBox(
                      height: 30,
                      child: FittedBox(
                        fit: BoxFit.contain,
                        child: Switch(
                          value: tunOn,
                          onChanged: (!c.coreConnected || c.busy)
                              ? null
                              : (v) => handleTunToggle(context, c, v),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      session.isConnected
                          ? s.t('正在运行 · $activeRoomLabel', 'Live · $activeRoomLabel')
                          : (tunOn ? s.modeTun : s.modeNoTun),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: tt.titleMedium?.copyWith(
                        fontWeight: FontWeight.w700,
                        color: session.isConnected ? cs.primary : cs.onSurface,
                      ),
                    ),
                    const SizedBox(height: 3),
                    Text(
                      session.isConnected
                          ? s.t(
                              '详细 IP、队友延迟与邀请链接请在「房间」页查看',
                              'Open Room tab for game IP, invite link, and squad list',
                            )
                          : (tunOn
                              ? s.t(
                                  '虚拟网卡模式：所有局域网游戏直连虚拟 IP，免配端口',
                                  'Virtual LAN mode: direct virtual IP for all LAN games',
                                )
                              : s.t(
                                  '免权限模式：无需提权，点上方 TUN 开关可随时一键切换',
                                  'Driver-free mode: toggle TUN above anytime for full LAN',
                                )),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: tt.bodySmall?.copyWith(
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              if (session.isConnected) ...[
                const SizedBox(width: 10),
                FilledButton.tonalIcon(
                  onPressed: onOpenLiveRoom,
                  icon: const Icon(Icons.groups_rounded, size: 17),
                  label: Text(
                    s.t('回到房间 ($playersCount)', 'Room ($playersCount)'),
                  ),
                ),
              ],
            ],
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              if (session.isConnected)
                TonalBadge(
                  icon: Icons.swap_vert_rounded,
                  label:
                      '↑${formatCompactBytes(session.totalTxBytes)} ↓${formatCompactBytes(session.totalRxBytes)}',
                )
              else
                TonalBadge(
                  icon: Icons.meeting_room_outlined,
                  label: s.t('已选中：$activeRoomLabel', 'Selected: $activeRoomLabel'),
                ),
              if (session.connectedRelayRttMs != null)
                TonalBadge(
                  icon: Icons.cloud_done_rounded,
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  label:
                      '${s.t('节点已连通', 'Node OK')} · ${session.connectedRelayRttMs!.toStringAsFixed(0)} ms',
                ),
            ],
          ),
        ],
      ),
    );
  }

  /// Compact Network readiness + Generic Game Add-ons quick bar (zero hardcoded Civ6 clutter!).
  Widget _buildEnvAndAddonsCard(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final diag = snap.diagnostics;
    final enabledNodes = snap.relays.where((r) => r.enabled).length;
    final reachableNodes =
        snap.relays.where((r) => r.enabled && r.reachable == true).length;
    final activePresets = c.activeGenericPresets;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.tune_rounded,
            title: s.t('网络与游戏增强', 'Network & Add-ons'),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextButton(
                  onPressed: onOpenGames,
                  child: Text(s.t('游戏预设', 'Games')),
                ),
                TextButton(
                  onPressed: onOpenRelays,
                  child: Text(s.t('节点', 'Nodes')),
                ),
                IconButton(
                  tooltip: s.t('重新体检', 'Refresh'),
                  visualDensity: VisualDensity.compact,
                  onPressed: c.busy ? null : () => c.runDiagnostics(),
                  icon: const Icon(Icons.refresh_rounded, size: 18),
                ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              TonalBadge(
                icon: diag.hasPublicIpv6
                    ? Icons.check_circle_outline_rounded
                    : Icons.language_rounded,
                backgroundColor: diag.hasPublicIpv6
                    ? cs.primaryContainer
                    : cs.surfaceContainerHighest,
                foregroundColor: diag.hasPublicIpv6
                    ? cs.onPrimaryContainer
                    : cs.onSurfaceVariant,
                label: diag.hasPublicIpv6
                    ? s.t('IPv6 直连', 'IPv6 Direct')
                    : 'IPv4 NAT',
              ),
              TonalBadge(
                icon: Icons.dns_outlined,
                label: s.t(
                  '节点 $reachableNodes/$enabledNodes 可用',
                  'Nodes $reachableNodes/$enabledNodes',
                ),
              ),
              TonalBadge(
                icon: diag.isElevatedAdmin
                    ? Icons.verified_user_outlined
                    : Icons.shield_outlined,
                label: diag.isElevatedAdmin
                    ? s.t('TUN 已授权', 'TUN Ready')
                    : s.t('标准权限', 'Standard'),
              ),
            ],
          ),
          const SizedBox(height: 10),
          const Divider(),
          const SizedBox(height: 6),
          Row(
            children: [
              Expanded(
                child: Text(
                  s.t('通用局域网广播转发 (MC 等自动搜房)', 'LAN Broadcast Relay'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w500),
                ),
              ),
              SizedBox(
                height: 30,
                child: FittedBox(
                  fit: BoxFit.contain,
                  child: Switch(
                    value: snap.broadcastRelay.enabled,
                    onChanged:
                        (c.coreConnected && (c.isTunEnabled || snap.broadcastRelay.enabled))
                            ? (v) async {
                                try {
                                  await c.toggleBroadcastRelay(v);
                                } catch (e) {
                                  if (context.mounted) {
                                    context.showToast(e.toString());
                                  }
                                }
                              }
                            : null,
                  ),
                ),
              ),
            ],
          ),
          if (activePresets.isNotEmpty) ...[
            const SizedBox(height: 8),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: activePresets
                  .map(
                    (p) => TonalBadge(
                      icon: Icons.sports_esports_outlined,
                      backgroundColor: cs.primaryContainer,
                      foregroundColor: cs.onPrimaryContainer,
                      label: s.isZh ? p.nameZh : p.nameEn,
                    ),
                  )
                  .toList(),
            ),
          ],
        ],
      ),
    );
  }

  /// Center Stage: Permanent / Saved Rooms Grid ("常用房间 / 固定车队").
  Widget _buildSavedRoomsSection(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final rooms = snap.rooms;
    final activeId = snap.activeRoom?.id;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Wrap(
            spacing: 10,
            runSpacing: 10,
            crossAxisAlignment: WrapCrossAlignment.center,
            alignment: WrapAlignment.spaceBetween,
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(Icons.meeting_room_outlined, size: 20, color: cs.primary),
                  const SizedBox(width: 8),
                  Text(
                    s.t('常用房间 · 固定车队 (${rooms.length})', 'Saved Rooms (${rooms.length})'),
                    style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                  ),
                ],
              ),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  FilledButton.icon(
                    onPressed: c.coreConnected
                        ? () => showRoomEditorDialog(context, c)
                        : null,
                    icon: const Icon(Icons.add_rounded, size: 17),
                    label: Text(s.t('新建固定房', 'New Room')),
                  ),
                  FilledButton.tonalIcon(
                    onPressed: c.coreConnected
                        ? () async {
                            try {
                              final r = await c.createQuickRoom();
                              if (context.mounted) {
                                context.showToast(
                                  s.t('已创建临时房「${r.label}」', 'Created "${r.label}"'),
                                );
                              }
                            } catch (e) {
                              if (context.mounted) {
                                context.showToast(e.toString());
                              }
                            }
                          }
                        : null,
                    icon: const Icon(Icons.casino_outlined, size: 17),
                    label: Text(s.t('随机开一局', 'Quick Room')),
                  ),
                  OutlinedButton.icon(
                    onPressed: c.coreConnected
                        ? () => showImportInviteDialog(context, c)
                        : null,
                    icon: const Icon(Icons.content_paste_go_rounded, size: 17),
                    label: Text(s.t('粘贴链接', 'Join Link')),
                  ),
                ],
              ),
            ],
          ),
          const SizedBox(height: 6),
          Text(
            s.t(
              '固定好友开黑可长期保存房间配置，下次直接点启动秒进；复制好友发来的联机链接也会自动弹窗加入。',
              'Save permanent squad rooms for 1-click reconnect, or copy any invite link to join automatically.',
            ),
            style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
          ),
          const SizedBox(height: 14),
          if (rooms.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 22),
              child: Center(
                child: Text(
                  s.t('暂无房间，点上方「新建固定房」或「随机开一局」开始！', 'No rooms yet.'),
                  style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
                ),
              ),
            )
          else
            LayoutBuilder(
              builder: (ctx, box) {
                final twoCols = box.maxWidth >= 580;
                final cardWidth =
                    twoCols ? (box.maxWidth - 12) / 2 : box.maxWidth;
                return Wrap(
                  spacing: 12,
                  runSpacing: 12,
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

    final anySessionActive = c.snapshot.session.isActive;
    return CommonCard(
      selected: isSelected,
      color: isSelected ? null : cs.surfaceContainerLow,
      padding: const EdgeInsets.all(14),
      onTap: anySessionActive
          ? (isRunning
              ? onOpenLiveRoom
              : () => context.showToast(
                    s.t(
                      '正在联机中，点此卡片右下角「切换」可断开并切到该房间',
                      'Connected — click Switch on this card to change rooms',
                    ),
                  ))
          : () => c.selectRoom(r.id),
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
                size: 19,
                color: isSelected ? cs.primary : cs.onSurfaceVariant,
              ),
              const SizedBox(width: 8),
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
                backgroundColor: r.mode == 'tun'
                    ? cs.primaryContainer
                    : cs.surfaceContainerHighest,
                foregroundColor: r.mode == 'tun'
                    ? cs.onPrimaryContainer
                    : cs.onSurfaceVariant,
                label: r.mode == 'tun' ? 'TUN' : s.t('免权限', 'No-TUN'),
              ),
              if (r.usePublicRelays)
                TonalBadge(label: s.t('社区节点', 'Public')),
            ],
          ),
          const SizedBox(height: 10),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              IconButton(
                tooltip: s.t('分享邀请链接', 'Share Invite'),
                visualDensity: VisualDensity.compact,
                onPressed: !c.coreConnected
                    ? null
                    : () async {
                        await showShareInviteDialog(context, c, roomId: r.id);
                      },
                icon: const Icon(Icons.share_outlined, size: 18),
              ),
              IconButton(
                tooltip: isRunning
                    ? s.t('停止联机后可编辑', 'Stop to edit')
                    : s.t('编辑', 'Edit'),
                visualDensity: VisualDensity.compact,
                onPressed: (!c.coreConnected || isRunning)
                    ? null
                    : () => showRoomEditorDialog(context, c, existing: r),
                icon: const Icon(Icons.edit_outlined, size: 18),
              ),
              IconButton(
                tooltip: isRunning
                    ? s.t('停止联机后可删除', 'Stop to delete')
                    : s.t('删除', 'Delete'),
                visualDensity: VisualDensity.compact,
                onPressed: (!c.coreConnected ||
                        isRunning ||
                        c.snapshot.rooms.length <= 1)
                    ? null
                    : () async {
                        try {
                          await c.deleteRoom(r.id);
                        } catch (e) {
                          if (context.mounted) context.showToast(e.toString());
                        }
                      },
                icon: const Icon(Icons.delete_outline_rounded, size: 18),
              ),
              const SizedBox(width: 6),
              FilledButton.tonal(
                onPressed: (!c.coreConnected || c.busy)
                    ? null
                    : () async {
                        if (isRunning) {
                          onOpenLiveRoom();
                          return;
                        }
                        if (anySessionActive) {
                          final ok = await showMd3Dialog<bool>(
                            context: context,
                            builder: (ctx) => AlertDialog(
                              icon: const Icon(Icons.swap_horiz_rounded),
                              title: Text(
                                s.t('切换到「${r.label}」？', 'Switch to "${r.label}"?'),
                              ),
                              content: Text(
                                s.t(
                                  '当前正在运行另一个房间，切换将会先断开当前连接再启动「${r.label}」。',
                                  'Switching will disconnect your current room and start "${r.label}".',
                                ),
                              ),
                              actions: [
                                TextButton(
                                  onPressed: () => Navigator.pop(ctx, false),
                                  child: Text(s.t('取消', 'Cancel')),
                                ),
                                FilledButton(
                                  onPressed: () => Navigator.pop(ctx, true),
                                  child: Text(s.t('断开并切换', 'Switch')),
                                ),
                              ],
                            ),
                          );
                          if (ok != true || !context.mounted) return;
                        }
                        try {
                          await c.selectRoom(r.id);
                          if (!context.mounted) return;
                          final ready = await ensureCoreElevatedForRoom(
                            context,
                            c,
                            roomId: r.id,
                          );
                          if (!ready) return;
                          await c.startActiveRoom(roomId: r.id);
                        } catch (e) {
                          if (context.mounted) context.showToast(e.toString());
                        }
                      },
                child: Text(
                  isRunning
                      ? s.t('进入', 'Open')
                      : anySessionActive
                          ? s.t('切换', 'Switch')
                          : s.t('启动', 'Start'),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
