import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/tun_helper.dart';

/// Streamlined MD3 Connect Dashboard:
/// - Row 1 (Compact Hero): Connection status + Role-aware IP + inline TUN switch | Active Room + 1-click Invite/Join
/// - Row 2 (Center Stage, Above the Fold): Connected Room Members list visible without scrolling
/// - Row 3 (Secondary Strip): Network/Traffic summary + Active Game Add-ons (zero hardcoded Civ6 clutter)
class DashboardPage extends StatefulWidget {
  const DashboardPage({
    super.key,
    required this.controller,
    required this.onNavigate,
  });

  final AppController controller;
  final ValueChanged<int> onNavigate;

  @override
  State<DashboardPage> createState() => _DashboardPageState();
}

class _DashboardPageState extends State<DashboardPage> {
  Timer? _uptimeTimer;
  bool _probingCiv6 = false;

  @override
  void initState() {
    super.initState();
    _uptimeTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted && widget.controller.snapshot.session.isConnected) {
        setState(() {});
      }
    });
  }

  @override
  void dispose() {
    _uptimeTimer?.cancel();
    super.dispose();
  }

  String _formatUptime(String? startedAtIso) {
    if (startedAtIso == null) return '00:00:00';
    final started = DateTime.tryParse(startedAtIso);
    if (started == null) return '00:00:00';
    final diff = DateTime.now().toUtc().difference(started.toUtc());
    if (diff.isNegative) return '00:00:00';
    final h = diff.inHours.toString().padLeft(2, '0');
    final m = (diff.inMinutes % 60).toString().padLeft(2, '0');
    final s = (diff.inSeconds % 60).toString().padLeft(2, '0');
    return '$h:$m:$s';
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final snap = c.snapshot;
    final session = snap.session;

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 6, 18, 88),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (session.isError && session.errorMessage != null) ...[
                _buildErrorBanner(context, session.errorMessage!),
                const SizedBox(height: 12),
              ],

              // Row 1: Compact Hero Row (Status + TUN | Active Room + Quick Actions)
              LayoutBuilder(
                builder: (ctx, box) {
                  final wide = box.maxWidth >= 640;
                  final statusCard = _buildStatusHeroCard(context, snap);
                  final roomCard = _buildRoomHeroCard(context, snap);
                  if (wide) {
                    return IntrinsicHeight(
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Expanded(child: statusCard),
                          const SizedBox(width: 14),
                          Expanded(child: roomCard),
                        ],
                      ),
                    );
                  }
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      statusCard,
                      const SizedBox(height: 12),
                      roomCard,
                    ],
                  );
                },
              ),
              const SizedBox(height: 14),

              // Row 2: Connected Squad Members — CENTER STAGE, visible immediately without scrolling!
              _buildPeersCard(context, snap),
              const SizedBox(height: 14),

              // Row 3: Secondary Details (Network & Traffic | Active Game Enhancements)
              LayoutBuilder(
                builder: (ctx, box) {
                  final wide = box.maxWidth >= 640;
                  final netCard = _buildNetworkCard(context, snap);
                  final gameCard = _buildGameQuickCard(context, snap);
                  if (wide) {
                    return IntrinsicHeight(
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Expanded(child: netCard),
                          const SizedBox(width: 14),
                          Expanded(child: gameCard),
                        ],
                      ),
                    );
                  }
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      netCard,
                      const SizedBox(height: 12),
                      gameCard,
                    ],
                  );
                },
              ),
            ],
          ),
        ),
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

  /// Hero Card Left: Connection status, Role-aware game IP (Host IP for Clients!), and 1-click TUN switch.
  Widget _buildStatusHeroCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final tunOn = c.isTunEnabled;
    final isClient = (session.isActive
            ? session.role
            : (snap.activeRoom?.role ?? 'host')) ==
        'client';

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

    // Show the EXACT IP the user needs to enter in-game:
    // - Client in TUN mode -> Host virtual IP (10.144.144.1)
    // - Client in No-TUN mode -> 127.0.0.1
    // - Host -> Host virtual IP (10.144.144.1)
    final primaryIpLabel = isClient
        ? (tunOn
            ? s.t('进游戏请填房主 IP', 'Host IP (enter in game)')
            : s.t('进游戏请填本机映射地址', 'Local Mapped Address'))
        : s.t('本机虚拟 IP（房主）', 'Host Virtual IP');

    final primaryIpValue = isClient
        ? (tunOn ? session.hostVirtualIp : '127.0.0.1')
        : (session.isConnected ? session.virtualIp : '10.144.144.1');

    return CommonCard(
      selected: session.isConnected,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                session.isConnected
                    ? Icons.wifi_tethering_rounded
                    : Icons.hub_outlined,
                size: 20,
                color: cs.primary,
              ),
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
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      primaryIpLabel,
                      style: tt.labelMedium?.copyWith(
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(height: 2),
                    SelectableText(
                      primaryIpValue,
                      style: tt.headlineSmall?.copyWith(
                        fontWeight: FontWeight.w700,
                        fontFeatures: kTabularFigures,
                        color: session.isConnected
                            ? cs.primary
                            : cs.onSurfaceVariant,
                      ),
                    ),
                    if (isClient && session.isConnected)
                      Text(
                        '${s.t('本机 IP', 'My IP')}: ${session.virtualIp}',
                        style: tt.labelSmall?.copyWith(
                          color: cs.onSurfaceVariant,
                          fontFeatures: kTabularFigures,
                        ),
                      ),
                  ],
                ),
              ),
              FilledButton.tonalIcon(
                onPressed: () async {
                  await Clipboard.setData(ClipboardData(text: primaryIpValue));
                  if (context.mounted) {
                    context.showToast(
                      s.t('已复制 $primaryIpValue', 'Copied $primaryIpValue'),
                    );
                  }
                },
                icon: const Icon(Icons.copy_rounded, size: 16),
                label: Text(
                  isClient
                      ? s.t('复制房主 IP', 'Copy Host')
                      : s.t('复制 IP', 'Copy IP'),
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              if (session.isConnected)
                TonalBadge(
                  icon: Icons.timer_outlined,
                  label: _formatUptime(session.startedAt),
                ),
              if (session.connectedRelayName != null)
                TonalBadge(
                  icon: Icons.cloud_done_rounded,
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  label: session.connectedRelayRttMs != null
                      ? '${s.t('节点已连通', 'Node OK')} · ${session.connectedRelayRttMs!.toStringAsFixed(0)} ms'
                      : s.t('节点已连通', 'Node OK'),
                )
              else if (session.isConnected)
                TonalBadge(
                  icon: Icons.sync_rounded,
                  label: s.t('正在接入节点...', 'Joining mesh...'),
                )
              else
                TonalBadge(
                  icon: tunOn
                      ? Icons.router_outlined
                      : Icons.swap_horiz_rounded,
                  label: tunOn ? s.modeTunShort : s.modeNoTunShort,
                ),
              if (session.isConnected)
                TonalBadge(
                  icon: Icons.swap_vert_rounded,
                  label:
                      '↑${formatCompactBytes(session.totalTxBytes)} ↓${formatCompactBytes(session.totalRxBytes)}',
                ),
            ],
          ),
        ],
      ),
    );
  }

  /// Hero Card Right: Streamlined Room Card with 1-click Share / Quick New Room / Paste Link / Saved Switcher.
  Widget _buildRoomHeroCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final room = snap.activeRoom;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.meeting_room_outlined,
            title: s.t('当前开黑房间', 'Active Room'),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (room != null)
                  IconButton(
                    tooltip: s.t('编辑当前房间', 'Edit Room'),
                    visualDensity: VisualDensity.compact,
                    onPressed: snap.session.isActive
                        ? null
                        : () => showRoomEditorDialog(
                              context,
                              c,
                              existing: room,
                            ),
                    icon: const Icon(Icons.edit_outlined, size: 18),
                  ),
                IconButton(
                  tooltip: s.t('切换 / 管理常用房间 (${snap.rooms.length})', 'Saved Rooms'),
                  visualDensity: VisualDensity.compact,
                  onPressed: c.coreConnected
                      ? () => showSavedRoomsDialog(context, c)
                      : null,
                  icon: const Icon(Icons.bookmarks_outlined, size: 18),
                ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          if (room == null)
            Text(
              s.t('点击下方创建随机房或粘贴好友链接加入', 'Create a room or paste an invite link'),
              style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
            )
          else ...[
            Row(
              children: [
                Expanded(
                  child: Text(
                    room.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                  ),
                ),
                const SizedBox(width: 8),
                TonalBadge(
                  icon: room.role == 'host'
                      ? Icons.flag_rounded
                      : Icons.person_add_alt_1_rounded,
                  backgroundColor: cs.secondaryContainer,
                  foregroundColor: cs.onSecondaryContainer,
                  label: room.role == 'host'
                      ? s.t('房主', 'Host')
                      : s.t('加入者', 'Client'),
                ),
              ],
            ),
            const SizedBox(height: 4),
            Text(
              '${s.t('房间号', 'Room')}: ${room.roomName}',
              style: tt.bodySmall?.copyWith(
                color: cs.onSurfaceVariant,
                fontFamily: 'monospace',
              ),
            ),
          ],
          const SizedBox(height: 14),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              FilledButton.tonalIcon(
                onPressed: (!c.coreConnected || room == null)
                    ? null
                    : () => showShareInviteDialog(context, c),
                icon: const Icon(Icons.link_rounded, size: 17),
                label: Text(s.t('复制邀请链接', 'Share Link')),
              ),
              OutlinedButton.icon(
                onPressed: (!c.coreConnected || snap.session.isActive)
                    ? null
                    : () async {
                        try {
                          final r = await c.createQuickRoom();
                          if (context.mounted) {
                            context.showToast(
                              s.t('已生成新房间「${r.label}」', 'Created "${r.label}"'),
                            );
                          }
                        } catch (e) {
                          if (context.mounted) context.showToast(e.toString());
                        }
                      },
                icon: const Icon(Icons.casino_outlined, size: 17),
                label: Text(s.t('换新房', 'New Room')),
              ),
              OutlinedButton.icon(
                onPressed: !c.coreConnected
                    ? null
                    : () => showImportInviteDialog(context, c),
                icon: const Icon(Icons.content_paste_go_rounded, size: 17),
                label: Text(s.t('粘贴加入', 'Join')),
              ),
            ],
          ),
        ],
      ),
    );
  }

  /// Center Stage Card: Connected Squad Members — prominently placed right below Hero row!
  Widget _buildPeersCard(BuildContext context, AppSnapshot snap) {
    final s = widget.controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final players = snap.playerPeers;
    final session = snap.session;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.groups_outlined,
            title: s.t(
              '已连接成员 (${players.length})',
              'Connected Squad (${players.length})',
            ),
            trailing: session.isConnected
                ? TonalBadge(
                    icon: Icons.sports_esports_outlined,
                    backgroundColor: cs.primaryContainer,
                    foregroundColor: cs.onPrimaryContainer,
                    label: session.mode == 'tun'
                        ? s.t(
                            '游戏直连 ${session.hostVirtualIp}',
                            'Join ${session.hostVirtualIp}',
                          )
                        : s.t('免权限：连 127.0.0.1:端口', 'No-TUN: 127.0.0.1:port'),
                  )
                : TonalBadge(
                    label: s.t('点右下角「启动联机」开始', 'Click FAB to start'),
                  ),
          ),
          const SizedBox(height: 10),
          if (!session.isConnected)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 14),
              child: Row(
                children: [
                  Icon(
                    Icons.info_outline_rounded,
                    size: 20,
                    color: cs.onSurfaceVariant,
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text(
                      s.t(
                        '房主点「复制邀请链接」发给好友，好友复制链接后打开 LanLink 会自动弹窗一键连接；启动联机后这里会实时显示所有成员、P2P 直连状态与延迟。',
                        'Share the invite link with friends; once connected, all players, P2P status, and live ping appear here.',
                      ),
                      style: tt.bodyMedium?.copyWith(
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ),
                ],
              ),
            )
          else if (players.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 16),
              child: Center(
                child: Text(
                  s.t(
                    '房间已开启！把右上角链接发给好友，好友加入后会立刻出现在这里。',
                    'Room is live! Share the invite link so friends appear here.',
                  ),
                  style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
                ),
              ),
            )
          else
            ListView.separated(
              shrinkWrap: true,
              physics: const NeverScrollableScrollPhysics(),
              itemCount: players.length,
              separatorBuilder: (_, __) => const Divider(),
              itemBuilder: (ctx, i) {
                final p = players[i];
                final isP2p = p.routeType == 'p2p';
                final badgeBg = p.isSelf
                    ? cs.secondaryContainer
                    : isP2p
                        ? cs.primaryContainer
                        : cs.tertiaryContainer;
                final badgeFg = p.isSelf
                    ? cs.onSecondaryContainer
                    : isP2p
                        ? cs.onPrimaryContainer
                        : cs.onTertiaryContainer;
                final routeLabel = p.isSelf
                    ? s.t('本机', 'Self')
                    : isP2p
                        ? s.t('P2P 直连', 'P2P Direct')
                        : s.t('中继转发', 'Relayed');

                return ListTile(
                  dense: true,
                  contentPadding: const EdgeInsets.symmetric(vertical: 2),
                  leading: CircleAvatar(
                    radius: 18,
                    backgroundColor: badgeBg,
                    foregroundColor: badgeFg,
                    child: Icon(
                      p.isSelf ? Icons.computer_rounded : Icons.person_rounded,
                      size: 18,
                    ),
                  ),
                  title: Row(
                    children: [
                      Flexible(
                        child: Text(
                          p.hostname,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: tt.bodyMedium
                              ?.copyWith(fontWeight: FontWeight.w600),
                        ),
                      ),
                      const SizedBox(width: 8),
                      TonalBadge(
                        label: routeLabel,
                        backgroundColor: badgeBg,
                        foregroundColor: badgeFg,
                      ),
                    ],
                  ),
                  subtitle: Text(
                    '${p.virtualIp}  ·  ${p.tunnelProto.toUpperCase()}  ·  NAT: ${p.natType}',
                    style: tt.bodySmall?.copyWith(
                      color: cs.onSurfaceVariant,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                  trailing: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (p.latencyMs != null)
                        Text(
                          '${p.latencyMs!.toStringAsFixed(0)} ms',
                          style: tt.titleSmall?.copyWith(
                            color: cs.primary,
                            fontWeight: FontWeight.w700,
                            fontFeatures: kTabularFigures,
                          ),
                        ),
                      const SizedBox(width: 4),
                      IconButton(
                        tooltip: s.t('复制虚拟 IP', 'Copy IP'),
                        onPressed: () async {
                          await Clipboard.setData(
                            ClipboardData(text: p.virtualIp),
                          );
                          if (context.mounted) {
                            context.showToast(
                              s.t('已复制 ${p.virtualIp}', 'Copied ${p.virtualIp}'),
                            );
                          }
                        },
                        icon: const Icon(Icons.copy_rounded, size: 17),
                      ),
                    ],
                  ),
                );
              },
            ),
        ],
      ),
    );
  }

  /// Secondary Left Card: Network environment & node overview.
  Widget _buildNetworkCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final diag = snap.diagnostics;
    final enabledNodes = snap.relays.where((r) => r.enabled).length;
    final reachableNodes =
        snap.relays.where((r) => r.enabled && r.reachable == true).length;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.speed_rounded,
            title: s.t('网络环境', 'Network'),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextButton(
                  onPressed: () => widget.onNavigate(2),
                  child: Text(s.t('管理节点', 'Nodes')),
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
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 8,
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
                label: diag.hasPublicIpv6 ? 'IPv6 直连可用' : 'IPv4 NAT',
              ),
              TonalBadge(
                icon: Icons.dns_outlined,
                label: s.t(
                  '已启用节点: $enabledNodes (可用 $reachableNodes)',
                  'Nodes: $enabledNodes ($reachableNodes OK)',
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
        ],
      ),
    );
  }

  /// Secondary Right Card: Generic Game Enhancements (zero hardcoded Civ6 unless explicitly enabled!).
  Widget _buildGameQuickCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final activePresets = c.activeGenericPresets;
    final civ6 = snap.civ6;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.sports_esports_outlined,
            title: s.t('游戏增强', 'Game Add-ons'),
            trailing: TextButton(
              onPressed: () => widget.onNavigate(1),
              child: Text(s.t('游戏预设', 'Presets')),
            ),
          ),
          const SizedBox(height: 6),
          Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      s.t('通用局域网广播转发', 'LAN Broadcast Relay'),
                      style:
                          tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                    ),
                    Text(
                      s.t(
                        '帮助 Minecraft 等游戏自动搜出局域网房间',
                        'Helps LAN games auto-discover rooms',
                      ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              Switch(
                value: snap.broadcastRelay.enabled,
                onChanged: c.coreConnected
                    ? (v) => c.toggleBroadcastRelay(v)
                    : null,
              ),
            ],
          ),
          if (activePresets.isNotEmpty) ...[
            const SizedBox(height: 10),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: activePresets
                  .map(
                    (p) => TonalBadge(
                      icon: Icons.check_circle_outline_rounded,
                      backgroundColor: cs.primaryContainer,
                      foregroundColor: cs.onPrimaryContainer,
                      label: s.isZh ? p.nameZh : p.nameEn,
                    ),
                  )
                  .toList(),
            ),
          ],
          // Only surface the optional Civ6 plugin probe bar if the user explicitly enabled it!
          if (civ6.enabled) ...[
            const SizedBox(height: 10),
            const Divider(),
            const SizedBox(height: 8),
            Row(
              children: [
                Icon(Icons.extension_outlined, size: 17, color: cs.primary),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    civ6.gameRunning
                        ? s.t('文明 6 插件运行中', 'Civ VI plugin active')
                        : s.t('文明 6 可选插件已开启', 'Civ VI plugin enabled'),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: tt.bodySmall?.copyWith(
                      color: cs.primary,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                FilledButton.tonal(
                  onPressed: _probingCiv6
                      ? null
                      : () async {
                          setState(() => _probingCiv6 = true);
                          try {
                            final msg = await c.probeCiv6();
                            if (context.mounted) context.showToast(msg);
                          } catch (e) {
                            if (context.mounted) context.showToast(e.toString());
                          } finally {
                            if (mounted) setState(() => _probingCiv6 = false);
                          }
                        },
                  child: Text(
                    _probingCiv6 ? '...' : s.t('探测房间', 'Probe'),
                  ),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}
