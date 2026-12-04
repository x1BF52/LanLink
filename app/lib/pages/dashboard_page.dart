import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/tun_helper.dart';

/// Gamer-first Connect Lobby (v0.7.0):
/// - Clean single-row network status & TUN pill strip (no scary jargon or redundant switches)
/// - Disconnected: Crystal-clear dual Hero cards ("我要开房" vs "加入好友") so nobody starts an empty room by mistake
/// - Connected: Live room hero banner with 1-click "回到房间", "复制邀请口令", and "断开联机"
/// - Bottom: Compact "常用固定车队" grid for 1-click friend squad reconnects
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

  /// Smart "我要开房" action: prefers active room if it's a host room, else first saved host room,
  /// else creates a fresh host room — preventing a former client from accidentally rejoining an old room.
  Future<void> _onQuickHostStart(BuildContext context) async {
    final c = controller;
    if (!c.coreConnected || c.busy) return;
    try {
      final rooms = c.snapshot.rooms;
      RoomProfile? hostRoom;
      if (c.activeRoom != null && c.activeRoom!.role == 'host') {
        hostRoom = c.activeRoom;
      } else {
        for (final r in rooms) {
          if (r.role == 'host') {
            hostRoom = r;
            break;
          }
        }
      }
      if (hostRoom == null) {
        hostRoom = await c.createQuickRoom(mode: c.isTunEnabled ? 'tun' : 'no_tun');
      } else if (hostRoom.id != c.activeRoom?.id) {
        await c.selectRoom(hostRoom.id);
      }
      if (!context.mounted) return;
      final ready = await ensureCoreElevatedForRoom(
        context,
        c,
        roomId: hostRoom.id,
        expectedMode: hostRoom.mode,
      );
      if (!ready) return;
      await c.startActiveRoom(roomId: hostRoom.id);
    } catch (e) {
      if (context.mounted) context.showToast(e.toString());
    }
  }

  @override
  Widget build(BuildContext context) {
    final snap = controller.snapshot;
    final session = snap.session;

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 6, 18, 48),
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
                  child: _buildErrorBanner(context, session.errorMessage ?? ''),
                ),
              ),
              Md3FadeSlideReveal(
                visible: controller.shouldPromptNickname,
                child: Padding(
                  padding: const EdgeInsets.only(bottom: 12),
                  child: _buildNicknameNudgeBanner(context),
                ),
              ),

              // Row 1: Ultra-clean single-strip readiness bar + TUN toggle
              _buildCompactStatusStrip(context, snap),
              const SizedBox(height: 14),

              // Row 2: Gamer-first Hero ("我要开房" / "加入好友" when idle; Live banner when connected)
              if (session.isConnected)
                _buildLiveSessionHero(context, snap)
              else
                _buildIdleHeroCards(context, snap),
              const SizedBox(height: 16),

              // Row 3: Saved Permanent Squads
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
                '当前联机昵称还是默认电脑名（${c.settings.nickname}），起个好认的名字方便队友认出你？',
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

  /// Slim 1-line readiness pill strip: network status + TUN quick toggle + active game preset badges.
  Widget _buildCompactStatusStrip(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final tunOn = c.isTunEnabled;
    final enabledNodes = snap.relays.where((r) => r.enabled).length;
    final reachableNodes =
        snap.relays.where((r) => r.enabled && r.reachable == true).length;
    final nodesOk = reachableNodes > 0;
    final activePresets = c.activeGenericPresets;

    return CommonCard(
      color: cs.surfaceContainerLow,
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      child: Wrap(
        spacing: 12,
        runSpacing: 8,
        alignment: WrapAlignment.spaceBetween,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Wrap(
            spacing: 8,
            runSpacing: 6,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              InkWell(
                borderRadius: BorderRadius.circular(999),
                onTap: onOpenRelays,
                child: TonalBadge(
                  icon: nodesOk
                      ? Icons.check_circle_rounded
                      : Icons.hourglass_top_rounded,
                  backgroundColor: nodesOk
                      ? cs.primaryContainer
                      : cs.surfaceContainerHighest,
                  foregroundColor: nodesOk
                      ? cs.onPrimaryContainer
                      : cs.onSurfaceVariant,
                  label: nodesOk
                      ? s.t(
                          '网络就绪 · $reachableNodes/$enabledNodes 节点可用',
                          'Ready · $reachableNodes/$enabledNodes nodes',
                        )
                      : s.t('正在检测联机节点...', 'Checking nodes...'),
                ),
              ),
              if (activePresets.isNotEmpty)
                InkWell(
                  borderRadius: BorderRadius.circular(999),
                  onTap: onOpenGames,
                  child: TonalBadge(
                    icon: Icons.sports_esports_outlined,
                    label: activePresets.length == 1
                        ? (s.isZh
                            ? activePresets.first.nameZh
                            : activePresets.first.nameEn)
                        : s.t(
                            '已启用 ${activePresets.length} 个游戏预设',
                            '${activePresets.length} game presets',
                          ),
                  ),
                ),
            ],
          ),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Tooltip(
                message: tunOn
                    ? s.t(
                        '虚拟局域网 (TUN)：所有局域网游戏直接连，MC 自动刷房（推荐）',
                        'Virtual LAN (TUN): works with almost all LAN games',
                      )
                    : s.t(
                        '免权限模式：无需管理员授权，需按游戏端口转发',
                        'Driver-free mode: no admin rights needed',
                      ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(
                      tunOn ? Icons.router_rounded : Icons.swap_horiz_rounded,
                      size: 16,
                      color: tunOn ? cs.primary : cs.onSurfaceVariant,
                    ),
                    const SizedBox(width: 5),
                    Text(
                      tunOn
                          ? s.t('虚拟局域网 TUN', 'TUN Mode')
                          : s.t('免权限模式', 'No-TUN'),
                      style: tt.labelLarge?.copyWith(
                        fontWeight: FontWeight.w600,
                        color: tunOn ? cs.primary : cs.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(width: 4),
                    SizedBox(
                      height: 28,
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
        ],
      ),
    );
  }

  /// Disconnected Hero: Crystal-clear dual entry cards — "我要开房" vs "加入好友".
  Widget _buildIdleHeroCards(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final isStarting = snap.session.isStarting;

    String hostLabel = s.t('我的开黑房间', 'My LAN Room');
    if (c.activeRoom != null && c.activeRoom!.role == 'host') {
      hostLabel = c.activeRoom!.label;
    } else {
      for (final r in snap.rooms) {
        if (r.role == 'host') {
          hostLabel = r.label;
          break;
        }
      }
    }

    final hostCard = CommonCard(
      selected: true,
      color: cs.primaryContainer.withValues(alpha: 0.34),
      padding: const EdgeInsets.all(20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 42,
                height: 42,
                decoration: BoxDecoration(
                  color: cs.primary,
                  borderRadius: BorderRadius.circular(13),
                ),
                child: Icon(
                  Icons.rocket_launch_rounded,
                  color: cs.onPrimary,
                  size: 22,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      s.t('我要开房', 'Host a Room'),
                      style: tt.titleLarge?.copyWith(
                        fontWeight: FontWeight.w800,
                        letterSpacing: -0.3,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      s.t('车队：$hostLabel', 'Squad: $hostLabel'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: tt.labelMedium?.copyWith(
                        color: cs.primary,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Text(
            s.t(
              '点一下开启虚拟局域网，复制邀请口令发到微信/QQ 群，进游戏开局域网即可（MC 自动刷房）。',
              'Start your virtual LAN in 1 click, copy an invite message for friends, and host inside your game.',
            ),
            style: tt.bodySmall?.copyWith(
              color: cs.onSurfaceVariant,
              height: 1.45,
            ),
          ),
          const SizedBox(height: 16),
          SizedBox(
            width: double.infinity,
            height: 44,
            child: FilledButton.icon(
              onPressed: (!c.coreConnected || c.busy)
                  ? null
                  : () => _onQuickHostStart(context),
              icon: (c.busy || isStarting)
                  ? SizedBox(
                      width: 17,
                      height: 17,
                      child: CircularProgressIndicator(
                        strokeWidth: 2.2,
                        color: cs.onPrimary,
                      ),
                    )
                  : const Icon(Icons.play_arrow_rounded, size: 22),
              label: Text(
                isStarting
                    ? s.t('正在开房...', 'Starting...')
                    : s.t('一键开房', 'Host & Start'),
                style: const TextStyle(
                  fontSize: 15,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ),
          ),
        ],
      ),
    );

    final joinCard = CommonCard(
      color: cs.surfaceContainerLow,
      padding: const EdgeInsets.all(20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 42,
                height: 42,
                decoration: BoxDecoration(
                  color: cs.secondaryContainer,
                  borderRadius: BorderRadius.circular(13),
                ),
                child: Icon(
                  Icons.group_add_rounded,
                  color: cs.onSecondaryContainer,
                  size: 22,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      s.t('加入好友', 'Join a Friend'),
                      style: tt.titleLarge?.copyWith(
                        fontWeight: FontWeight.w800,
                        letterSpacing: -0.3,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      s.t('自动识别剪贴板口令', 'Auto-detects clipboard invite'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: tt.labelMedium?.copyWith(
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Text(
            s.t(
              '复制好友发来的整条邀请消息（含 lanlink:// 口令），点下方按钮自动对齐模式与节点，秒连进房！',
              'Copy your friend\'s invite message and click below to sync settings and connect immediately.',
            ),
            style: tt.bodySmall?.copyWith(
              color: cs.onSurfaceVariant,
              height: 1.45,
            ),
          ),
          const SizedBox(height: 16),
          SizedBox(
            width: double.infinity,
            height: 44,
            child: FilledButton.tonalIcon(
              onPressed: (!c.coreConnected || c.busy)
                  ? null
                  : () => joinFriendOneClick(context, c),
              icon: const Icon(Icons.content_paste_go_rounded, size: 19),
              label: Text(
                s.t('粘贴口令加入', 'Join via Invite'),
                style: const TextStyle(
                  fontSize: 15,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ),
          ),
        ],
      ),
    );

    return LayoutBuilder(
      builder: (ctx, box) {
        if (box.maxWidth >= 640) {
          return IntrinsicHeight(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(child: hostCard),
                const SizedBox(width: 14),
                Expanded(child: joinCard),
              ],
            ),
          );
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            hostCard,
            const SizedBox(height: 12),
            joinCard,
          ],
        );
      },
    );
  }

  /// Connected Hero banner shown when user returns to Dashboard while a room is live.
  Widget _buildLiveSessionHero(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final roomLabel = snap.activeRoom?.label ?? session.roomName;
    final playerCount = snap.playerPeers.length;

    return CommonCard(
      selected: true,
      color: cs.primaryContainer.withValues(alpha: 0.42),
      padding: const EdgeInsets.all(18),
      child: Wrap(
        spacing: 14,
        runSpacing: 12,
        alignment: WrapAlignment.spaceBetween,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Md3PulseDot(active: true, color: cs.primary, size: 10),
              const SizedBox(width: 12),
              Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    s.t('正在联机 · $roomLabel', 'Live · $roomLabel'),
                    style: tt.titleMedium?.copyWith(
                      fontWeight: FontWeight.w800,
                      color: cs.primary,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Wrap(
                    spacing: 6,
                    runSpacing: 4,
                    children: [
                      TonalBadge(
                        icon: Icons.groups_rounded,
                        label: s.t('$playerCount 人在线', '$playerCount online'),
                      ),
                      TonalBadge(
                        icon: Icons.swap_vert_rounded,
                        label:
                            '↑${formatCompactBytes(session.totalTxBytes)} ↓${formatCompactBytes(session.totalRxBytes)}',
                      ),
                      if (session.connectedRelayRttMs != null)
                        TonalBadge(
                          icon: Icons.cloud_done_rounded,
                          label:
                              '${session.connectedRelayRttMs!.toStringAsFixed(0)} ms',
                        ),
                    ],
                  ),
                ],
              ),
            ],
          ),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              FilledButton.icon(
                onPressed: onOpenLiveRoom,
                icon: const Icon(Icons.groups_rounded, size: 18),
                label: Text(s.t('回到房间', 'Open Room')),
              ),
              FilledButton.tonalIcon(
                onPressed: () => copyFriendlyInviteMessage(context, c),
                icon: const Icon(Icons.copy_rounded, size: 17),
                label: Text(s.t('复制邀请口令', 'Copy Invite')),
              ),
              OutlinedButton.icon(
                onPressed: c.busy ? null : () => c.stopSession(),
                icon: const Icon(Icons.stop_rounded, size: 17),
                label: Text(s.t('断开', 'Stop')),
              ),
            ],
          ),
        ],
      ),
    );
  }

  /// Bottom section: Saved Squad Rooms ("常用固定车队").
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
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            alignment: WrapAlignment.spaceBetween,
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(Icons.meeting_room_outlined, size: 19, color: cs.primary),
                  const SizedBox(width: 8),
                  Text(
                    s.t('常用车队 (${rooms.length})', 'Saved Squads (${rooms.length})'),
                    style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                  ),
                ],
              ),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  FilledButton.tonalIcon(
                    style: FilledButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                    ),
                    onPressed: c.coreConnected
                        ? () => showRoomEditorDialog(context, c)
                        : null,
                    icon: const Icon(Icons.add_rounded, size: 17),
                    label: Text(s.t('新建车队', 'New Squad')),
                  ),
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                    ),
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
                ],
              ),
            ],
          ),
          const SizedBox(height: 12),
          if (rooms.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 18),
              child: Center(
                child: Text(
                  s.t('暂无保存的车队，点上方「一键开房」即可开始！', 'No saved squads yet.'),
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
                    final isRunning = isSelected && snap.session.isConnected;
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
                      '正在联机中，点此卡片右下角「切换」可断开并切到该车队',
                      'Connected — click Switch to change squads',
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
                size: 18,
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
                backgroundColor: r.mode == 'tun'
                    ? cs.primaryContainer
                    : cs.surfaceContainerHighest,
                foregroundColor: r.mode == 'tun'
                    ? cs.onPrimaryContainer
                    : cs.onSurfaceVariant,
                label: r.mode == 'tun' ? 'TUN' : s.t('免权限', 'No-TUN'),
              ),
              TonalBadge(
                label: r.roomName,
              ),
            ],
          ),
          const SizedBox(height: 10),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              IconButton(
                tooltip: s.t('一键复制邀请口令', 'Copy Invite Message'),
                visualDensity: VisualDensity.compact,
                onPressed: !c.coreConnected
                    ? null
                    : () => copyFriendlyInviteMessage(context, c, roomId: r.id),
                icon: const Icon(Icons.copy_rounded, size: 18),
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
                            expectedMode: r.mode,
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
