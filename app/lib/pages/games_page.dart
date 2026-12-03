import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';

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
        _toast(s.t('已添加端口映射（免权限模式重连后生效）', 'Port rule added'));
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
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final snap = c.snapshot;
    final genericPresets =
        c.presets.where((p) => !p.requiresSpecialAdapter).toList();

    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1040),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // 1. Universal LAN Broadcast Relay
              _buildBroadcastRelayCard(context, snap.broadcastRelay, cs),
              const SizedBox(height: 20),

              // 2. Universal Game Presets
              _buildGenericPresetsSection(context, genericPresets, cs),
              const SizedBox(height: 20),

              // 3. Custom Port Forward Rules (for No-TUN mode)
              _buildPortForwardsCard(context, snap.portForwards, cs),
              const SizedBox(height: 24),

              // 4. Optional Civilization VI Dedicated Add-on
              _buildCiv6OptionalAddonCard(context, snap, cs),
              const SizedBox(height: 16),
              Text(
                s.t(
                  '说明：常规局域网游戏只需在「联机大厅」启动虚拟局域网 (TUN) 即可直连；只有文明 6 等特殊发现协议游戏才需要打开下方的可选增强模块。',
                  'Note: Standard LAN games work out-of-the-box in TUN mode. Only enable special add-ons like Civ VI when needed.',
                ),
                style: Theme.of(context)
                    .textTheme
                    .bodySmall
                    ?.copyWith(color: cs.onSurfaceVariant),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildBroadcastRelayCard(
    BuildContext context,
    BroadcastRelayStatus relay,
    ColorScheme cs,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final tt = Theme.of(context).textTheme;

    return Card(
      color: relay.enabled ? cs.secondaryContainer : cs.surfaceContainerLow,
      child: Padding(
        padding: const EdgeInsets.all(20),
        child: Row(
          children: [
            CircleAvatar(
              backgroundColor:
                  relay.enabled ? cs.secondary : cs.surfaceContainerHighest,
              foregroundColor: relay.enabled ? cs.onSecondary : cs.primary,
              child: const Icon(Icons.cell_tower_rounded),
            ),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    s.t('通用局域网广播转发', 'Universal LAN Broadcast Relay'),
                    style: tt.titleMedium?.copyWith(
                      fontWeight: FontWeight.w600,
                      color: relay.enabled
                          ? cs.onSecondaryContainer
                          : cs.onSurface,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    relay.enabled
                        ? '${relay.lastActivity} · Ports: ${relay.ports.join(", ")}'
                        : s.t(
                            '将 Minecraft (4445/19132) 等游戏的局域网广播转为单播同步给所有队友，大厅直接刷出房间',
                            'Forwards LAN broadcast/multicast announcements (e.g. Minecraft 4445/19132) to all virtual LAN peers',
                          ),
                    style: tt.bodySmall?.copyWith(
                      color: relay.enabled
                          ? cs.onSecondaryContainer
                          : cs.onSurfaceVariant,
                    ),
                  ),
                ],
              ),
            ),
            Switch(
              value: relay.enabled,
              onChanged: c.coreConnected
                  ? (v) async {
                      try {
                        await c.toggleBroadcastRelay(v);
                      } catch (e) {
                        _toast(e.toString());
                      }
                    }
                  : null,
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildGenericPresetsSection(
    BuildContext context,
    List<GamePreset> presets,
    ColorScheme cs,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final tt = Theme.of(context).textTheme;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.sports_esports_outlined, color: cs.primary),
                const SizedBox(width: 10),
                Text(
                  s.t('常用局域网游戏预设', 'Popular LAN Game Presets'),
                  style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              s.t(
                '一键添加对应端口规则（免权限隧道模式）或开启广播发现（虚拟局域网模式）',
                'One-click apply port rules (No-TUN) or LAN broadcast discovery (TUN)',
              ),
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
            ),
            const SizedBox(height: 16),
            if (presets.isEmpty)
              Text(
                s.t('正在加载预设列表...', 'Loading game presets...'),
                style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
              )
            else
              LayoutBuilder(
                builder: (ctx, box) {
                  final cols = box.maxWidth >= 820
                      ? 3
                      : box.maxWidth >= 540
                          ? 2
                          : 1;
                  return GridView.builder(
                    shrinkWrap: true,
                    physics: const NeverScrollableScrollPhysics(),
                    gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                      crossAxisCount: cols,
                      crossAxisSpacing: 12,
                      mainAxisSpacing: 12,
                      mainAxisExtent: 154,
                    ),
                    itemCount: presets.length,
                    itemBuilder: (ctx, i) {
                      final p = presets[i];
                      final portsSummary = p.ports
                          .map((pp) => '${pp.protocol.toUpperCase()} ${pp.port}')
                          .join(' / ');
                      return Container(
                        padding: const EdgeInsets.all(14),
                        decoration: BoxDecoration(
                          color: cs.surfaceContainer,
                          borderRadius: BorderRadius.circular(14),
                          border: Border.all(color: cs.outlineVariant),
                        ),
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
                                      fontWeight: FontWeight.w600,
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
                                              '已应用「${p.nameZh}」配置',
                                              'Applied ${p.nameEn}',
                                            ));
                                          } catch (e) {
                                            _toast(e.toString());
                                          }
                                        }
                                      : null,
                                  child: Text(s.t('一键应用', 'Apply')),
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
      ),
    );
  }

  Widget _buildPortForwardsCard(
    BuildContext context,
    List<PortForwardRule> rules,
    ColorScheme cs,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final tt = Theme.of(context).textTheme;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                Row(
                  children: [
                    Icon(Icons.swap_horiz_rounded, color: cs.primary),
                    const SizedBox(width: 10),
                    Text(
                      s.t('端口映射规则（免权限模式使用）', 'Port Forwarding Rules (No-TUN)'),
                      style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w600),
                    ),
                  ],
                ),
                FilledButton.tonalIcon(
                  onPressed: c.coreConnected ? _showAddPortDialog : null,
                  icon: const Icon(Icons.add_rounded, size: 18),
                  label: Text(s.t('添加端口', 'Add Port')),
                ),
              ],
            ),
            const SizedBox(height: 12),
            if (rules.isEmpty)
              Text(
                s.t(
                  '暂无端口映射规则。使用虚拟局域网 (TUN) 模式时无需配置此项；使用免权限模式时点击上方游戏预设或「添加端口」。',
                  'No port rules yet. Not needed in TUN mode; use presets or Add Port for No-TUN mode.',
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
                    contentPadding: EdgeInsets.zero,
                    leading: Chip(
                      label: Text(r.protocol.toUpperCase()),
                      visualDensity: VisualDensity.compact,
                    ),
                    title: Text(r.name),
                    subtitle: Text(
                      '127.0.0.1:${r.localPort}  →  Host:${r.remotePort}',
                    ),
                    trailing: IconButton(
                      icon: const Icon(Icons.delete_outline_rounded),
                      onPressed: () => c.removePortForward(r.id),
                    ),
                  );
                },
              ),
          ],
        ),
      ),
    );
  }

  Widget _buildCiv6OptionalAddonCard(
    BuildContext context,
    AppSnapshot snap,
    ColorScheme cs,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final tt = Theme.of(context).textTheme;
    final civ6 = snap.civ6;

    return Card(
      color: civ6.enabled ? cs.primaryContainer : cs.surfaceContainerLow,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(18),
        side: BorderSide(
          color: civ6.enabled ? cs.primary : cs.outlineVariant,
          width: civ6.enabled ? 1.5 : 1,
        ),
      ),
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                CircleAvatar(
                  backgroundColor:
                      civ6.enabled ? cs.primary : cs.surfaceContainerHighest,
                  foregroundColor: civ6.enabled ? cs.onPrimary : cs.primary,
                  child: const Icon(Icons.public_rounded),
                ),
                const SizedBox(width: 14),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Wrap(
                        spacing: 8,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          Text(
                            s.t('文明 6 联机增强模块', 'Civilization VI Add-on'),
                            style: tt.titleMedium?.copyWith(
                              fontWeight: FontWeight.w700,
                              color: civ6.enabled
                                  ? cs.onPrimaryContainer
                                  : cs.onSurface,
                            ),
                          ),
                          Chip(
                            label: Text(s.t('可选扩展', 'Optional')),
                            visualDensity: VisualDensity.compact,
                          ),
                        ],
                      ),
                      const SizedBox(height: 4),
                      Text(
                        s.t(
                          '针对文明 6 特殊的 62900 临时端口搜房与 62056 会话机制：不玩文明 6 时保持关闭即可，零后台开销。',
                          'Handles Civ VI custom 62900 ephemeral discovery & 62056 session. Keep off for other games.',
                        ),
                        style: tt.bodySmall?.copyWith(
                          color: civ6.enabled
                              ? cs.onPrimaryContainer
                              : cs.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ),
                ),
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
              const SizedBox(height: 18),
              Divider(color: cs.outlineVariant),
              const SizedBox(height: 16),
              Wrap(
                spacing: 10,
                runSpacing: 10,
                children: [
                  _statusPill(
                    context,
                    icon: civ6.gameRunning
                        ? Icons.check_circle_rounded
                        : Icons.hourglass_empty_rounded,
                    label: civ6.gameRunning
                        ? s.t('文明 6 运行中', 'Civ VI Running')
                        : s.t('未检测到文明 6 进程', 'Civ VI Not Running'),
                    active: civ6.gameRunning,
                  ),
                  _statusPill(
                    context,
                    icon: Icons.meeting_room_outlined,
                    label: civ6.roomPort62900Ready
                        ? '62900 OK'
                        : s.t('62900 未开房', '62900 Idle'),
                    active: civ6.roomPort62900Ready,
                  ),
                  _statusPill(
                    context,
                    icon: Icons.sync_alt_rounded,
                    label: civ6.sessionPort62056Ready
                        ? '62056 OK'
                        : s.t('62056 待命', '62056 Idle'),
                    active: civ6.sessionPort62056Ready,
                  ),
                  _statusPill(
                    context,
                    icon: Icons.tune_rounded,
                    label: 'Mode: ${civ6.activeMode}',
                    active: true,
                  ),
                ],
              ),
              const SizedBox(height: 16),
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
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.wifi_find_rounded),
                    label: Text(s.t('探测 62900 房间', 'Probe 62900')),
                  ),
                ],
              ),
              const SizedBox(height: 14),
              Container(
                width: double.infinity,
                padding: const EdgeInsets.all(14),
                decoration: BoxDecoration(
                  color: cs.surface,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      civ6.lastActivity,
                      style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w500),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      '62900 Req/Resp: ${civ6.discoveryRequests} / ${civ6.discoveryResponses}'
                      '   ·   62056 TX/RX: ${civ6.sessionTxPackets} / ${civ6.sessionRxPackets}',
                      style: tt.labelMedium?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }

  Widget _statusPill(
    BuildContext context, {
    required IconData icon,
    required String label,
    required bool active,
  }) {
    final cs = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
      decoration: BoxDecoration(
        color: active ? cs.surface : cs.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(999),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(
            icon,
            size: 16,
            color: active ? cs.primary : cs.onSurfaceVariant,
          ),
          const SizedBox(width: 6),
          Text(
            label,
            style: Theme.of(context).textTheme.labelMedium,
          ),
        ],
      ),
    );
  }
}
