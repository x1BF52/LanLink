import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../widgets/common_card.dart';
import '../widgets/tun_helper.dart';

/// Unified Games & Add-ons page:
/// - Mode status banner with one-click TUN upgrade when in No-TUN mode
/// - Clean switchable game preset cards that atomically link/unlink port forwards & broadcast relay
/// - Dedicated optional Civilization VI & LAN broadcast enhancement section
/// - Custom port forward rules list
class GamesPage extends StatefulWidget {
  const GamesPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<GamesPage> createState() => _GamesPageState();
}

class _GamesPageState extends State<GamesPage> {
  final _civ6HostIpCtrl = TextEditingController(text: '10.144.144.1');
  final Set<String> _togglingPresets = {};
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

  Future<void> _onTogglePreset(GamePreset preset, bool enable) async {
    final c = widget.controller;
    final s = c.strings;
    setState(() => _togglingPresets.add(preset.id));
    try {
      await c.toggleGamePreset(preset, enable);
      _toast(
        enable
            ? s.t(
                '已开启「${preset.nameZh}」联动转发${preset.broadcastPort != null ? '与局域网广播' : ''}',
                'Enabled ${preset.nameEn} forwarding',
              )
            : s.t(
                '已关闭「${preset.nameZh}」联动转发',
                'Disabled ${preset.nameEn} forwarding',
              ),
      );
    } catch (e) {
      _toast(e.toString());
    } finally {
      if (mounted) {
        setState(() => _togglingPresets.remove(preset.id));
      }
    }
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
        _toast(s.t('已添加自定义端口映射（免权限模式自动热生效）', 'Port forward added'));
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
      padding: const EdgeInsets.fromLTRB(18, 6, 18, 48),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _buildModeHintBanner(context),
              const SizedBox(height: 14),
              _buildPresetsCard(context, genericPresets),
              const SizedBox(height: 14),
              _buildCiv6OptionalAddonCard(context, snap.civ6),
              const SizedBox(height: 14),
              _buildBroadcastRelayCard(context, snap.broadcastRelay),
              const SizedBox(height: 14),
              _buildPortForwardsCard(context, snap.portForwards),
            ],
          ),
        ),
      ),
    );
  }

  /// Clear mode banner: explains whether port presets are needed & offers 1-click TUN upgrade.
  Widget _buildModeHintBanner(BuildContext context) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final tunOn = c.isTunEnabled;

    return CommonCard(
      color: tunOn
          ? cs.primaryContainer.withValues(alpha: 0.45)
          : cs.secondaryContainer.withValues(alpha: 0.45),
      borderColor: tunOn
          ? cs.primary.withValues(alpha: 0.35)
          : cs.secondary.withValues(alpha: 0.35),
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
      child: Row(
        children: [
          Icon(
            tunOn ? Icons.verified_rounded : Icons.swap_horiz_rounded,
            size: 22,
            color: tunOn ? cs.primary : cs.secondary,
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  tunOn
                      ? s.t('当前为虚拟局域网 (TUN) 模式 · 全游戏免配端口',
                          'TUN Mode Active · No Port Config Needed')
                      : s.t('当前为免权限隧道模式 · 开启下方游戏开关将自动联动转发',
                          'No-TUN Mode · Toggle Games Below to Auto-Forward'),
                  style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w700),
                ),
                const SizedBox(height: 3),
                Text(
                  tunOn
                      ? s.t('所有局域网游戏可直接连虚拟 IP（10.144.144.1）；只有玩文明 6 或需要自动搜房时才需开启下方对应增强。',
                          'Games connect directly via 10.144.144.1. Only toggle Civ VI or LAN Broadcast when needed.')
                      : s.t('不想折腾端口？点击右侧「一键切到 TUN」即可像真实局域网一样直接联机全部游戏。',
                          'Tired of port forwarding? Click Switch to TUN to play any LAN game directly.'),
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                ),
              ],
            ),
          ),
          if (!tunOn) ...[
            const SizedBox(width: 12),
            FilledButton.icon(
              onPressed: (!c.coreConnected || c.busy)
                  ? null
                  : () => handleTunToggle(context, c, true),
              icon: const Icon(Icons.router_outlined, size: 18),
              label: Text(s.t('一键切到 TUN', 'Switch to TUN')),
            ),
          ],
        ],
      ),
    );
  }

  /// Switchable game preset cards (clean ON/OFF toggle that atomically links/unlinks ports & broadcast).
  Widget _buildPresetsCard(BuildContext context, List<GamePreset> presets) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final activeCount = presets.where(c.isPresetEnabled).length;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.sports_esports_outlined,
            title: s.t('常用局域网游戏一键联动', 'Game Forwarding Presets'),
            trailing: TonalBadge(
              backgroundColor: activeCount > 0
                  ? cs.primaryContainer
                  : cs.surfaceContainerHighest,
              foregroundColor: activeCount > 0
                  ? cs.onPrimaryContainer
                  : cs.onSurfaceVariant,
              label: s.t('已开启 $activeCount 项', '$activeCount active'),
            ),
          ),
          const SizedBox(height: 6),
          Text(
            s.t(
              '打开对应游戏开关即可自动联动端口映射与局域网广播（已连接免权限模式时自动热生效），关闭自动清理规则。',
              'Toggle a game ON to automatically link its ports & LAN broadcast; toggle OFF to clean up.',
            ),
            style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
          ),
          const SizedBox(height: 14),
          if (presets.isEmpty)
            Text(
              s.t('正在从引擎加载游戏预设...', 'Loading presets...'),
              style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
            )
          else
            LayoutBuilder(
              builder: (ctx, box) {
                final twoCols = box.maxWidth >= 560;
                final cardWidth =
                    twoCols ? (box.maxWidth - 12) / 2 : box.maxWidth;
                return Wrap(
                  spacing: 12,
                  runSpacing: 12,
                  children: presets.map((p) {
                    final enabled = c.isPresetEnabled(p);
                    final toggling = _togglingPresets.contains(p.id);
                    final portsSummary = p.ports
                        .map((e) => '${e.protocol.toUpperCase()} ${e.port}')
                        .join(' · ');

                    return SizedBox(
                      width: cardWidth,
                      child: CommonCard(
                        selected: enabled,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 14,
                          vertical: 12,
                        ),
                        onTap: (!c.coreConnected || toggling)
                            ? null
                            : () => _onTogglePreset(p, !enabled),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.center,
                          children: [
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Row(
                                    children: [
                                      Flexible(
                                        child: Text(
                                          s.isZh ? p.nameZh : p.nameEn,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: tt.titleSmall?.copyWith(
                                            fontWeight: FontWeight.w700,
                                          ),
                                        ),
                                      ),
                                      if (enabled) ...[
                                        const SizedBox(width: 6),
                                        TonalBadge(
                                          backgroundColor: cs.primaryContainer,
                                          foregroundColor:
                                              cs.onPrimaryContainer,
                                          label: s.t('已联动', 'Active'),
                                        ),
                                      ],
                                    ],
                                  ),
                                  const SizedBox(height: 4),
                                  Text(
                                    s.isZh ? p.descriptionZh : p.descriptionEn,
                                    maxLines: 2,
                                    overflow: TextOverflow.ellipsis,
                                    style: tt.bodySmall?.copyWith(
                                      color: cs.onSurfaceVariant,
                                    ),
                                  ),
                                  const SizedBox(height: 8),
                                  Wrap(
                                    spacing: 6,
                                    runSpacing: 4,
                                    children: [
                                      TonalBadge(label: portsSummary),
                                      if (p.broadcastPort != null)
                                        TonalBadge(
                                          icon: Icons.campaign_outlined,
                                          label: s.t(
                                            '广播 ${p.broadcastPort}',
                                            'LAN ${p.broadcastPort}',
                                          ),
                                        ),
                                    ],
                                  ),
                                ],
                              ),
                            ),
                            const SizedBox(width: 10),
                            toggling
                                ? const SizedBox(
                                    width: 24,
                                    height: 24,
                                    child: CircularProgressIndicator(
                                      strokeWidth: 2.2,
                                    ),
                                  )
                                : Switch(
                                    value: enabled,
                                    onChanged: c.coreConnected
                                        ? (v) => _onTogglePreset(p, v)
                                        : null,
                                  ),
                          ],
                        ),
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

  /// Optional Civilization VI special protocol add-on card.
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
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              CircleAvatar(
                radius: 20,
                backgroundColor: civ6.enabled
                    ? cs.tertiaryContainer
                    : cs.surfaceContainerHighest,
                foregroundColor: civ6.enabled
                    ? cs.onTertiaryContainer
                    : cs.onSurfaceVariant,
                child: const Icon(Icons.extension_outlined, size: 20),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Wrap(
                      spacing: 8,
                      runSpacing: 4,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        Text(
                          s.t('文明 6 (Civilization VI) 专属增强',
                              'Civilization VI Add-on'),
                          style: tt.titleMedium
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                        TonalBadge(
                          backgroundColor: cs.tertiaryContainer,
                          foregroundColor: cs.onTertiaryContainer,
                          label: s.t('可选模块', 'Optional'),
                        ),
                      ],
                    ),
                    const SizedBox(height: 3),
                    Text(
                      s.t(
                        '文明 6 局域网搜房依赖 UDP 62900/62056 特殊机制；开启后自动托管双端口与探房，默认关闭零开销。',
                        'Handles Civ VI UDP 62900/62056 LAN discovery & session bridging. Off by default.',
                      ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 10),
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
            const SizedBox(height: 12),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _civ6HostIpCtrl,
                    decoration: InputDecoration(
                      labelText: s.t('房主虚拟 IP（默认 10.144.144.1）',
                          'Host Virtual IP'),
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
            const SizedBox(height: 10),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: cs.surfaceContainerLow,
                borderRadius: BorderRadius.circular(12),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    civ6.lastActivity,
                    style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    '62900 Req/Resp: ${civ6.discoveryRequests} / ${civ6.discoveryResponses}'
                    '   ·   62056 TX/RX: ${civ6.sessionTxPackets} / ${civ6.sessionRxPackets}',
                    style: tt.bodySmall?.copyWith(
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
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  s.t('通用局域网广播转发器', 'Universal LAN Broadcast Relay'),
                  style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                ),
                const SizedBox(height: 3),
                Text(
                  s.t(
                    '将局域网广播（如 Minecraft 4445/19132）同步给虚拟局域网内所有好友，解决游戏内局域网列表刷不出房间。',
                    'Forwards local LAN broadcasts (e.g. Minecraft 4445/19132) to all virtual LAN peers.',
                  ),
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                ),
                if (relay.enabled) ...[
                  const SizedBox(height: 6),
                  Text(
                    relay.lastActivity,
                    style: tt.bodySmall?.copyWith(
                      color: cs.primary,
                      fontWeight: FontWeight.w600,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                ],
              ],
            ),
          ),
          const SizedBox(width: 10),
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
            title: s.t('当前端口映射规则（免权限模式生效）', 'Port Forwarding Rules'),
            trailing: FilledButton.tonalIcon(
              onPressed: c.coreConnected ? _showAddPortDialog : null,
              icon: const Icon(Icons.add_rounded, size: 17),
              label: Text(s.t('自定义端口', 'Add Port')),
            ),
          ),
          const SizedBox(height: 10),
          if (rules.isEmpty)
            Text(
              s.t(
                '暂无端口规则。打开上方游戏开关会自动添加并联动，或点「自定义端口」添加小众游戏端口。',
                'No port rules yet. Toggle any game preset above or add a custom port.',
              ),
              style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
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
                  leading: TonalBadge(
                    label: r.protocol.toUpperCase(),
                    backgroundColor: cs.secondaryContainer,
                    foregroundColor: cs.onSecondaryContainer,
                  ),
                  title: Row(
                    children: [
                      Flexible(
                        child: Text(
                          r.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: tt.bodyMedium
                              ?.copyWith(fontWeight: FontWeight.w600),
                        ),
                      ),
                      if (r.presetId != null) ...[
                        const SizedBox(width: 8),
                        TonalBadge(label: s.t('预设联动', 'Preset')),
                      ],
                    ],
                  ),
                  subtitle: Text(
                    '127.0.0.1:${r.localPort}  →  Host:${r.remotePort}',
                    style: tt.bodySmall?.copyWith(
                      color: cs.onSurfaceVariant,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                  trailing: IconButton(
                    tooltip: s.t('删除规则', 'Delete'),
                    onPressed: () => c.removePortForward(r.id),
                    icon: const Icon(Icons.delete_outline_rounded, size: 19),
                  ),
                );
              },
            ),
        ],
      ),
    );
  }
}
