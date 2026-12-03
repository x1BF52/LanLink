import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../widgets/common_card.dart';
import '../widgets/room_dialogs.dart';

/// FlClash 0.8.x-inspired Bento Grid Dashboard.
/// Zero messy input forms on home screen; the single primary control is the bottom-right FAB.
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
      padding: const EdgeInsets.fromLTRB(20, 8, 20, 96),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1080),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // Error alert card if EasyTier exited unexpectedly
              if (session.isError && session.errorMessage != null) ...[
                _buildErrorBanner(context, session.errorMessage!),
                const SizedBox(height: 14),
              ],

              // 2-column Bento Grid (collapses cleanly to 1 column on narrow screens)
              LayoutBuilder(
                builder: (ctx, box) {
                  final wide = box.maxWidth >= 700;
                  final statusCard = _buildStatusCard(context, snap);
                  final roomCard = _buildActiveRoomCard(context, snap);
                  final networkCard = _buildNetworkTrafficCard(context, snap);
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
                              Expanded(child: networkCard),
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
                      const SizedBox(height: 14),
                      roomCard,
                      const SizedBox(height: 14),
                      networkCard,
                      const SizedBox(height: 14),
                      gameCard,
                    ],
                  );
                },
              ),

              const SizedBox(height: 14),

              // Full-width Online Players & Contextual Join Guide Card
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
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
      child: Row(
        children: [
          Icon(Icons.error_outline_rounded, color: cs.onErrorContainer),
          const SizedBox(width: 12),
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

  /// Bento Card 1: Connection Status, Uptime, Virtual IP, and Live Relay Handshake Badge.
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
          const SizedBox(height: 16),
          Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      s.t('本机虚拟局域网 IP', 'Virtual LAN IP'),
                      style: tt.labelSmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                    const SizedBox(height: 4),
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
                  label: Text(s.t('复制', 'Copy')),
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
                      ? '${s.t('中继已握手', 'Relay OK')} · ${session.connectedRelayRttMs!.toStringAsFixed(0)} ms'
                      : s.t('中继已握手', 'Relay OK'),
                )
              else if (session.isConnected)
                TonalBadge(
                  icon: Icons.sync_rounded,
                  label: s.t('正在接入中继/P2P...', 'Joining mesh...'),
                )
              else
                TonalBadge(
                  icon: Icons.touch_app_outlined,
                  label: s.t('点右下角按钮一键开启', 'Click FAB to start'),
                ),
            ],
          ),
        ],
      ),
    );
  }

  /// Bento Card 2: Active Room Profile (FlClash Profile Card summary).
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
            title: s.t('当前房间配置', 'Active Room'),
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
                  tooltip: s.t('分享邀请码', 'Share Invite'),
                  visualDensity: VisualDensity.compact,
                  onPressed: room == null
                      ? null
                      : () => showShareInviteDialog(context, c),
                  icon: const Icon(Icons.share_rounded, size: 18),
                ),
              ],
            ),
          ),
          const SizedBox(height: 12),
          if (room == null)
            Text(
              s.t('尚未创建房间，点击前往「房间」新建或粘贴邀请码', 'No room selected yet'),
              style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
            )
          else ...[
            Text(
              room.label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 4),
            Text(
              '${s.t('房间号', 'Room')}: ${room.roomName}',
              style: tt.bodySmall?.copyWith(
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
                  icon: room.mode == 'tun'
                      ? Icons.router_outlined
                      : Icons.swap_horiz_rounded,
                  label: room.mode == 'tun' ? s.modeTunShort : s.modeNoTunShort,
                ),
                if (room.usePublicRelays)
                  TonalBadge(
                    icon: Icons.public_rounded,
                    label: s.t('公益节点', 'Public Relays'),
                  ),
              ],
            ),
          ],
        ],
      ),
    );
  }

  /// Bento Card 3: Live Traffic & Network Environment Health.
  Widget _buildNetworkTrafficCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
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
            title: s.t('流量与网络体检', 'Traffic & Network'),
            trailing: IconButton(
              tooltip: s.t('刷新体检', 'Refresh'),
              visualDensity: VisualDensity.compact,
              onPressed: c.busy ? null : () => c.runDiagnostics(),
              icon: const Icon(Icons.refresh_rounded, size: 18),
            ),
          ),
          const SizedBox(height: 14),
          Row(
            children: [
              Expanded(
                child: _metricTile(
                  context,
                  icon: Icons.arrow_upward_rounded,
                  label: s.t('累计发送', 'TX'),
                  value: formatBytes(session.totalTxBytes),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: _metricTile(
                  context,
                  icon: Icons.arrow_downward_rounded,
                  label: s.t('累计接收', 'RX'),
                  value: formatBytes(session.totalRxBytes),
                ),
              ),
            ],
          ),
          const SizedBox(height: 14),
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
                label: diag.hasPublicIpv6 ? 'IPv6 直连就绪' : 'IPv4 NAT',
              ),
              TonalBadge(
                icon: Icons.dns_outlined,
                label: s.t('可用公益节点: $livePublicCount', 'Public OK: $livePublicCount'),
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
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      decoration: BoxDecoration(
        color: cs.surfaceContainerLow,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          Icon(icon, size: 16, color: cs.primary),
          const SizedBox(width: 8),
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                label,
                style: tt.labelSmall?.copyWith(color: cs.onSurfaceVariant),
              ),
              Text(
                value,
                style: tt.titleSmall?.copyWith(
                  fontWeight: FontWeight.w700,
                  fontFeatures: kTabularFigures,
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }

  /// Bento Card 4: Game Add-ons Quick Switches (Generic Broadcast + Optional Civ VI).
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
            title: s.t('游戏增强快捷开关', 'Game Add-ons'),
            trailing: TextButton(
              onPressed: () => widget.onNavigate(2),
              child: Text(s.t('更多预设', 'Presets')),
            ),
          ),
          const SizedBox(height: 6),
          SwitchListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            value: snap.broadcastRelay.enabled,
            onChanged: c.coreConnected
                ? (v) => c.toggleBroadcastRelay(v)
                : null,
            title: Text(
              s.t('通用局域网广播转发', 'LAN Broadcast Relay'),
              style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
            ),
            subtitle: Text(
              s.t('Minecraft / 局域网自动搜房', 'Minecraft & LAN auto-discovery'),
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
            ),
          ),
          const Divider(),
          SwitchListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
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
            title: Text(
              s.t('文明 6 专属联机增强（可选）', 'Civ VI Add-on (Optional)'),
              style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
            ),
            subtitle: Text(
              civ6.enabled
                  ? (civ6.gameRunning
                      ? s.t('已检测到文明6运行 · 62900/62056 托管中', 'Civ VI running')
                      : s.t('已开启（等待启动文明6）', 'Enabled (waiting for Civ VI)'))
                  : s.t('默认关闭，玩文明 6 时一键打开即可', 'Off by default'),
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
            ),
          ),
          if (civ6.enabled) ...[
            const SizedBox(height: 6),
            Row(
              children: [
                Expanded(
                  child: Text(
                    civ6.lastActivity,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: tt.labelSmall?.copyWith(color: cs.primary),
                  ),
                ),
                const SizedBox(width: 8),
                FilledButton.tonal(
                  style: FilledButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 12),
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
                    _probingCiv6
                        ? s.t('探测中...', 'Probing...')
                        : s.t('探测 62900', 'Probe 62900'),
                  ),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }

  /// Full-width Card 5: Next-Step Guide Banner + Real Friend Peers List.
  Widget _buildPeersAndGuideCard(BuildContext context, AppSnapshot snap) {
    final s = widget.controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final players = snap.playerPeers;

    String guideText;
    if (!session.isConnected) {
      guideText = s.t(
        '下一步：点击右下角「启动联机」建立加密局域网，然后点击「分享邀请码」发给好友即可开黑（已内置可用公益节点，无需折腾 VPS）。',
        'Next: Click the Start FAB below, then share your invite code with friends.',
      );
    } else if (snap.civ6.enabled) {
      guideText = session.role == 'host'
          ? s.t(
              '文明 6 房主已就绪：直接在游戏内「多人游戏 → 局域网」创建房间，好友开启文明 6 增强后刷新大厅即可看到。',
              'Civ VI Host ready: create a Local Network lobby in-game.',
            )
          : s.t(
              '文明 6 加入者已就绪：可点上方「探测 62900」确认房主开房，随后切回文明 6「多人游戏 → 局域网」刷新加入。',
              'Civ VI Client ready: click Probe 62900, then refresh Local Network in-game.',
            );
    } else if (session.mode == 'tun') {
      guideText = session.role == 'host'
          ? s.t(
              '虚拟局域网已就绪！在游戏内开启局域网联机，让好友直连你的虚拟 IP：${session.virtualIp}',
              'Virtual LAN ready! Tell friends to connect to ${session.virtualIp}',
            )
          : s.t(
              '已加入好友虚拟局域网！在游戏内输入房主虚拟 IP：${session.hostVirtualIp} 即可进入房间。',
              'Connected! Join host at ${session.hostVirtualIp} inside your game.',
            );
    } else {
      guideText = s.t(
        '免权限端口隧道已就绪！前往「游戏」页一键应用对应游戏端口预设（如 Minecraft 25565），好友即可连 127.0.0.1:端口。',
        'No-TUN tunnel ready! Apply a game preset in Games tab and join 127.0.0.1:port.',
      );
    }

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.groups_outlined,
            title: s.t('在线好友与实时链路', 'Online Friends & Links'),
            trailing: TonalBadge(
              label: s.t('${players.length} 人在线', '${players.length} online'),
              backgroundColor: session.isConnected
                  ? cs.primaryContainer
                  : cs.surfaceContainerHighest,
              foregroundColor: session.isConnected
                  ? cs.onPrimaryContainer
                  : cs.onSurfaceVariant,
            ),
          ),
          const SizedBox(height: 12),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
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
                    style: tt.bodySmall?.copyWith(
                      color: cs.onSecondaryContainer,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 12),
          if (players.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 18),
              child: Center(
                child: Text(
                  session.isConnected
                      ? s.t('等待好友使用相同房间号或邀请码加入...', 'Waiting for friends to join...')
                      : s.t('启动联机后，所有队友的虚拟 IP、P2P/中继链路与实时延迟将显示在此。', 'Connected friends will appear here.'),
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
                      Text(
                        p.hostname,
                        style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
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
                          '${p.latencyMs!.toStringAsFixed(1)} ms',
                          style: tt.titleSmall?.copyWith(
                            color: cs.primary,
                            fontWeight: FontWeight.w700,
                            fontFeatures: kTabularFigures,
                          ),
                        ),
                      const SizedBox(width: 6),
                      IconButton(
                        tooltip: s.t('复制虚拟 IP', 'Copy IP'),
                        onPressed: () async {
                          await Clipboard.setData(
                            ClipboardData(text: p.virtualIp),
                          );
                          _toast(s.t('已复制 ${p.virtualIp}', 'Copied ${p.virtualIp}'));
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
}
