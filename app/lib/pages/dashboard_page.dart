import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/tun_helper.dart';

bool _dashboardConnectDialogOpen = false;

/// MD3 Connect Lobby:
/// - Pairs with the persistent bottom-right Start/Stop capsule FAB
/// - Top slim status strip: node readiness + active game presets + TUN/No-VPN switch
/// - Balanced 2-column upper cards (Active Room / Live Status on left, Join Friend on right)
/// - Bottom: Saved Rooms grid (selecting any room targets the bottom-right FAB)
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

  String _presetName(String presetId) {
    final isZh = controller.strings.isZh;
    for (final p in controller.presets) {
      if (p.id == presetId) {
        return isZh ? p.nameZh : p.nameEn;
      }
    }
    return presetId;
  }

  @override
  Widget build(BuildContext context) {
    final snap = controller.snapshot;
    final session = snap.session;
    final s = controller.strings;
    final errorBannerLines = <String>[];
    final seenErrorKeys = <String>{};
    void appendSessionError(String sessionId, String label, String message) {
      final key = sessionId.isNotEmpty
          ? 'sid:$sessionId'
          : 'msg:$label\u0000$message';
      if (!seenErrorKeys.add(key)) return;
      final roomLabel = label.trim();
      errorBannerLines.add(
        roomLabel.isEmpty
            ? message
            : s.t('「$roomLabel」：$message', '"$roomLabel": $message'),
      );
    }

    for (final entry in snap.sessions) {
      final entrySession = entry.session;
      if (!entrySession.isError || entrySession.errorMessage == null) {
        continue;
      }
      final label = entry.label.isNotEmpty
          ? entry.label
          : (entrySession.label.isNotEmpty
              ? entrySession.label
              : entrySession.roomName);
      appendSessionError(
        entry.sessionId.isNotEmpty ? entry.sessionId : entrySession.sessionId,
        label,
        entrySession.errorMessage!,
      );
    }
    if (session.isError && session.errorMessage != null) {
      final label = session.label.isNotEmpty ? session.label : session.roomName;
      appendSessionError(session.sessionId, label, session.errorMessage!);
    }
    final hasErrorBanner = errorBannerLines.isNotEmpty;
    final errorBannerText = errorBannerLines.join('\n');

    return LayoutBuilder(
      builder: (ctx, box) {
        final isCompact = AppBreakpoints.isMobileWidth(box.maxWidth);
        final hPad = isCompact ? 14.0 : 24.0;
        // Centered maxWidth is 960px; only add FAB clearance when BOTH:
        // 1) right gutter could intersect the bottom-right capsule (~168px wide), AND
        // 2) actual content height is tall enough to reach the bottom FAB zone (avoids phantom scroll!).
        final contentWidth = (box.maxWidth - hPad * 2).clamp(0.0, 960.0);
        final twoCols = contentWidth >= 580;
        final rightGutter = (box.maxWidth - contentWidth) / 2;
        final hasRightSideBottomCard =
            snap.rooms.isNotEmpty && (!twoCols || snap.rooms.length.isEven);
        final anyConnected = snap.sessions.any((e) => e.session.isConnected) ||
            session.isConnected;
        final liveCount = snap.sessions.where((e) => e.session.isConnected).length;
        final heroHeight = anyConnected
            ? (liveCount >= 2 ? 104.0 + liveCount * 58.0 : 148.0)
            : (contentWidth >= 620 ? 196.0 : 340.0);
        final roomRows = snap.rooms.isEmpty
            ? 1
            : (twoCols ? (snap.rooms.length + 1) ~/ 2 : snap.rooms.length);
        final roomsSectionHeight = 92.0 + roomRows * 144.0;
        final estimatedHeight = 56.0 + 14.0 + heroHeight + 16.0 + roomsSectionHeight;
        final reachesFabZone = estimatedHeight > box.maxHeight - 86.0;
        final fabOverlapsContent =
            reachesFabZone && (isCompact || (rightGutter < 168 && hasRightSideBottomCard));
        final bottomPad = fabOverlapsContent ? 90.0 : 18.0;
        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(hPad, 8, hPad, bottomPad),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 960),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Md3FadeSlideReveal(
                    visible: hasErrorBanner,
                    child: hasErrorBanner
                        ? Padding(
                            padding: const EdgeInsets.only(bottom: 12),
                            child: _buildErrorBanner(
                              context,
                              errorBannerText,
                            ),
                          )
                        : const SizedBox.shrink(),
                  ),
                  Md3FadeSlideReveal(
                    visible: controller.shouldPromptNickname,
                    child: controller.shouldPromptNickname
                        ? Padding(
                            padding: const EdgeInsets.only(bottom: 12),
                            child: _buildNicknameNudgeBanner(context),
                          )
                        : const SizedBox.shrink(),
                  ),

                  // Row 1: Single-line readiness strip + TUN toggle
                  _buildCompactStatusStrip(context, snap),
                  const SizedBox(height: 14),

                  // Row 2: Idle 2-column Hero (Room + Join) or Connected full-width Live Card
                  _buildUpperHeroRow(context, snap),
                  const SizedBox(height: 16),

                  // Row 3: Saved Rooms grid
                  _buildSavedRoomsSection(context, snap),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildNicknameNudgeBanner(BuildContext context) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    final actions = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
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
          child: Text(s.t('暂不修改', 'Not now')),
        ),
        const SizedBox(width: 4),
        FilledButton.tonal(
          onPressed: () => showNicknameDialog(context, c),
          child: Text(s.t('设置昵称', 'Set Name')),
        ),
      ],
    );

    final isDark = Theme.of(context).brightness == Brightness.dark;
    return CommonCard(
      color: cs.secondaryContainer.withValues(alpha: isDark ? 0.34 : 0.55),
      borderColor: cs.primary.withValues(alpha: isDark ? 0.28 : 0.35),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isNarrow = box.maxWidth < 420;
          if (isNarrow) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Icon(Icons.badge_outlined, size: 20, color: cs.primary),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(
                        s.t(
                          '当前昵称「${c.settings.nickname}」，要修改吗？',
                          'Nickname is "${c.settings.nickname}". Change it?',
                        ),
                        style: tt.bodySmall?.copyWith(
                          color: cs.onSecondaryContainer,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                Align(alignment: Alignment.centerRight, child: actions),
              ],
            );
          }
          return Row(
            children: [
              Icon(Icons.badge_outlined, size: 20, color: cs.primary),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  s.t(
                    '当前昵称「${c.settings.nickname}」，改成方便好友辨认的名字？',
                    'Nickname is "${c.settings.nickname}". Change it to something friends recognize?',
                  ),
                  style: tt.bodySmall?.copyWith(
                    color: cs.onSecondaryContainer,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
              const SizedBox(width: 10),
              actions,
            ],
          );
        },
      ),
    );
  }

  Widget _buildErrorBanner(BuildContext context, String message) {
    final s = controller.strings;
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
          const SizedBox(width: 8),
          TextButton.icon(
            style: TextButton.styleFrom(
              foregroundColor: cs.onErrorContainer,
              visualDensity: VisualDensity.compact,
            ),
            onPressed: () async {
              final report =
                  controller.buildSanitizedDiagnosticLog(errorsOnly: true);
              await Clipboard.setData(ClipboardData(text: report));
              if (context.mounted) {
                context.showToast(
                  s.t('已复制脱敏错误日志', 'Sanitized error log copied'),
                );
              }
            },
            icon: const Icon(Icons.copy_rounded, size: 15),
            label: Text(s.t('复制错误', 'Copy Error')),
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
    final enabledList = snap.relays.where((r) => r.enabled).toList();
    final enabledNodes = enabledList.length;
    final reachableNodes =
        enabledList.where((r) => r.reachable == true).length;
    final probedNodes = enabledList.where((r) => r.reachable != null).length;
    final nodesOk = reachableNodes > 0;
    final allUnreachable =
        enabledNodes > 0 && probedNodes == enabledNodes && !nodesOk;
    final partialUnreachable =
        enabledNodes > 0 && probedNodes > 0 && probedNodes < enabledNodes && !nodesOk;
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
                      : (allUnreachable
                          ? Icons.cloud_off_rounded
                          : (partialUnreachable
                              ? Icons.warning_amber_rounded
                              : (enabledNodes == 0
                                  ? Icons.cloud_queue_rounded
                                  : Icons.speed_rounded))),
                  backgroundColor: nodesOk
                      ? cs.primaryContainer
                      : (allUnreachable
                          ? cs.errorContainer
                          : (partialUnreachable
                              ? cs.tertiaryContainer
                              : cs.surfaceContainerHighest)),
                  foregroundColor: nodesOk
                      ? cs.onPrimaryContainer
                      : (allUnreachable
                          ? cs.onErrorContainer
                          : (partialUnreachable
                              ? cs.onTertiaryContainer
                              : cs.onSurfaceVariant)),
                  label: nodesOk
                      ? s.t(
                          '$reachableNodes/$enabledNodes 节点可用',
                          '$reachableNodes/$enabledNodes nodes ready',
                        )
                      : (enabledNodes == 0
                          ? s.t('未启用节点', 'No nodes enabled')
                          : (allUnreachable
                              ? s.t(
                                  '0/$enabledNodes 节点可用',
                                  '0/$enabledNodes ready',
                                )
                              : (partialUnreachable
                                  ? s.t(
                                      '0/$probedNodes 已测节点可用',
                                      '0/$probedNodes tested ok',
                                    )
                                  : s.t('节点待测速', 'Nodes unprobed')))),
                ),
              ),
              if (activePresets.isNotEmpty)
                InkWell(
                  borderRadius: BorderRadius.circular(999),
                  onTap: onOpenGames,
                  child: TonalBadge(
                    icon: Icons.widgets_outlined,
                    label: activePresets.length == 1
                        ? (s.isZh
                            ? activePresets.first.nameZh
                            : activePresets.first.nameEn)
                        : s.t(
                            '已启用 ${activePresets.length} 个应用预设',
                            '${activePresets.length} app presets',
                          ),
                  ),
                ),
            ],
          ),
          Tooltip(
            message: tunOn
                ? s.t('TUN：虚拟局域网直连', 'TUN: Direct virtual LAN')
                : (Platform.isAndroid
                    ? s.t('免 VPN：按端口转发', 'No-VPN: Port forwarding')
                    : s.t('免权限：按端口转发', 'No-TUN: Port forwarding')),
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
                  MediaQuery.sizeOf(context).width < 420
                      ? (tunOn
                          ? 'TUN'
                          : (Platform.isAndroid
                              ? s.t('免 VPN', 'No-VPN')
                              : s.t('免权限', 'No-TUN')))
                      : (tunOn
                          ? s.t('TUN 模式', 'TUN Mode')
                          : (Platform.isAndroid
                              ? s.t('免 VPN 模式', 'No-VPN Mode')
                              : s.t('免权限模式', 'No-TUN Mode'))),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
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
    );
  }

  /// Upper hero section:
  /// - When disconnected: balanced 2-column row (Selected Room on left, Join Friend on right)
  /// - When connected: clean full-width Live Overview card (lists ALL live rooms in multi-connect!)
  Widget _buildUpperHeroRow(BuildContext context, AppSnapshot snap) {
    final anyConnected = snap.sessions.any((e) => e.session.isConnected) ||
        snap.session.isConnected;
    if (anyConnected) {
      return _buildLiveOverviewCard(context, snap);
    }

    final leftCard = _buildSelectedRoomCard(context, snap);
    final rightCard = _buildJoinFriendCard(context);

    return LayoutBuilder(
      builder: (ctx, box) {
        if (box.maxWidth >= 620) {
          return IntrinsicHeight(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(flex: 6, child: leftCard),
                const SizedBox(width: 14),
                Expanded(flex: 5, child: rightCard),
              ],
            ),
          );
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            leftCard,
            const SizedBox(height: 12),
            rightCard,
          ],
        );
      },
    );
  }

  /// Disconnected Left Card: Selected Room summary (started via the persistent bottom-right FAB).
  Widget _buildSelectedRoomCard(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final active = c.activeRoom;
    final activeRunning = active != null &&
        (snap.isRoomRunning(active) || snap.isRoomStarting(active));

    return CommonCard(
      selected: true,
      color: cs.primaryContainer.withValues(alpha: 0.30),
      padding: const EdgeInsets.all(18),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Container(
                    width: 40,
                    height: 40,
                    decoration: BoxDecoration(
                      color: cs.primary,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Icon(
                      active?.role == 'client'
                          ? Icons.login_rounded
                          : Icons.meeting_room_rounded,
                      size: 21,
                      color: cs.onPrimary,
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          active?.label ?? s.t('临时房间', 'Quick Room'),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: tt.titleMedium?.copyWith(
                            fontSize: 16,
                            height: 1.2,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        const SizedBox(height: 5),
                        Row(
                          children: [
                            if (active != null) ...[
                              Icon(
                                Icons.tag_rounded,
                                size: 13.5,
                                color: cs.primary,
                              ),
                              const SizedBox(width: 4),
                            ],
                            Expanded(
                              child: Text(
                                active != null
                                    ? active.roomName
                                    : s.t(
                                        '暂无常用房间',
                                        'No saved rooms',
                                      ),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: tt.labelMedium?.copyWith(
                                  fontSize: 13,
                                  height: 1.25,
                                  fontWeight: active != null
                                      ? FontWeight.w600
                                      : FontWeight.w500,
                                  color: active != null
                                      ? cs.onSurface
                                      : cs.onSurfaceVariant,
                                  fontFeatures: kTabularFigures,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                  if (active != null) ...[
                    IconButton(
                      tooltip: s.t('复制邀请口令', 'Copy Invite Code'),
                      visualDensity: VisualDensity.compact,
                      onPressed: c.coreConnected
                          ? () => copyFriendlyInviteMessage(
                                context,
                                c,
                                roomId: active.id,
                              )
                          : null,
                      icon: const Icon(Icons.copy_rounded, size: 18),
                    ),
                    IconButton(
                      tooltip: activeRunning
                          ? s.t('停止联机后可编辑', 'Stop to edit')
                          : s.t('编辑房间', 'Edit Room'),
                      visualDensity: VisualDensity.compact,
                      onPressed: (c.coreConnected && !activeRunning)
                          ? () => showRoomEditorDialog(context, c, existing: active)
                          : null,
                      icon: const Icon(Icons.edit_outlined, size: 18),
                    ),
                  ],
                ],
              ),
              if (active != null) ...[
                const SizedBox(height: 12),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    TonalBadge(
                      backgroundColor: cs.primaryContainer,
                      foregroundColor: cs.onPrimaryContainer,
                      label: active.role == 'host'
                          ? s.t('房主', 'Host')
                          : s.t('加入方', 'Guest'),
                    ),
                    TonalBadge(
                      label: active.mode == 'tun'
                          ? 'TUN'
                          : (Platform.isAndroid
                              ? s.t('免 VPN', 'No-VPN')
                              : s.t('免权限', 'No-TUN')),
                    ),
                    for (final pid in active.gamePresets.take(3))
                      TonalBadge(
                        icon: Icons.widgets_outlined,
                        label: _presetName(pid),
                      ),
                  ],
                ),
              ],
            ],
          ),
          Padding(
            padding: const EdgeInsets.only(top: 14),
            child: Row(
              children: [
                Icon(
                  Icons.south_east_rounded,
                  size: 15,
                  color: cs.primary,
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    s.t(
                      '就绪，可随时启动联机',
                      'Ready to connect',
                    ),
                    style: tt.bodySmall?.copyWith(
                      color: cs.onSurfaceVariant,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  /// Connected Hero Card: Live session status — lists ALL connected rooms in multi-connect mode,
  /// or shows a single compact overview card when 1 room is connected.
  Widget _buildLiveOverviewCard(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final liveSessions =
        snap.sessions.where((e) => e.session.isActive).toList();
    final isMultiLive = liveSessions.length >= 2;
    final focusedId = snap.focusedSessionId ?? session.sessionId;

    Widget buildIpChip(String ip, {bool prominent = false}) {
      final isDark = Theme.of(context).brightness == Brightness.dark;
      return Material(
        color: prominent
            ? cs.primaryContainer.withValues(alpha: isDark ? 0.55 : 0.72)
            : cs.surfaceContainerLowest,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(prominent ? 12 : 999),
          side: BorderSide(
            color: cs.primary.withValues(
              alpha: prominent
                  ? (isDark ? 0.40 : 0.48)
                  : (isDark ? 0.28 : 0.35),
            ),
          ),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () async {
            await Clipboard.setData(ClipboardData(text: ip));
            if (context.mounted) {
              context.showToast(s.t('已复制 $ip', 'Copied $ip'));
            }
          },
          child: Padding(
            padding: prominent
                ? EdgeInsets.fromLTRB(
                    12,
                    6,
                    11,
                    6 + kWindowsCjkButtonBottomLift,
                  )
                : EdgeInsets.fromLTRB(
                    10,
                    4.5,
                    10,
                    4.5 + kWindowsCjkButtonBottomLift,
                  ),
            child: FittedBox(
              fit: BoxFit.scaleDown,
              alignment: Alignment.centerLeft,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (prominent) ...[
                    Text(
                      'IP ',
                      style: tt.labelSmall?.copyWith(
                        color: cs.onPrimaryContainer.withValues(alpha: 0.75),
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                  Text(
                    ip,
                    style:
                        (prominent ? tt.titleSmall : tt.labelMedium)?.copyWith(
                      fontSize: prominent ? 15.5 : 13,
                      color: prominent ? cs.onPrimaryContainer : cs.primary,
                      fontWeight: FontWeight.w800,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                  SizedBox(width: prominent ? 6 : 5),
                  Icon(
                    Icons.copy_rounded,
                    size: prominent ? 15 : 13.5,
                    color: cs.primary,
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    }

    if (isMultiLive) {
      return CommonCard(
        selected: true,
        color: cs.primaryContainer.withValues(alpha: 0.36),
        padding: const EdgeInsets.all(18),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Md3PulseDot(active: true, color: cs.primary, size: 10),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    s.t(
                      '正在联机 · ${liveSessions.length} 个房间',
                      'Live · ${liveSessions.length} rooms',
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: tt.titleMedium?.copyWith(
                      fontWeight: FontWeight.w700,
                      color: cs.primary,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                TextButton(
                  style: TextButton.styleFrom(
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 34),
                    padding: lanLinkButtonPadding(horizontal: 10),
                    foregroundColor: cs.error,
                  ),
                  onPressed: c.busy
                      ? null
                      : () async {
                          try {
                            await c.stopSession(stopAll: true);
                          } catch (e) {
                            if (context.mounted) context.showToast(e.toString());
                          }
                        },
                  child: Text(s.t('全部断开', 'Disconnect All')),
                ),
              ],
            ),
            const SizedBox(height: 12),
            for (var i = 0; i < liveSessions.length; i++) ...[
              if (i > 0) const SizedBox(height: 8),
              Builder(
                builder: (ctx) {
                  final entry = liveSessions[i];
                  final es = entry.session;
                  final isFocused = entry.sessionId == focusedId;
                  final entryLabel = entry.label.isNotEmpty
                      ? entry.label
                      : es.roomName;
                  final entryIp = es.role == 'host'
                      ? (es.virtualIp.isNotEmpty ? es.virtualIp : '10.144.144.1')
                      : (es.mode == 'tun'
                          ? (es.hostVirtualIp.isNotEmpty
                              ? es.hostVirtualIp
                              : '10.144.144.1')
                          : '127.0.0.1');
                  final entryPlayers = entry.playerPeers.length;
                  return Material(
                    color: isFocused
                        ? cs.surfaceContainerLowest
                        : cs.surfaceContainerLow.withValues(alpha: 0.78),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                      side: BorderSide(
                        color: isFocused
                            ? cs.primary.withValues(
                                alpha: Theme.of(context).brightness ==
                                        Brightness.dark
                                    ? 0.32
                                    : 0.45,
                              )
                            : cs.outlineVariant.withValues(
                                alpha: Theme.of(context).brightness ==
                                        Brightness.dark
                                    ? 0.72
                                    : 0.4,
                              ),
                      ),
                    ),
                    clipBehavior: Clip.antiAlias,
                    child: InkWell(
                      onTap: () async {
                        if (!isFocused) {
                          try {
                            await c.focusSession(entry.sessionId);
                          } catch (_) {}
                        }
                        if (!context.mounted) return;
                        onOpenLiveRoom();
                      },
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 12,
                          vertical: 9,
                        ),
                        child: Row(
                          children: [
                            Container(
                              width: 8,
                              height: 8,
                              decoration: BoxDecoration(
                                shape: BoxShape.circle,
                                color: es.isConnected
                                    ? (Theme.of(context).brightness ==
                                            Brightness.dark
                                        ? const Color(0xFF3FB978)
                                        : const Color(0xFF22C55E))
                                    : cs.tertiary,
                              ),
                            ),
                            const SizedBox(width: 9),
                            Expanded(
                              child: Wrap(
                                spacing: 8,
                                runSpacing: 4,
                                crossAxisAlignment: WrapCrossAlignment.center,
                                children: [
                                  Text(
                                    entryLabel,
                                    style: tt.titleSmall?.copyWith(
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                  if (isFocused)
                                    TonalBadge(
                                      icon: Icons.radio_button_checked_rounded,
                                      backgroundColor: cs.primaryContainer,
                                      foregroundColor: cs.onPrimaryContainer,
                                      label: s.t('当前', 'Active'),
                                    ),
                                  TonalBadge(
                                    label: s.t(
                                      '$entryPlayers 人在线',
                                      '$entryPlayers online',
                                    ),
                                  ),
                                  TonalBadge(
                                    label: es.mode == 'tun'
                                        ? 'TUN'
                                        : (Platform.isAndroid
                                            ? s.t('免 VPN', 'No-VPN')
                                            : s.t('免权限', 'No-TUN')),
                                  ),
                                ],
                              ),
                            ),
                            const SizedBox(width: 8),
                            buildIpChip(entryIp),
                            const SizedBox(width: 4),
                            IconButton(
                              tooltip: s.t('断开此房间', 'Disconnect Room'),
                              visualDensity: VisualDensity.compact,
                              constraints: const BoxConstraints.tightFor(
                                width: 32,
                                height: 32,
                              ),
                              padding: EdgeInsets.zero,
                              onPressed: c.busy
                                  ? null
                                  : () async {
                                      try {
                                        await c.stopSession(
                                          sessionId: entry.sessionId,
                                        );
                                      } catch (e) {
                                        if (context.mounted) {
                                          context.showToast(e.toString());
                                        }
                                      }
                                    },
                              icon: Icon(
                                Icons.close_rounded,
                                size: 17,
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  );
                },
              ),
            ],
            Padding(
              padding: const EdgeInsets.only(top: 14),
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 40),
                      padding: lanLinkButtonPadding(
                        horizontal: 16,
                        hasIcon: true,
                      ),
                    ),
                    onPressed: onOpenLiveRoom,
                    icon: const Icon(Icons.groups_rounded, size: 17),
                    label: Text(s.t('进入房间', 'Open Room')),
                  ),
                  FilledButton.tonalIcon(
                    style: FilledButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 40),
                      padding: lanLinkButtonPadding(
                        horizontal: 16,
                        hasIcon: true,
                      ),
                    ),
                    onPressed: () => copyFriendlyInviteMessage(context, c),
                    icon: const Icon(Icons.copy_rounded, size: 16),
                    label: Text(s.t('复制邀请口令', 'Copy Invite Code')),
                  ),
                ],
              ),
            ),
          ],
        ),
      );
    }

    final roomLabel = snap.runningSavedRoom?.label ??
        s.t('临时房间 · ${session.roomName}', 'Quick Room · ${session.roomName}');
    final playerCount = snap.playerPeers.length;
    final hostIp = session.role == 'host'
        ? (session.virtualIp.isNotEmpty ? session.virtualIp : '10.144.144.1')
        : (session.mode == 'tun'
            ? (session.hostVirtualIp.isNotEmpty
                ? session.hostVirtualIp
                : '10.144.144.1')
            : '127.0.0.1');

    final hostIpBadge = buildIpChip(hostIp, prominent: true);

    return CommonCard(
      selected: true,
      color: cs.primaryContainer.withValues(alpha: 0.38),
      padding: const EdgeInsets.all(18),
      child: LayoutBuilder(
        builder: (ctx, cardBox) {
          final stackIpBadge = cardBox.maxWidth < 340;
          return Column(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Md3PulseDot(active: true, color: cs.primary, size: 10),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Text(
                          s.t('正在联机 · $roomLabel', 'Live · $roomLabel'),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: tt.titleMedium?.copyWith(
                            fontWeight: FontWeight.w700,
                            color: cs.primary,
                          ),
                        ),
                      ),
                      if (!stackIpBadge) ...[
                        const SizedBox(width: 8),
                        hostIpBadge,
                      ],
                    ],
                  ),
                  const SizedBox(height: 12),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      if (stackIpBadge) hostIpBadge,
                      TonalBadge(
                        icon: Icons.groups_rounded,
                        backgroundColor: cs.primaryContainer,
                        foregroundColor: cs.onPrimaryContainer,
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
              Padding(
                padding: const EdgeInsets.only(top: 14),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    FilledButton.icon(
                      style: FilledButton.styleFrom(
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        minimumSize: const Size(0, 40),
                        padding: lanLinkButtonPadding(
                          horizontal: 16,
                          hasIcon: true,
                        ),
                      ),
                      onPressed: onOpenLiveRoom,
                      icon: const Icon(Icons.groups_rounded, size: 17),
                      label: Text(s.t('进入房间', 'Open Room')),
                    ),
                    FilledButton.tonalIcon(
                      style: FilledButton.styleFrom(
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        minimumSize: const Size(0, 40),
                        padding: lanLinkButtonPadding(
                          horizontal: 16,
                          hasIcon: true,
                        ),
                      ),
                      onPressed: () => copyFriendlyInviteMessage(context, c),
                      icon: const Icon(Icons.copy_rounded, size: 16),
                      label: Text(s.t('复制邀请口令', 'Copy Invite Code')),
                    ),
                  ],
                ),
              ),
            ],
          );
        },
      ),
    );
  }

  /// Right Card: 1-click join a friend's room via invite code.
  Widget _buildJoinFriendCard(BuildContext context) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;

    return CommonCard(
      color: cs.secondaryContainer.withValues(alpha: isDark ? 0.24 : 0.34),
      padding: const EdgeInsets.all(18),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Container(
                    width: 40,
                    height: 40,
                    decoration: BoxDecoration(
                      color: cs.secondary,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Icon(
                      Icons.group_add_rounded,
                      size: 21,
                      color: cs.onSecondary,
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          s.t('加入好友房间', 'Join a Friend'),
                          style: tt.titleMedium?.copyWith(
                            fontSize: 16,
                            height: 1.2,
                            fontWeight: FontWeight.w700,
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
                  '粘贴好友发来的邀请口令即可加入，可随时收藏为常用房间',
                  'Paste a friend\'s invite code to join; bookmark it anytime',
                ),
                style: tt.bodySmall?.copyWith(
                  color: cs.onSurfaceVariant,
                  height: 1.45,
                ),
              ),
            ],
          ),
          Padding(
            padding: const EdgeInsets.only(top: 14),
            child: SizedBox(
              width: double.infinity,
              child: FilledButton.tonalIcon(
                style: FilledButton.styleFrom(
                  minimumSize: const Size(0, 42),
                  padding: lanLinkButtonPadding(horizontal: 16, hasIcon: true),
                ),
                onPressed: c.coreConnected
                    ? () => joinFriendOneClick(context, c)
                    : null,
                icon: const Icon(Icons.content_paste_go_rounded, size: 18),
                label: Text(
                  s.t('粘贴口令加入', 'Paste Invite Code & Join'),
                  style: const TextStyle(fontWeight: FontWeight.w700),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  /// Bottom section: Saved Rooms ("常用房间").
  Widget _buildSavedRoomsSection(BuildContext context, AppSnapshot snap) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final rooms = snap.rooms;
    final activeId = snap.activeRoom?.id;

    final newRoomBtn = FilledButton.tonalIcon(
      style: FilledButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 40),
        padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
      ),
      onPressed: c.coreConnected ? () => showRoomEditorDialog(context, c) : null,
      icon: const Icon(Icons.add_rounded, size: 18),
      label: Text(
        s.t('新建房间', 'New Room'),
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.ellipsis,
      ),
    );

    final anyActiveNow =
        snap.activeSessionCount > 0 || snap.session.isActive;
    final canMultiNow = snap.supportsMultiSession;

    final quickTempBtn = OutlinedButton.icon(
      style: OutlinedButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 40),
        padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
      ),
      onPressed: (c.coreConnected && !c.busy)
          ? () async {
              var concurrent = false;
              if (anyActiveNow && canMultiNow) {
                final choice = await showMd3Dialog<String>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    icon: const Icon(Icons.bolt_rounded),
                    title: Text(s.t('开启临时房间', 'Start Quick Room')),
                    content: SizedBox(
                      width: responsiveDialogWidth(ctx, 460),
                      child: Text(
                        s.t(
                          '保留当前房间并多连一个临时房间，或断开后切换？',
                          'Keep current room(s) and add a temporary room concurrently, or disconnect and switch.',
                        ),
                      ),
                    ),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.pop(ctx, 'cancel'),
                        child: Text(s.t('取消', 'Cancel')),
                      ),
                      OutlinedButton(
                        onPressed: () => Navigator.pop(ctx, 'replace'),
                        child: Text(s.t('断开并切换', 'Disconnect & Switch')),
                      ),
                      FilledButton(
                        onPressed: () => Navigator.pop(ctx, 'concurrent'),
                        child: Text(s.t('同时连接', 'Multi-Connect')),
                      ),
                    ],
                  ),
                );
                if (choice == null || choice == 'cancel' || !context.mounted) {
                  return;
                }
                concurrent = choice == 'concurrent';
              } else if (anyActiveNow) {
                final choice = await showMd3Dialog<String>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    icon: const Icon(Icons.bolt_rounded),
                    title: Text(s.t('切换到临时房间？', 'Switch to Quick Room?')),
                    content: SizedBox(
                      width: responsiveDialogWidth(ctx, 460),
                      child: Text(
                        s.t(
                          '将断开当前正在连接的房间。',
                          'This will disconnect the currently connected room.',
                        ),
                      ),
                    ),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.pop(ctx, 'cancel'),
                        child: Text(s.t('取消', 'Cancel')),
                      ),
                      OutlinedButton(
                        onPressed: () => Navigator.pop(ctx, 'switch'),
                        child: Text(s.t('断开并切换', 'Disconnect & Switch')),
                      ),
                    ],
                  ),
                );
                if (choice != 'switch' || !context.mounted) return;
              }
              try {
                final resolved = await resolveElevatedModeForTemporarySession(
                  context,
                  c,
                  desiredMode: c.isTunEnabled ? 'tun' : 'no_tun',
                  preserveRunningSessions: concurrent,
                );
                if (resolved == null) return;
                await c.startQuickTemporaryHost(
                  mode: resolved,
                  concurrent: concurrent,
                );
                if (context.mounted) {
                  context.showToast(
                    s.t(
                      '已开启临时房间',
                      'Quick room started',
                    ),
                  );
                }
              } catch (e) {
                if (context.mounted) {
                  context.showToast(e.toString());
                }
              }
            }
          : null,
      icon: const Icon(Icons.bolt_rounded, size: 18),
      label: Text(
        s.t('临时房间', 'Quick Room'),
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.ellipsis,
      ),
    );

    return CommonCard(
      padding: const EdgeInsets.all(18),
      child: LayoutBuilder(
        builder: (ctx, sectionBox) {
        final isNarrow = AppBreakpoints.isCompactToolbar(sectionBox.maxWidth);
        final header = isNarrow
            ? Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      Icon(
                        Icons.meeting_room_outlined,
                        size: 21,
                        color: cs.primary,
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Row(
                          children: [
                            Flexible(
                              child: Text(
                                s.t('常用房间', 'Saved Rooms'),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: tt.titleMedium?.copyWith(
                                  fontSize: 17,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            TonalBadge(label: '${rooms.length}'),
                          ],
                        ),
                      ),
                      if (anyActiveNow)
                        IconButton.outlined(
                          tooltip: s.t('粘贴口令加入', 'Paste Invite Code'),
                          visualDensity: VisualDensity.compact,
                          onPressed: c.coreConnected
                              ? () => joinFriendOneClick(context, c)
                              : null,
                          icon: const Icon(
                            Icons.content_paste_go_rounded,
                            size: 17,
                          ),
                        ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      Expanded(child: newRoomBtn),
                      const SizedBox(width: 8),
                      Expanded(child: quickTempBtn),
                    ],
                  ),
                ],
              )
            : Wrap(
                spacing: 10,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                alignment: WrapAlignment.spaceBetween,
                children: [
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(
                        Icons.meeting_room_outlined,
                        size: 21,
                        color: cs.primary,
                      ),
                      const SizedBox(width: 8),
                      Text(
                        s.t('常用房间', 'Saved Rooms'),
                        style: tt.titleMedium?.copyWith(
                          fontSize: 17,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const SizedBox(width: 8),
                      TonalBadge(label: '${rooms.length}'),
                    ],
                  ),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      if (anyActiveNow)
                        OutlinedButton.icon(
                          style: OutlinedButton.styleFrom(
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            minimumSize: const Size(0, 40),
                            padding: lanLinkButtonPadding(
                              horizontal: 15,
                              hasIcon: true,
                            ),
                          ),
                          onPressed: c.coreConnected
                              ? () => joinFriendOneClick(context, c)
                              : null,
                          icon: const Icon(
                            Icons.content_paste_go_rounded,
                            size: 18,
                          ),
                          label: Text(s.t('粘贴口令', 'Paste Invite Code')),
                        ),
                      newRoomBtn,
                      quickTempBtn,
                    ],
                  ),
                ],
              );
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            header,
            const SizedBox(height: 14),
            if (rooms.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 22),
                child: Center(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(
                        Icons.meeting_room_outlined,
                        size: 32,
                        color: cs.onSurfaceVariant,
                      ),
                      const SizedBox(height: 8),
                      Text(
                        s.t('暂无常用房间', 'No saved rooms'),
                        style: tt.titleSmall?.copyWith(
                          fontWeight: FontWeight.w600,
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                      const SizedBox(height: 4),
                      Text(
                        s.t(
                          '点击「新建房间」，或粘贴好友口令加入',
                          'Tap New Room, or paste an invite code to join',
                        ),
                        textAlign: TextAlign.center,
                        style: tt.bodySmall?.copyWith(
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ),
                ),
              )
            else
              LayoutBuilder(
                builder: (ctx, box) {
                  final twoCols = box.maxWidth >= 580;
                  Widget buildCardFor(RoomProfile r) {
                    final isSelected = r.id == activeId;
                    final runningEntry = snap.findRunningSessionForRoom(r);
                    final isRunning = snap.isRoomRunning(r);
                    final isStarting = snap.isRoomStarting(r);
                    return _buildRoomCard(
                      context,
                      r,
                      isSelected: isSelected,
                      isRunning: isRunning,
                      isStarting: isStarting,
                      runningSessionId: runningEntry?.sessionId,
                    );
                  }

                  if (!twoCols) {
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (var i = 0; i < rooms.length; i++) ...[
                          if (i > 0) const SizedBox(height: 12),
                          buildCardFor(rooms[i]),
                        ],
                      ],
                    );
                  }
                  final rowCount = (rooms.length + 1) ~/ 2;
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      for (var row = 0; row < rowCount; row++) ...[
                        if (row > 0) const SizedBox(height: 12),
                        IntrinsicHeight(
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              Expanded(child: buildCardFor(rooms[row * 2])),
                              const SizedBox(width: 12),
                              Expanded(
                                child: (row * 2 + 1 < rooms.length)
                                    ? buildCardFor(rooms[row * 2 + 1])
                                    : const SizedBox.shrink(),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ],
                  );
                },
              ),
          ],
        );
      },
    ),
    );
  }

  Widget _buildRoomCard(
    BuildContext context,
    RoomProfile r, {
    required bool isSelected,
    required bool isRunning,
    required bool isStarting,
    String? runningSessionId,
  }) {
    final c = controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final anyConnected = c.snapshot.sessions.any((e) => e.session.isConnected) ||
        c.snapshot.session.isConnected;
    final anySessionActive =
        c.snapshot.activeSessionCount > 0 || c.snapshot.session.isActive;
    final canMultiConnect = c.snapshot.supportsMultiSession;
    final isLocked = isRunning || isStarting;

    Future<void> triggerConnectOrSwitch() async {
      if (!c.coreConnected || c.busy || isStarting || _dashboardConnectDialogOpen) {
        return;
      }
      if (isRunning) {
        if (runningSessionId != null &&
            runningSessionId.isNotEmpty &&
            runningSessionId != c.snapshot.focusedSessionId) {
          try {
            await c.focusSession(runningSessionId);
          } catch (_) {}
        }
        if (!context.mounted) return;
        onOpenLiveRoom();
        return;
      }
      var concurrent = false;
      if (anySessionActive) {
        _dashboardConnectDialogOpen = true;
        final String? choice;
        try {
          choice = await showMd3Dialog<String>(
          context: context,
          builder: (ctx) => AlertDialog(
            icon: Icon(
              canMultiConnect
                  ? Icons.hub_outlined
                  : Icons.swap_horiz_rounded,
            ),
            title: Text(
              canMultiConnect
                  ? s.t('连接「${r.label}」', 'Connect "${r.label}"')
                  : s.t('切换到「${r.label}」？', 'Switch to "${r.label}"?'),
            ),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 460),
              child: Text(
                canMultiConnect
                    ? s.t(
                        '保留当前房间并多连「${r.label}」，或断开后切换？',
                        'Keep current room(s) and connect "${r.label}" concurrently, or disconnect and switch.',
                      )
                    : s.t(
                        '将断开当前房间并启动「${r.label}」。',
                        'Will disconnect current room and start "${r.label}".',
                      ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(ctx, 'cancel'),
                child: Text(s.t('取消', 'Cancel')),
              ),
              if (canMultiConnect)
                OutlinedButton(
                  onPressed: () => Navigator.pop(ctx, 'replace'),
                  child: Text(s.t('断开并切换', 'Disconnect & Switch')),
                ),
              FilledButton(
                onPressed: () => Navigator.pop(
                  ctx,
                  canMultiConnect ? 'concurrent' : 'replace',
                ),
                child: Text(
                  canMultiConnect
                      ? s.t('同时连接', 'Multi-Connect')
                      : s.t('断开并切换', 'Disconnect & Switch'),
                ),
              ),
            ],
          ),
        );
        } finally {
          _dashboardConnectDialogOpen = false;
        }
        if (choice == null || choice == 'cancel' || !context.mounted) {
          return;
        }
        if (!c.coreConnected || c.busy) return;
        concurrent = choice == 'concurrent';
      }
      try {
        await c.selectRoom(r.id);
        if (!context.mounted) return;
        final ready = await ensureCoreElevatedForRoom(
          context,
          c,
          roomId: r.id,
          expectedMode: r.mode,
          preserveRunningSessions: concurrent,
        );
        if (!ready) return;
        await c.startActiveRoom(
          roomId: r.id,
          concurrent: concurrent,
        );
      } catch (e) {
        if (context.mounted) context.showToast(e.toString());
      }
    }

    // While connected, highlight ONLY actually-running room(s) so unstarted cards never look
    // falsely "selected" in blue; clicking an unstarted card directly opens the Connect/Switch dialog.
    final showCardSelected = anyConnected ? isRunning : isSelected;
    final mutedActionColor = cs.onSurfaceVariant.withValues(alpha: 0.78);

    return CommonCard(
      selected: showCardSelected,
      color: showCardSelected ? null : cs.surfaceContainerLow,
      padding: const EdgeInsets.all(14),
      onTap: anyConnected
          ? triggerConnectOrSwitch
          : (anySessionActive ? null : () => c.selectRoom(r.id)),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              // Fixed 26px header row guarantees zero vertical height jump when the "运行中" badge appears.
              SizedBox(
                height: 26,
                child: Row(
                  children: [
                    if (!anyConnected) ...[
                      Icon(
                        isSelected
                            ? Icons.radio_button_checked_rounded
                            : Icons.radio_button_unchecked_rounded,
                        size: 18,
                        color: isSelected ? cs.primary : cs.onSurfaceVariant,
                      ),
                      const SizedBox(width: 8),
                    ],
                    Expanded(
                      child: Text(
                        r.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w700),
                      ),
                    ),
                    if (isRunning) ...[
                      const SizedBox(width: 6),
                      TonalBadge(
                        label: s.t('运行中', 'Live'),
                        backgroundColor: cs.primaryContainer,
                        foregroundColor: cs.onPrimaryContainer,
                      ),
                    ],
                  ],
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
                        : s.t('加入方', 'Guest'),
                  ),
                  TonalBadge(
                    label: r.mode == 'tun'
                        ? 'TUN'
                        : (Platform.isAndroid
                            ? s.t('免 VPN', 'No-VPN')
                            : s.t('免权限', 'No-TUN')),
                  ),
                  TonalBadge(label: r.roomName),
                  if (r.broadcastRelay)
                    TonalBadge(
                      icon: Icons.campaign_outlined,
                      label: s.t('广播', 'Broadcast'),
                    ),
                  if (r.civ6Addon)
                    TonalBadge(
                      icon: Icons.extension_outlined,
                      label: s.t('文明 6', 'Civ VI'),
                    ),
                  for (final pid in r.gamePresets.take(2))
                    TonalBadge(
                      icon: Icons.widgets_outlined,
                      label: _presetName(pid),
                    ),
                ],
              ),
            ],
          ),
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Builder(
              builder: (ctx) {
                final isCompactCard =
                    AppBreakpoints.isCompactToolbar(MediaQuery.sizeOf(ctx).width);
                Future<void> onDeleteRoom() async {
                  final confirmed = await showMd3ConfirmDeleteDialog(
                    context: context,
                    title: s.t('删除「${r.label}」？', 'Delete "${r.label}"?'),
                    message: s.t(
                      '此操作无法撤销，房间口令将同时失效。',
                      'This cannot be undone. The room invite code will also become invalid.',
                    ),
                    confirmLabel: s.t('删除', 'Delete'),
                    cancelLabel: s.t('取消', 'Cancel'),
                  );
                  if (!confirmed || !context.mounted) return;
                  try {
                    await c.deleteRoom(r.id);
                  } catch (e) {
                    if (context.mounted) context.showToast(e.toString());
                  }
                }

                Future<void> onRotateSecret() =>
                    confirmAndRotateRoomSecret(
                      context,
                      c,
                      roomId: r.id,
                      roomLabel: r.label,
                      isLive: isRunning,
                      copyToClipboard: true,
                    );

                return Row(
                  children: [
                    IconButton(
                      tooltip: s.t('复制邀请口令', 'Copy Invite Code'),
                      padding: EdgeInsets.zero,
                      constraints: BoxConstraints.tightFor(
                        width: isCompactCard ? 38 : 34,
                        height: isCompactCard ? 38 : 34,
                      ),
                      style: IconButton.styleFrom(
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        foregroundColor: mutedActionColor,
                      ),
                      onPressed: c.coreConnected
                          ? () => copyFriendlyInviteMessage(
                                context,
                                c,
                                roomId: r.id,
                              )
                          : null,
                      icon: Icon(
                        Icons.copy_rounded,
                        size: isCompactCard ? 18 : 17,
                      ),
                    ),
                    if (isCompactCard) ...[
                      const SizedBox(width: 4),
                      PopupMenuButton<String>(
                        tooltip: s.t('更多操作', 'More'),
                        padding: EdgeInsets.zero,
                        style: const ButtonStyle(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          minimumSize: WidgetStatePropertyAll(Size(38, 38)),
                          fixedSize: WidgetStatePropertyAll(Size(38, 38)),
                        ),
                        icon: Icon(
                          Icons.more_horiz_rounded,
                          size: 20,
                          color: mutedActionColor,
                        ),
                        onSelected: (action) {
                          if (action == 'edit') {
                            showRoomEditorDialog(context, c, existing: r);
                          } else if (action == 'rotate_secret') {
                            onRotateSecret();
                          } else if (action == 'delete') {
                            onDeleteRoom();
                          }
                        },
                        itemBuilder: (_) => [
                          PopupMenuItem<String>(
                            value: 'edit',
                            enabled: c.coreConnected && !isLocked,
                            child: Row(
                              children: [
                                const Icon(Icons.edit_outlined, size: 18),
                                const SizedBox(width: 10),
                                Text(
                                  isLocked
                                      ? s.t('停止联机后可编辑', 'Stop to edit')
                                      : s.t('编辑房间', 'Edit Room'),
                                ),
                              ],
                            ),
                          ),
                          PopupMenuItem<String>(
                            value: 'rotate_secret',
                            enabled: c.coreConnected && !c.busy && !isStarting,
                            child: Row(
                              children: [
                                const Icon(Icons.key_rounded, size: 18),
                                const SizedBox(width: 10),
                                Text(
                                  s.t('重置房间口令', 'Reset room password'),
                                ),
                              ],
                            ),
                          ),
                          PopupMenuItem<String>(
                            value: 'delete',
                            enabled: c.coreConnected && !isLocked,
                            child: Row(
                              children: [
                                Icon(
                                  Icons.delete_outline_rounded,
                                  size: 18,
                                  color: (c.coreConnected && !isLocked)
                                      ? cs.error
                                      : null,
                                ),
                                const SizedBox(width: 10),
                                Text(
                                  isLocked
                                      ? s.t('停止联机后可删除', 'Stop to delete')
                                      : s.t('删除房间', 'Delete Room'),
                                  style: (c.coreConnected && !isLocked)
                                      ? TextStyle(color: cs.error)
                                      : null,
                                ),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ] else ...[
                      const SizedBox(width: 2),
                      IconButton(
                        tooltip: isLocked
                            ? s.t('停止联机后可编辑', 'Stop to edit')
                            : s.t('编辑', 'Edit'),
                        padding: EdgeInsets.zero,
                        constraints:
                            const BoxConstraints.tightFor(width: 34, height: 34),
                        style: IconButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          foregroundColor: mutedActionColor,
                        ),
                        onPressed: (!c.coreConnected || isLocked)
                            ? null
                            : () =>
                                showRoomEditorDialog(context, c, existing: r),
                        icon: const Icon(Icons.edit_outlined, size: 18),
                      ),
                      const SizedBox(width: 2),
                      IconButton(
                        tooltip: s.t(
                          '重置房间口令（旧口令将失效）',
                          'Reset room password',
                        ),
                        padding: EdgeInsets.zero,
                        constraints:
                            const BoxConstraints.tightFor(width: 34, height: 34),
                        style: IconButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          foregroundColor: mutedActionColor,
                        ),
                        onPressed: (!c.coreConnected || c.busy || isStarting)
                            ? null
                            : onRotateSecret,
                        icon: const Icon(Icons.key_rounded, size: 18),
                      ),
                      const SizedBox(width: 2),
                      IconButton(
                        tooltip: isLocked
                            ? s.t('停止联机后可删除', 'Stop to delete')
                            : s.t('删除', 'Delete'),
                        padding: EdgeInsets.zero,
                        constraints:
                            const BoxConstraints.tightFor(width: 34, height: 34),
                        style: ButtonStyle(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          foregroundColor:
                              WidgetStateProperty.resolveWith((states) {
                            if (states.contains(WidgetState.disabled)) {
                              return cs.onSurface.withValues(alpha: 0.30);
                            }
                            if (states.contains(WidgetState.hovered)) {
                              return cs.error;
                            }
                            return mutedActionColor;
                          }),
                        ),
                        onPressed: (!c.coreConnected || isLocked)
                            ? null
                            : onDeleteRoom,
                        icon: const Icon(
                          Icons.delete_outline_rounded,
                          size: 18,
                        ),
                      ),
                    ],
                    const Spacer(),
                    FilledButton.tonal(
                      style: FilledButton.styleFrom(
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        minimumSize: const Size(0, 36),
                        padding: const EdgeInsets.symmetric(
                          horizontal: 16,
                          vertical: 0,
                        ),
                      ),
                      onPressed: (!c.coreConnected || c.busy || isStarting)
                          ? null
                          : triggerConnectOrSwitch,
                      child: Text(
                        isRunning
                            ? s.t('进入', 'Open')
                            : isStarting
                                ? s.t('连接中', 'Connecting')
                                : anyConnected
                                    ? (canMultiConnect
                                        ? s.t('连接', 'Join')
                                        : s.t('切换', 'Switch'))
                                    : s.t('启动', 'Start'),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
