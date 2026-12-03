import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../widgets/common_card.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/tun_helper.dart';

/// FlClash 0.8.x-inspired MD3 Bento Grid Dashboard:
/// Full readable typography, aligned 2-column cards, one-click TUN switch, and single primary FAB.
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
      padding: const EdgeInsets.fromLTRB(18, 6, 18, 90),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (session.isError && session.errorMessage != null) ...[
                _buildErrorBanner(context, session.errorMessage!),
                const SizedBox(height: 14),
              ],
              LayoutBuilder(
                builder: (ctx, box) {
                  final wide = box.maxWidth >= 640;
                  final statusCard = _buildStatusCard(context, snap);
                  final roomCard = _buildActiveRoomCard(context, snap);
                  final tunNetCard = _buildTunAndTrafficCard(context, snap);
                  final gameCard = _buildGameQuickCard(context, snap);

                  if (wide) {
                    return Column(
                      children: [
                        IntrinsicHeight(
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              Expanded(child: statusCard),
                              const SizedBox(width: 14),
                              Expanded(child: roomCard),
                            ],
                          ),
                        ),
                        const SizedBox(height: 14),
                        IntrinsicHeight(
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              Expanded(child: tunNetCard),
                              const SizedBox(width: 14),
                              Expanded(child: gameCard),
                            ],
                          ),
                        ),
                      ],
                    );
                  }
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      statusCard,
                      const SizedBox(height: 12),
                      roomCard,
                      const SizedBox(height: 12),
                      tunNetCard,
                      const SizedBox(height: 12),
                      gameCard,
                    ],
                  );
                },
              ),
              const SizedBox(height: 14),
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
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      child: Row(
        children: [
          Icon(Icons.error_outline_rounded, size: 20, color: cs.onErrorContainer),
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
          const SizedBox(height: 14),
          Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      s.t('本机虚拟 IP', 'Virtual IP'),
                      style: tt.labelMedium?.copyWith(color: cs.onSurfaceVariant),
                    ),
                    const SizedBox(height: 2),
                    SelectableText(
                      displayIp,
                      style: tt.headlineSmall?.copyWith(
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
                  onPressed: () async {
                    await Clipboard.setData(ClipboardData(text: displayIp));
                    _toast(s.t('已复制虚拟 IP: $displayIp', 'Copied $displayIp'));
                  },
                  icon: const Icon(Icons.copy_rounded, size: 16),
                  label: Text(s.t('复制 IP', 'Copy IP')),
                ),
            ],
          ),
          const SizedBox(height: 14),
          Wrap(
            spacing: 8,
            runSpacing: 8,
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
                  icon: Icons.play_circle_outline_rounded,
                  label: s.t('点右下角一键启动', 'Click Start below'),
                ),
            ],
          ),
        ],
      ),
    );
  }

  /// Bento Card 2: Active Room Profile & Prominent Copy Invite Button.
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
                    tooltip: s.t('编辑房间', 'Edit Room'),
                    visualDensity: VisualDensity.compact,
                    onPressed: snap.session.isActive
                        ? null
                        : () => showRoomEditorDialog(
                              context,
                              c,
                              existing: room,
                            ),
                    icon: const Icon(Icons.edit_outlined, size: 19),
                  ),
                const SizedBox(width: 4),
                FilledButton.tonalIcon(
                  onPressed: room == null
                      ? null
                      : () => showShareInviteDialog(context, c),
                  icon: const Icon(Icons.link_rounded, size: 17),
                  label: Text(s.t('复制邀请码', 'Invite')),
                ),
              ],
            ),
          ),
          const SizedBox(height: 12),
          if (room == null)
            Text(
              s.t('点此前往「房间」新建或导入邀请码', 'No room selected'),
              style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
            )
          else ...[
            Text(
              room.label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: tt.titleLarge?.copyWith(fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 4),
            Text(
              '${s.t('房间号', 'Room')}: ${room.roomName}',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: tt.bodyMedium?.copyWith(
                color: cs.onSurfaceVariant,
                fontFamily: 'monospace',
              ),
            ),
            const SizedBox(height: 14),
            Wrap(
              spacing: 8,
              runSpacing: 8,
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
                  icon: c.isTunEnabled
                      ? Icons.router_outlined
                      : Icons.swap_horiz_rounded,
                  backgroundColor: c.isTunEnabled
                      ? cs.primaryContainer
                      : cs.surfaceContainerHighest,
                  foregroundColor: c.isTunEnabled
                      ? cs.onPrimaryContainer
                      : cs.onSurfaceVariant,
                  label: c.isTunEnabled ? s.modeTunShort : s.modeNoTunShort,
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

  /// Bento Card 3: FlClash-style One-Click TUN Switch + Live Traffic & Network Health.
  Widget _buildTunAndTrafficCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final diag = snap.diagnostics;
    final session = snap.session;
    final tunOn = c.isTunEnabled;

    final livePublicCount =
        snap.relays.where((r) => r.isPublic && r.reachable == true).length;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.router_outlined,
            title: s.t('虚拟网卡 (TUN) 与流量', 'TUN & Traffic'),
            trailing: IconButton(
              tooltip: s.t('刷新网络体检', 'Refresh'),
              visualDensity: VisualDensity.compact,
              onPressed: c.busy ? null : () => c.runDiagnostics(),
              icon: const Icon(Icons.refresh_rounded, size: 19),
            ),
          ),
          const SizedBox(height: 10),
          // FlClash-style prominent TUN toggle container
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            decoration: BoxDecoration(
              color: tunOn
                  ? cs.primaryContainer.withValues(alpha: 0.55)
                  : cs.surfaceContainerLow,
              borderRadius: BorderRadius.circular(12),
            ),
            child: Row(
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        s.t('虚拟局域网模式 (TUN)', 'Virtual LAN (TUN)'),
                        style: tt.bodyMedium?.copyWith(
                          fontWeight: FontWeight.w700,
                          color: tunOn ? cs.onPrimaryContainer : cs.onSurface,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        tunOn
                            ? s.t('已开启 · 免配端口通吃所有游戏（切换自动重连）',
                                'ON · Zero port config (auto-restarts)')
                            : diag.isElevatedAdmin
                                ? s.t('已授权 · 打开即可免配端口直接联机',
                                    'Authorized · Turn on for zero port config')
                                : s.t('一键授权开启 · 无需右键管理员运行',
                                    'One-click UAC enable · No restart needed'),
                        style: tt.bodySmall?.copyWith(
                          color: tunOn
                              ? cs.onPrimaryContainer.withValues(alpha: 0.85)
                              : cs.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 8),
                Switch(
                  value: tunOn,
                  onChanged: (!c.coreConnected || c.busy)
                      ? null
                      : (v) => handleTunToggle(context, c, v),
                ),
              ],
            ),
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: _metricTile(
                  context,
                  icon: Icons.arrow_upward_rounded,
                  label: s.t('上传', 'TX'),
                  value: formatBytes(session.totalTxBytes),
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: _metricTile(
                  context,
                  icon: Icons.arrow_downward_rounded,
                  label: s.t('下载', 'RX'),
                  value: formatBytes(session.totalRxBytes),
                ),
              ),
            ],
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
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
                    ? s.t('核心已授权', 'Elevated')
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
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      decoration: BoxDecoration(
        color: cs.surfaceContainerLow,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          Icon(icon, size: 17, color: cs.primary),
          const SizedBox(width: 8),
          Flexible(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  label,
                  style: tt.labelSmall?.copyWith(color: cs.onSurfaceVariant),
                ),
                Text(
                  value,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.titleSmall?.copyWith(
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

  /// Bento Card 4: Game Add-ons Quick Switches & Active Linked Game Summary.
  Widget _buildGameQuickCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final civ6 = snap.civ6;
    final activePresets =
        c.presets.where((p) => !p.requiresSpecialAdapter && c.isPresetEnabled(p)).toList();

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.sports_esports_outlined,
            title: s.t('游戏增强', 'Game Add-ons'),
            trailing: TextButton(
              onPressed: () => widget.onNavigate(2),
              child: Text(s.t('游戏预设', 'Presets')),
            ),
          ),
          const SizedBox(height: 6),
          _switchRow(
            context,
            title: s.t('局域网广播转发', 'LAN Broadcast Relay'),
            subtitle: s.t('MC 4445/19132 等自动搜房', 'MC 4445/19132 auto-discovery'),
            value: snap.broadcastRelay.enabled,
            onChanged: c.coreConnected
                ? (v) => c.toggleBroadcastRelay(v)
                : null,
          ),
          const Divider(),
          _switchRow(
            context,
            title: s.t('文明 6 专属增强（可选）', 'Civ VI Add-on'),
            subtitle: civ6.enabled
                ? (civ6.gameRunning
                    ? s.t('文明6 运行中 · 已托管 62900/62056', 'Civ VI running · bridged')
                    : civ6.lastActivity)
                : s.t('62900 发现与 62056 会话桥接', '62900 discovery & 62056 bridge'),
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
            const SizedBox(height: 8),
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton.tonalIcon(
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
                icon: _probingCiv6
                    ? const SizedBox(
                        width: 14,
                        height: 14,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.wifi_find_rounded, size: 17),
                label: Text(s.t('探测文明6 房间', 'Probe Civ VI')),
              ),
            ),
          ],
          if (!c.isTunEnabled && activePresets.isNotEmpty) ...[
            const SizedBox(height: 10),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: activePresets
                  .map(
                    (p) => TonalBadge(
                      icon: Icons.link_rounded,
                      backgroundColor: cs.secondaryContainer,
                      foregroundColor: cs.onSecondaryContainer,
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

  Widget _switchRow(
    BuildContext context, {
    required String title,
    required String subtitle,
    required bool value,
    required ValueChanged<bool>? onChanged,
  }) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 2),
                Text(
                  subtitle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                ),
              ],
            ),
          ),
          const SizedBox(width: 8),
          Switch(value: value, onChanged: onChanged),
        ],
      ),
    );
  }

  /// Bottom Card: Connected Friends + Context-Aware Next-Step Hint.
  Widget _buildPeersAndGuideCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final players = snap.playerPeers;
    final remoteCount = players.where((p) => !p.isSelf).length;

    final String guideText;
    if (!session.isConnected) {
      guideText = s.t(
        '快速开黑：点右下角「启动联机」→ 点上方「复制邀请码」发给好友；推荐打开「虚拟局域网 (TUN)」免配端口通吃所有游戏！',
        'Quick Start: Click Start LAN -> Copy Invite -> Send to friends. Enable TUN for zero port configuration!',
      );
    } else if (session.role == 'host') {
      guideText = session.mode == 'tun'
          ? s.t(
              '你已成为 TUN 房主（${session.virtualIp}）：直接进游戏开局域网房间，把「复制邀请码」发给好友即可。',
              'Host ready in TUN (${session.virtualIp}): Open LAN in game and send Invite to friends.',
            )
          : s.t(
              '你已成为免权限房主（${session.virtualIp}）：如遇游戏连不上，可直接打开上方「TUN 虚拟局域网」或在「游戏」页勾选对应游戏开关。',
              'Host ready (${session.virtualIp}): Enable TUN above or toggle your game in Games tab.',
            );
    } else {
      guideText = session.mode == 'tun'
          ? s.t(
              '已接入 TUN 虚拟局域网！游戏内直接填房主 IP ${session.hostVirtualIp} 加入（文明6 点上方「探测文明6 房间」）。',
              'Connected via TUN! Join host IP ${session.hostVirtualIp} in game.',
            )
          : s.t(
              '已接入免权限隧道！请在「游戏」页开启对应游戏开关后填 127.0.0.1 加入，或直接打开上方「TUN 虚拟局域网」免配端口。',
              'Connected in No-TUN! Enable your game in Games tab and join 127.0.0.1, or enable TUN above.',
            );
    }

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.groups_outlined,
            title: s.t('房间在线成员', 'Online Peers'),
            trailing: TonalBadge(
              backgroundColor: remoteCount > 0
                  ? cs.primaryContainer
                  : cs.surfaceContainerHighest,
              foregroundColor: remoteCount > 0
                  ? cs.onPrimaryContainer
                  : cs.onSurfaceVariant,
              label: s.t('$remoteCount 位好友在线', '$remoteCount friends'),
            ),
          ),
          const SizedBox(height: 10),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            decoration: BoxDecoration(
              color: cs.secondaryContainer.withValues(alpha: 0.45),
              borderRadius: BorderRadius.circular(12),
            ),
            child: Row(
              children: [
                Icon(
                  Icons.tips_and_updates_outlined,
                  size: 18,
                  color: cs.onSecondaryContainer,
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    guideText,
                    style: tt.bodyMedium?.copyWith(
                      color: cs.onSecondaryContainer,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 10),
          if (players.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 14),
              child: Center(
                child: Text(
                  session.isConnected
                      ? s.t('等待好友通过房间号或邀请码加入...', 'Waiting for friends to join...')
                      : s.t(
                          '启动联机后，所有队友的虚拟 IP、P2P/中继链路与实时延迟将显示在此。',
                          'Connected friends will appear here.',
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
                          _toast(s.t('已复制 ${p.virtualIp}', 'Copied ${p.virtualIp}'));
                        },
                        icon: const Icon(Icons.copy_rounded, size: 18),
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
