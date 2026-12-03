import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../widgets/common_card.dart';

class GamesPage extends StatefulWidget {
  const GamesPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<GamesPage> createState() => _GamesPageState();
}

class _GamesPageState extends State<GamesPage> {
  final _civ6HostIpCtrl = TextEditingController(text: '10.144.144.1');
  bool _probingCiv6 = false;

  @override
  void dispose() {
    _civ6HostIpCtrl.dispose();
    super.dispose();
  }

  void _toast(String msg) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  Future<void> _showAddPortDialog() async {
    final c = widget.controller;
    final s = c.strings;
    final nameCtrl = TextEditingController();
    final localPortCtrl = TextEditingController();
    final remotePortCtrl = TextEditingController();
    var proto = 'tcp';

    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          icon: const Icon(Icons.add_road_rounded),
          title: Text(s.t('添加自定义游戏端口映射', 'Add Custom Port Forward')),
          content: SizedBox(
            width: 420,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextField(
                  controller: nameCtrl,
                  decoration: InputDecoration(
                    labelText: s.t('游戏 / 规则名称', 'Game / Rule Name'),
                    hintText: 'Minecraft / Terraria / Custom',
                  ),
                ),
                const SizedBox(height: 12),
                SegmentedButton<String>(
                  segments: const [
                    ButtonSegment(value: 'tcp', label: Text('TCP')),
                    ButtonSegment(value: 'udp', label: Text('UDP')),
                    ButtonSegment(value: 'both', label: Text('TCP+UDP')),
                  ],
                  selected: {proto},
                  onSelectionChanged: (v) =>
                      setDialogState(() => proto = v.first),
                ),
                const SizedBox(height: 12),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: localPortCtrl,
                        keyboardType: TextInputType.number,
                        decoration: InputDecoration(
                          labelText: s.t('本机端口', 'Local Port'),
                          hintText: '25565',
                        ),
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: TextField(
                        controller: remotePortCtrl,
                        keyboardType: TextInputType.number,
                        decoration: InputDecoration(
                          labelText: s.t('房主端口', 'Host Port'),
                          hintText: '25565',
                        ),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: Text(s.t('取消', 'Cancel')),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: Text(s.t('保存规则', 'Save')),
            ),
          ],
        ),
      ),
    );

    if (ok == true) {
      final lp = int.tryParse(localPortCtrl.text.trim()) ?? 0;
      final rp = int.tryParse(remotePortCtrl.text.trim()) ?? lp;
      try {
        await c.addPortForward(
          name: nameCtrl.text.trim().isEmpty ? 'Port $rp' : nameCtrl.text.trim(),
          protocol: proto,
          localPort: lp,
          remotePort: rp,
        );
        _toast(s.t('已添加端口映射（若已连接将自动热重载生效）', 'Port forward added'));
      } catch (e) {
        _toast(e.toString());
      }
    }

    nameCtrl.dispose();
    localPortCtrl.dispose();
    remotePortCtrl.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final snap = c.snapshot;
    final genericPresets =
        c.presets.where((p) => !p.requiresSpecialAdapter).toList();

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20, 8, 20, 48),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1080),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _buildBroadcastRelayCard(context, snap.broadcastRelay),
              const SizedBox(height: 14),
              _buildPresetsCard(context, genericPresets),
              const SizedBox(height: 14),
              _buildPortForwardsCard(context, snap.portForwards),
              const SizedBox(height: 14),
              _buildCiv6OptionalAddonCard(context, snap.civ6),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildBroadcastRelayCard(
    BuildContext context,
    BroadcastRelayStatus relay,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      selected: relay.enabled,
      child: Row(
        children: [
          CircleAvatar(
            radius: 20,
            backgroundColor: relay.enabled
                ? cs.primaryContainer
                : cs.surfaceContainerHighest,
            foregroundColor:
                relay.enabled ? cs.onPrimaryContainer : cs.onSurfaceVariant,
            child: const Icon(Icons.campaign_outlined, size: 20),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  s.t('通用局域网广播转发器', 'Universal LAN Broadcast Relay'),
                  style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w700),
                ),
                const SizedBox(height: 3),
                Text(
                  s.t(
                    '将局域网广播/组播（如 Minecraft 4445/19132）定向同步给虚拟局域网内所有好友，解决游戏内刷不出局域网房间。',
                    'Forwards local LAN broadcasts (e.g. Minecraft 4445/19132) to all virtual LAN peers.',
                  ),
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                ),
                if (relay.enabled) ...[
                  const SizedBox(height: 6),
                  Text(
                    relay.lastActivity,
                    style: tt.labelSmall?.copyWith(
                      color: cs.primary,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                ],
              ],
            ),
          ),
          const SizedBox(width: 12),
          Switch(
            value: relay.enabled,
            onChanged: c.coreConnected
                ? (v) => c.toggleBroadcastRelay(v)
                : null,
          ),
        ],
      ),
    );
  }

  Widget _buildPresetsCard(BuildContext context, List<GamePreset> presets) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.sports_esports_outlined,
            title: s.t('常用局域网游戏一键预设', 'Popular LAN Game Presets'),
          ),
          const SizedBox(height: 4),
          Text(
            s.t(
              '虚拟局域网 (TUN) 模式下所有游戏可直接连虚拟 IP；免权限模式下点「一键应用」自动添加端口映射并热重载。',
              'In TUN mode games connect via virtual IP directly; in No-TUN mode click Apply to auto-forward ports.',
            ),
            style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
          ),
          const SizedBox(height: 14),
          if (presets.isEmpty)
            Text(
              s.t('正在从引擎加载预设...', 'Loading presets...'),
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
            )
          else
            LayoutBuilder(
              builder: (ctx, box) {
                final cols = box.maxWidth >= 820
                    ? 3
                    : box.maxWidth >= 520
                        ? 2
                        : 1;
                return GridView.builder(
                  shrinkWrap: true,
                  physics: const NeverScrollableScrollPhysics(),
                  gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                    crossAxisCount: cols,
                    crossAxisSpacing: 12,
                    mainAxisSpacing: 12,
                    mainAxisExtent: 144,
                  ),
                  itemCount: presets.length,
                  itemBuilder: (ctx, i) {
                    final p = presets[i];
                    final portsSummary = p.ports
                        .map((pp) => '${pp.protocol.toUpperCase()} ${pp.port}')
                        .join(' / ');
                    return CommonCard(
                      padding: const EdgeInsets.all(14),
                      color: cs.surfaceContainerLow,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            s.isZh ? p.nameZh : p.nameEn,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: tt.titleSmall
                                ?.copyWith(fontWeight: FontWeight.w600),
                          ),
                          const SizedBox(height: 4),
                          Expanded(
                            child: Text(
                              s.isZh ? p.descriptionZh : p.descriptionEn,
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              style: tt.bodySmall
                                  ?.copyWith(color: cs.onSurfaceVariant),
                            ),
                          ),
                          Row(
                            mainAxisAlignment: MainAxisAlignment.spaceBetween,
                            children: [
                              Flexible(
                                child: Text(
                                  portsSummary,
                                  overflow: TextOverflow.ellipsis,
                                  style: tt.labelSmall?.copyWith(
                                    color: cs.primary,
                                    fontWeight: FontWeight.w700,
                                    fontFeatures: kTabularFigures,
                                  ),
                                ),
                              ),
                              FilledButton.tonal(
                                style: FilledButton.styleFrom(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 12,
                                  ),
                                  visualDensity: VisualDensity.compact,
                                ),
                                onPressed: c.coreConnected
                                    ? () async {
                                        try {
                                          await c.applyGamePreset(p);
                                          _toast(s.t(
                                            '已应用「${p.nameZh}」配置（免权限模式自动热生效）',
                                            'Applied ${p.nameEn}',
                                          ));
                                        } catch (e) {
                                          _toast(e.toString());
                                        }
                                      }
                                    : null,
                                child: Text(s.t('应用', 'Apply')),
                              ),
                            ],
                          ),
                        ],
                      ),
                    );
                  },
                );
              },
            ),
        ],
      ),
    );
  }

  Widget _buildPortForwardsCard(
    BuildContext context,
    List<PortForwardRule> rules,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.swap_horiz_rounded,
            title: s.t('免权限端口映射规则', 'Driver-free Port Forwards'),
            trailing: FilledButton.tonalIcon(
              style: FilledButton.styleFrom(
                visualDensity: VisualDensity.compact,
              ),
              onPressed: c.coreConnected ? _showAddPortDialog : null,
              icon: const Icon(Icons.add_rounded, size: 16),
              label: Text(s.t('自定义端口', 'Add Port')),
            ),
          ),
          const SizedBox(height: 10),
          if (rules.isEmpty)
            Text(
              s.t(
                '暂无端口映射规则。点上方游戏预设或「自定义端口」即可添加，已连接时会自动热重载。',
                'No port rules yet. Apply a preset above or add a custom port.',
              ),
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
            )
          else
            ListView.separated(
              shrinkWrap: true,
              physics: const NeverScrollableScrollPhysics(),
              itemCount: rules.length,
              separatorBuilder: (_, __) => const Divider(),
              itemBuilder: (ctx, i) {
                final r = rules[i];
                return ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  leading: TonalBadge(
                    label: r.protocol.toUpperCase(),
                    backgroundColor: cs.secondaryContainer,
                    foregroundColor: cs.onSecondaryContainer,
                  ),
                  title: Text(
                    r.name,
                    style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                  ),
                  subtitle: Text(
                    '127.0.0.1:${r.localPort}  →  10.144.144.1:${r.remotePort}',
                    style: tt.bodySmall?.copyWith(
                      color: cs.onSurfaceVariant,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                  trailing: IconButton(
                    tooltip: s.t('删除规则', 'Remove'),
                    onPressed: () => c.removePortForward(r.id),
                    icon: const Icon(Icons.delete_outline_rounded, size: 18),
                  ),
                );
              },
            ),
        ],
      ),
    );
  }

  /// Optional Civilization VI Add-on Card (Decoupled, off by default, supports hot-reload).
  Widget _buildCiv6OptionalAddonCard(
    BuildContext context,
    Civ6AdapterState civ6,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      selected: civ6.enabled,
      color: civ6.enabled
          ? cs.tertiaryContainer.withValues(alpha: 0.4)
          : cs.surfaceContainerLowest,
      borderColor: civ6.enabled ? cs.tertiary.withValues(alpha: 0.7) : null,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              CircleAvatar(
                radius: 20,
                backgroundColor: civ6.enabled
                    ? cs.tertiary
                    : cs.surfaceContainerHighest,
                foregroundColor:
                    civ6.enabled ? cs.onTertiary : cs.onSurfaceVariant,
                child: const Icon(Icons.public_rounded, size: 20),
              ),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Text(
                          s.t('文明 6 (Civilization VI) 联机增强', 'Civilization VI Add-on'),
                          style: tt.titleSmall
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                        const SizedBox(width: 8),
                        TonalBadge(
                          label: s.t('可选扩展', 'Optional'),
                          backgroundColor: cs.tertiaryContainer,
                          foregroundColor: cs.onTertiaryContainer,
                        ),
                      ],
                    ),
                    const SizedBox(height: 3),
                    Text(
                      s.t(
                        '文明 6 局域网检测机制与普通游戏不同（需定向补发 62900 发现包与 62056 会话桥接）。不玩文明 6 时保持关闭即可，零性能开销；联机途中随时开启自动热生效。',
                        'Specialized 62900 discovery & 62056 session helper for Civ VI. Keep off for other games; hot-reloads automatically.',
                      ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 12),
              Switch(
                value: civ6.enabled,
                onChanged: c.coreConnected
                    ? (v) async {
                        try {
                          await c.toggleCiv6Addon(
                            v,
                            targetHostIp: _civ6HostIpCtrl.text.trim(),
                          );
                        } catch (e) {
                          _toast(e.toString());
                        }
                      }
                    : null,
              ),
            ],
          ),
          if (civ6.enabled) ...[
            const SizedBox(height: 14),
            const Divider(),
            const SizedBox(height: 12),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                TonalBadge(
                  icon: civ6.gameRunning
                      ? Icons.videogame_asset_rounded
                      : Icons.videogame_asset_off_outlined,
                  backgroundColor: civ6.gameRunning
                      ? cs.primaryContainer
                      : cs.surfaceContainerHighest,
                  foregroundColor: civ6.gameRunning
                      ? cs.onPrimaryContainer
                      : cs.onSurfaceVariant,
                  label: civ6.gameRunning
                      ? s.t('文明6 运行中', 'Civ VI Running')
                      : s.t('未检测到文明6进程', 'Civ VI Not Detected'),
                ),
                TonalBadge(
                  icon: Icons.radar_rounded,
                  label: civ6.roomPort62900Ready
                      ? s.t('62900 已开房', '62900 Ready')
                      : '62900 -',
                ),
                TonalBadge(
                  icon: Icons.sync_alt_rounded,
                  label: civ6.sessionPort62056Ready
                      ? s.t('62056 会话就绪', '62056 Ready')
                      : '62056 -',
                ),
                TonalBadge(label: civ6.activeMode),
              ],
            ),
            const SizedBox(height: 14),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _civ6HostIpCtrl,
                    decoration: InputDecoration(
                      labelText: s.t('房主虚拟 IP（默认 10.144.144.1）', 'Host Virtual IP'),
                      prefixIcon: const Icon(Icons.dns_outlined),
                    ),
                  ),
                ),
                const SizedBox(width: 12),
                FilledButton.icon(
                  onPressed: _probingCiv6
                      ? null
                      : () async {
                          setState(() => _probingCiv6 = true);
                          try {
                            final msg = await c.probeCiv6(
                              targetHostIp: _civ6HostIpCtrl.text.trim(),
                            );
                            _toast(msg);
                          } catch (e) {
                            _toast(e.toString());
                          } finally {
                            if (mounted) setState(() => _probingCiv6 = false);
                          }
                        },
                  icon: _probingCiv6
                      ? const SizedBox(
                          width: 15,
                          height: 15,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.wifi_find_rounded, size: 18),
                  label: Text(s.t('探测 62900 房间', 'Probe 62900')),
                ),
              ],
            ),
            const SizedBox(height: 12),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: cs.surfaceContainerLowest,
                borderRadius: BorderRadius.circular(12),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    civ6.lastActivity,
                    style: tt.bodySmall?.copyWith(fontWeight: FontWeight.w600),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    '62900 Req/Resp: ${civ6.discoveryRequests} / ${civ6.discoveryResponses}'
                    '   ·   62056 TX/RX: ${civ6.sessionTxPackets} / ${civ6.sessionRxPackets}',
                    style: tt.labelSmall?.copyWith(
                      color: cs.onSurfaceVariant,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                ],
              ),
            ),
          ],
        ],
      ),
    );
  }
}
