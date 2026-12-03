import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../widgets/common_card.dart';
import '../widgets/room_dialogs.dart';

/// Compact FlClash 0.8.x-inspired Bento Grid Dashboard.
/// Fits cleanly in a compact window (~920x620) and stays completely overflow-free when shrunk.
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

  void _toast(String msg) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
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
      padding: const EdgeInsets.fromLTRB(14, 4, 14, 80),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (session.isError && session.errorMessage != null) ...[
                _buildErrorBanner(context, session.errorMessage!),
                const SizedBox(height: 10),
              ],
              LayoutBuilder(
                builder: (ctx, box) {
                  // Keep compact 2-column Bento layout even on narrower windows (>= 560px)
                  final wide = box.maxWidth >= 560;
                  final statusCard = _buildStatusCard(context, snap);
                  final roomCard = _buildActiveRoomCard(context, snap);
                  final networkCard = _buildNetworkTrafficCard(context, snap);
                  final gameCard = _buildGameQuickCard(context, snap);

                  if (wide) {
                    return Column(
                      children: [
                        Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Expanded(child: statusCard),
                            const SizedBox(width: 10),
                            Expanded(child: roomCard),
                          ],
                        ),
                        const SizedBox(height: 10),
                        Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Expanded(child: networkCard),
                            const SizedBox(width: 10),
                            Expanded(child: gameCard),
                          ],
                        ),
                      ],
                    );
                  }
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      statusCard,
                      const SizedBox(height: 10),
                      roomCard,
                      const SizedBox(height: 10),
                      networkCard,
                      const SizedBox(height: 10),
                      gameCard,
                    ],
                  );
                },
              ),
              const SizedBox(height: 10),
              _buildPeersAndGuideCard(context, snap),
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
      borderColor: cs.error.withValues(alpha: 0.4),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      child: Row(
        children: [
          Icon(Icons.error_outline_rounded, size: 18, color: cs.onErrorContainer),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              message,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: cs.onErrorContainer,
                    fontWeight: FontWeight.w500,
                  ),
            ),
          ),
        ],
      ),
    );
  }

  /// Bento Card 1: Connection Status, Virtual IP, Uptime, and Relay Handshake.
  Widget _buildStatusCard(BuildContext context, AppSnapshot snap) {
    final s = widget.controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;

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

    final displayIp = session.isConnected
        ? session.virtualIp
        : (snap.activeRoom?.role == 'host' ? '10.144.144.1' : '10.144.144.x');

    return CommonCard(
      selected: session.isConnected,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: session.isConnected
                ? Icons.wifi_tethering_rounded
                : Icons.hub_outlined,
            title: s.t('联机状态', 'Connection'),
            trailing: TonalBadge(
              label: statusLabel,
              backgroundColor: statusBg,
              foregroundColor: statusFg,
            ),
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      s.t('本机虚拟 IP', 'Virtual IP'),
                      style: tt.labelSmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                    SelectableText(
                      displayIp,
                      style: tt.titleLarge?.copyWith(
                        fontWeight: FontWeight.w700,
                        fontFeatures: kTabularFigures,
                        color: session.isConnected
                            ? cs.primary
                            : cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              if (session.isConnected)
                FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                  ),
                  onPressed: () async {
                    await Clipboard.setData(ClipboardData(text: displayIp));
                    _toast(s.t('已复制虚拟 IP: $displayIp', 'Copied $displayIp'));
                  },
                  icon: const Icon(Icons.copy_rounded, size: 15),
                  label: Text(s.t('复制 IP', 'Copy IP')),
                ),
            ],
          ),
          const SizedBox(height: 10),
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
                      ? '${s.t('公益/中继已连通', 'Relay OK')} · ${session.connectedRelayRttMs!.toStringAsFixed(0)} ms'
                      : s.t('公益/中继已连通', 'Relay OK'),
                )
              else if (session.isConnected)
                TonalBadge(
                  icon: Icons.sync_rounded,
                  label: s.t('正在接入中继...', 'Joining mesh...'),
                )
              else
                TonalBadge(
                  icon: Icons.touch_app_outlined,
                  label: s.t('点右下角「启动联机」开始', 'Click FAB to start'),
                ),
            ],
          ),
        ],
      ),
    );
  }

  /// Bento Card 2: Active Room Profile + Prominent 1-Click Share Invite Button.
  Widget _buildActiveRoomCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final room = snap.activeRoom;

    return CommonCard(
      onTap: () => widget.onNavigate(1),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.meeting_room_outlined,
            title: s.t('当前房间', 'Active Room'),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (room != null)
                  IconButton(
                    tooltip: s.t('编辑房间', 'Edit'),
                    visualDensity: VisualDensity.compact,
                    constraints: const BoxConstraints(),
                    padding: const EdgeInsets.all(6),
                    onPressed: snap.session.isActive
                        ? null
                        : () => showRoomEditorDialog(
                              context,
                              c,
                              existing: room,
                            ),
                    icon: const Icon(Icons.edit_outlined, size: 17),
                  ),
                const SizedBox(width: 4),
                FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                  ),
                  onPressed: room == null
                      ? null
                      : () => showShareInviteDialog(context, c),
                  icon: const Icon(Icons.link_rounded, size: 15),
                  label: Text(s.t('复制邀请码', 'Invite')),
                ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          if (room == null)
            Text(
              s.t('点此前往「房间」新建或导入邀请码', 'No room selected'),
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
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
                const SizedBox(width: 6),
                Text(
                  room.roomName,
                  style: tt.labelSmall?.copyWith(
                    color: cs.onSurfaceVariant,
                    fontFamily: 'monospace',
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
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
                TonalBadge(
                  icon: room.mode == 'tun'
                      ? Icons.router_outlined
                      : Icons.swap_horiz_rounded,
                  label: room.mode == 'tun' ? s.modeTunShort : s.modeNoTunShort,
                ),
                if (room.usePublicRelays)
                  TonalBadge(
                    icon: Icons.public_rounded,
                    label: s.t('公益节点', 'Public'),
                  ),
              ],
            ),
          ],
        ],
      ),
    );
  }

  /// Bento Card 3: Compact Live Traffic & Network Environment.
  Widget _buildNetworkTrafficCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final diag = snap.diagnostics;
    final session = snap.session;

    final livePublicCount =
        snap.relays.where((r) => r.isPublic && r.reachable == true).length;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.speed_rounded,
            title: s.t('流量与网络', 'Traffic & Net'),
            trailing: IconButton(
              tooltip: s.t('刷新体检', 'Refresh'),
              visualDensity: VisualDensity.compact,
              constraints: const BoxConstraints(),
              padding: const EdgeInsets.all(4),
              onPressed: c.busy ? null : () => c.runDiagnostics(),
              icon: const Icon(Icons.refresh_rounded, size: 17),
            ),
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: _metricTile(
                  context,
                  icon: Icons.arrow_upward_rounded,
                  label: 'TX',
                  value: formatBytes(session.totalTxBytes),
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: _metricTile(
                  context,
                  icon: Icons.arrow_downward_rounded,
                  label: 'RX',
                  value: formatBytes(session.totalRxBytes),
                ),
              ),
            ],
          ),
          const SizedBox(height: 10),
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
                label: diag.hasPublicIpv6 ? 'IPv6' : 'IPv4 NAT',
              ),
              TonalBadge(
                icon: Icons.dns_outlined,
                label: s.t('可用公益: $livePublicCount', 'Public: $livePublicCount'),
              ),
              TonalBadge(
                icon: diag.isElevatedAdmin
                    ? Icons.verified_user_outlined
                    : Icons.shield_outlined,
                label: diag.isElevatedAdmin
                    ? s.t('管理员', 'Admin')
                    : s.t('标准权限', 'Standard'),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _metricTile(
    BuildContext context, {
    required IconData icon,
    required String label,
    required String value,
  }) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
      decoration: BoxDecoration(
        color: cs.surfaceContainerLow,
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        children: [
          Icon(icon, size: 15, color: cs.primary),
          const SizedBox(width: 6),
          Flexible(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  label,
                  style: tt.labelSmall?.copyWith(
                    color: cs.onSurfaceVariant,
                    fontSize: 10,
                  ),
                ),
                Text(
                  value,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.labelLarge?.copyWith(
                    fontWeight: FontWeight.w700,
                    fontFeatures: kTabularFigures,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  /// Bento Card 4: Compact Game Add-ons Quick Switches.
  Widget _buildGameQuickCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final civ6 = snap.civ6;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.sports_esports_outlined,
            title: s.t('游戏增强', 'Game Add-ons'),
            trailing: TextButton(
              style: TextButton.styleFrom(
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 8),
              ),
              onPressed: () => widget.onNavigate(2),
              child: Text(s.t('游戏预设', 'Presets')),
            ),
          ),
          const SizedBox(height: 4),
          _compactSwitchRow(
            context,
            title: s.t('局域网广播转发 (MC 等)', 'LAN Broadcast Relay'),
            value: snap.broadcastRelay.enabled,
            onChanged: c.coreConnected
                ? (v) => c.toggleBroadcastRelay(v)
                : null,
          ),
          const Divider(),
          _compactSwitchRow(
            context,
            title: s.t('文明 6 专属增强（可选）', 'Civ VI Add-on'),
            value: civ6.enabled,
            onChanged: c.coreConnected
                ? (v) async {
                    try {
                      await c.toggleCiv6Addon(v);
                    } catch (e) {
                      _toast(e.toString());
                    }
                  }
                : null,
          ),
          if (civ6.enabled) ...[
            const SizedBox(height: 6),
            Row(
              children: [
                Expanded(
                  child: Text(
                    civ6.gameRunning
                        ? s.t('文明6 运行中 · 已托管', 'Civ VI running')
                        : civ6.lastActivity,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: tt.labelSmall?.copyWith(color: cs.primary),
                  ),
                ),
                const SizedBox(width: 6),
                FilledButton.tonal(
                  style: FilledButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                  ),
                  onPressed: _probingCiv6
                      ? null
                      : () async {
                          setState(() => _probingCiv6 = true);
                          try {
                            final msg = await c.probeCiv6();
                            _toast(msg);
                          } catch (e) {
                            _toast(e.toString());
                          } finally {
                            if (mounted) setState(() => _probingCiv6 = false);
                          }
                        },
                  child: Text(
                    _probingCiv6 ? '...' : s.t('探测 62900', 'Probe'),
                  ),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }

  Widget _compactSwitchRow(
    BuildContext context, {
    required String title,
    required bool value,
    required ValueChanged<bool>? onChanged,
  }) {
    return SizedBox(
      height: 36,
      child: Row(
        children: [
          Expanded(
            child: Text(
              title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context)
                  .textTheme
                  .bodySmall
                  ?.copyWith(fontWeight: FontWeight.w600),
            ),
          ),
          Transform.scale(
            scale: 0.82,
            child: Switch(value: value, onChanged: onChanged),
          ),
        ],
      ),
    );
  }

  /// Full-width Compact Online Friends & Next-Step Guide Card.
  Widget _buildPeersAndGuideCard(BuildContext context, AppSnapshot snap) {
    final s = widget.controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final players = snap.playerPeers;

    String guideText;
    if (!session.isConnected) {
      guideText = s.t(
        '点右下角「启动联机」→ 点「复制邀请码」发给好友；好友点顶部「粘贴邀请码」即可一键加入。',
        'Click Start LAN -> Copy Invite -> Friends paste invite to join.',
      );
    } else if (snap.civ6.enabled) {
      guideText = session.role == 'host'
          ? s.t(
              '文明 6 房主已就绪：直接在游戏内「多人游戏 → 局域网」建房，好友开文明6增强后刷新即可。',
              'Civ VI Host ready: create a Local Network lobby in-game.',
            )
          : s.t(
              '文明 6 加入者已就绪：点「探测 62900」确认后，切回游戏刷新局域网加入。',
              'Civ VI Client ready: click Probe 62900, then refresh Local Network.',
            );
    } else if (session.mode == 'tun') {
      guideText = session.role == 'host'
          ? s.t(
              '已就绪！让好友在游戏内直连你的虚拟 IP：${session.virtualIp}',
              'Ready! Friends join ${session.virtualIp} in-game.',
            )
          : s.t(
              '已加入！在游戏内输入房主虚拟 IP：${session.hostVirtualIp} 即可开玩。',
              'Connected! Join host at ${session.hostVirtualIp} in-game.',
            );
    } else {
      guideText = s.t(
        '免权限隧道已就绪：去「游戏」页点选对应游戏预设，好友在游戏内直连 127.0.0.1:端口。',
        'No-TUN ready: apply a preset in Games tab and join 127.0.0.1:port.',
      );
    }

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.groups_outlined,
            title: s.t('在线好友与链路', 'Online Friends'),
            trailing: TonalBadge(
              label: s.t('${players.length} 人', '${players.length}'),
              backgroundColor: session.isConnected
                  ? cs.primaryContainer
                  : cs.surfaceContainerHighest,
              foregroundColor: session.isConnected
                  ? cs.onPrimaryContainer
                  : cs.onSurfaceVariant,
            ),
          ),
          const SizedBox(height: 8),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
            decoration: BoxDecoration(
              color: cs.secondaryContainer.withValues(alpha: 0.4),
              borderRadius: BorderRadius.circular(10),
            ),
            child: Row(
              children: [
                Icon(
                  Icons.tips_and_updates_outlined,
                  size: 16,
                  color: cs.onSecondaryContainer,
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    guideText,
                    style: tt.bodySmall?.copyWith(
                      color: cs.onSecondaryContainer,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          if (players.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 10),
              child: Center(
                child: Text(
                  session.isConnected
                      ? s.t('等待好友加入...', 'Waiting for friends...')
                      : s.t('启动后此处实时显示队友虚拟 IP、直连/中继与延迟', 'Peers will appear here once started'),
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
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
                        ? s.t('P2P 直连', 'P2P')
                        : s.t('中继', 'Relay');

                return ListTile(
                  dense: true,
                  visualDensity: VisualDensity.compact,
                  contentPadding: EdgeInsets.zero,
                  leading: CircleAvatar(
                    radius: 15,
                    backgroundColor: badgeBg,
                    foregroundColor: badgeFg,
                    child: Icon(
                      p.isSelf ? Icons.computer_rounded : Icons.person_rounded,
                      size: 16,
                    ),
                  ),
                  title: Row(
                    children: [
                      Flexible(
                        child: Text(
                          p.hostname,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: tt.bodySmall
                              ?.copyWith(fontWeight: FontWeight.w600),
                        ),
                      ),
                      const SizedBox(width: 6),
                      TonalBadge(
                        label: routeLabel,
                        backgroundColor: badgeBg,
                        foregroundColor: badgeFg,
                      ),
                    ],
                  ),
                  subtitle: Text(
                    '${p.virtualIp}  ·  ${p.tunnelProto.toUpperCase()}',
                    style: tt.labelSmall?.copyWith(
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
                          style: tt.labelLarge?.copyWith(
                            color: cs.primary,
                            fontWeight: FontWeight.w700,
                            fontFeatures: kTabularFigures,
                          ),
                        ),
                      IconButton(
                        tooltip: s.t('复制 IP', 'Copy IP'),
                        visualDensity: VisualDensity.compact,
                        onPressed: () async {
                          await Clipboard.setData(
                            ClipboardData(text: p.virtualIp),
                          );
                          _toast(s.t('已复制 ${p.virtualIp}', 'Copied ${p.virtualIp}'));
                        },
                        icon: const Icon(Icons.copy_rounded, size: 15),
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
}
