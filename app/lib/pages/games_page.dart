import 'dart:io';

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';
import '../widgets/tun_helper.dart';

/// Unified Games & Add-ons page:
/// - Mode status banner with one-click TUN upgrade
/// - Switchable generic game presets that atomically link/unlink ports & LAN broadcast
/// - Universal LAN Broadcast Relay card
/// - Custom port forward rules list
/// - Collapsible optional special-game plugin section (Civ VI collapsed & out of the way by default)
class GamesPage extends StatefulWidget {
  const GamesPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<GamesPage> createState() => _GamesPageState();
}

class _GamesPageState extends State<GamesPage> {
  // Leave empty by default so backend automatically tracks dynamic hostVirtualIp after subnet avoidance!
  final _civ6HostIpCtrl = TextEditingController();
  final Set<String> _togglingPresets = {};
  final Set<String> _togglingAdapters = {};
  String _presetFilter = 'all'; // 'all' | 'game' | 'remote'
  bool _probingCiv6 = false;

  @override
  void dispose() {
    _civ6HostIpCtrl.dispose();
    super.dispose();
  }

  Future<void> _onTogglePreset(GamePreset preset, bool enable) async {
    final c = widget.controller;
    final s = c.strings;
    setState(() => _togglingPresets.add(preset.id));
    try {
      await c.toggleGamePreset(preset, enable);
      if (mounted) {
        context.showToast(
          enable
              ? s.t(
                  '已开启「${preset.nameZh}」联动转发${(c.isTunEnabled && preset.broadcastPort != null) ? '与局域网广播' : ''}',
                  'Enabled ${preset.nameEn} forwarding',
                )
              : s.t(
                  '已关闭「${preset.nameZh}」联动转发',
                  'Disabled ${preset.nameEn} forwarding',
                ),
        );
      }
    } catch (e) {
      if (mounted) context.showToast(e.toString());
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
    final remoteIpCtrl = TextEditingController();
    var proto = 'tcp';
    var submitting = false;
    String? errorMsg;

    final ok = await showMd3Dialog<bool>(
      context: context,
      builder: (ctx) => DialogControllerScope(
        notifiers: [nameCtrl, localPortCtrl, remotePortCtrl, remoteIpCtrl],
        child: StatefulBuilder(
          builder: (ctx, setDialogState) => AlertDialog(
            icon: const Icon(Icons.add_road_rounded),
            title: Text(s.t('添加自定义端口转发', 'Add Custom Port Forward')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 500),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  TextField(
                    controller: nameCtrl,
                    decoration: InputDecoration(
                      labelText: s.t('应用 / 规则名称', 'App / Rule Name'),
                      hintText: s.t('输入应用或规则名称', 'Enter app or rule name'),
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
                          onChanged: (_) {
                            if (errorMsg != null) {
                              setDialogState(() => errorMsg = null);
                            }
                          },
                          decoration: InputDecoration(
                            labelText: s.t('本机端口', 'Local Port'),
                            hintText: '25565',
                          ),
                        ),
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: TextField(
                          controller: remotePortCtrl,
                          keyboardType: TextInputType.number,
                          onChanged: (_) {
                            if (errorMsg != null) {
                              setDialogState(() => errorMsg = null);
                            }
                          },
                          decoration: InputDecoration(
                            labelText: c.isProMode
                                ? s.t('目标端口', 'Target Port')
                                : s.t('房主端口', 'Host Port'),
                            hintText: '25565',
                          ),
                        ),
                      ),
                    ],
                  ),
                  if (c.isProMode) ...[
                    const SizedBox(height: 10),
                    TextField(
                      controller: remoteIpCtrl,
                      onChanged: (_) {
                        if (errorMsg != null) {
                          setDialogState(() => errorMsg = null);
                        }
                      },
                      decoration: InputDecoration(
                        labelText: s.t(
                          '目标设备 IP（可选，留空默认房主）',
                          'Target IP (Optional, defaults to Host)',
                        ),
                        hintText: '10.144.144.10',
                        helperText: s.t(
                          '免 VPN / 免权限模式下可分别映射房间内多台主机或远端内网设备',
                          'Forward to any room peer or routed LAN device in No-TUN mode',
                        ),
                        prefixIcon: const Icon(Icons.lan_outlined, size: 19),
                      ),
                    ),
                  ],
                  if (errorMsg != null) ...[
                    const SizedBox(height: 8),
                    Text(
                      errorMsg!,
                      style: TextStyle(
                        color: Theme.of(ctx).colorScheme.error,
                        fontSize: 12.5,
                      ),
                    ),
                  ],
                ],
              ),
            ),
            actions: [
              TextButton(
                onPressed: submitting ? null : () => Navigator.pop(ctx, false),
                child: Text(s.t('取消', 'Cancel')),
              ),
              FilledButton(
                onPressed: submitting
                    ? null
                    : () async {
                        final lp = int.tryParse(localPortCtrl.text.trim()) ?? 0;
                        final rp =
                            int.tryParse(remotePortCtrl.text.trim()) ?? lp;
                        if (lp <= 0 || lp > 65535 || rp <= 0 || rp > 65535) {
                          setDialogState(
                            () => errorMsg = s.t(
                              '请输入有效的端口号 (1~65535)',
                              'Invalid port (1-65535)',
                            ),
                          );
                          return;
                        }
                        setDialogState(() {
                          submitting = true;
                          errorMsg = null;
                        });
                        try {
                          await c.addPortForward(
                            name: nameCtrl.text.trim(),
                            protocol: proto,
                            localPort: lp,
                            remotePort: rp,
                            remoteIp: c.isProMode &&
                                    remoteIpCtrl.text.trim().isNotEmpty
                                ? remoteIpCtrl.text.trim()
                                : null,
                          );
                          if (ctx.mounted) Navigator.pop(ctx, true);
                        } catch (e) {
                          if (ctx.mounted) {
                            setDialogState(() {
                              submitting = false;
                              errorMsg = e.toString();
                            });
                          }
                        }
                      },
                child: Text(
                  submitting ? s.t('添加中...', 'Adding...') : s.t('添加并生效', 'Add'),
                ),
              ),
            ],
          ),
        ),
      ),
    );

    if (ok == true && mounted) {
      context.showToast(
        Platform.isAndroid
            ? s.t('端口映射已添加（免 VPN 模式热生效）', 'Port rule added')
            : s.t('端口映射已添加（免权限模式自动热生效）', 'Port rule added'),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final snap = c.snapshot;
    final genericPresets =
        c.presets.where((p) => !p.requiresSpecialAdapter).toList();

    return LayoutBuilder(
      builder: (ctx, outerBox) {
        final hPad = outerBox.maxWidth >= 600 ? 24.0 : 14.0;
        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(hPad, 8, hPad, 32),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 920),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _buildModeBannerCard(context),
                  const SizedBox(height: 14),
                  _buildPresetsCard(context, genericPresets),
                  const SizedBox(height: 14),
                  _buildBroadcastRelayCard(context, snap.broadcastRelay),
                  const SizedBox(height: 14),
                  _buildPortForwardsCard(context, snap.portForwards),
                  if (!Platform.isAndroid) ...[
                    const SizedBox(height: 14),
                    _buildSpecialPluginsCard(context, snap.civ6),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildModeBannerCard(BuildContext context) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final tunOn = c.isTunEnabled;
    final hostIp = c.snapshot.session.hostVirtualIp.isNotEmpty
        ? c.snapshot.session.hostVirtualIp
        : '10.144.144.1';

    final actionWidget = !tunOn
        ? FilledButton.tonalIcon(
            onPressed: (!c.coreConnected || c.busy)
                ? null
                : () => handleTunToggle(context, c, true),
            icon: const Icon(Icons.bolt_rounded, size: 17),
            label: Text(s.t('一键切到 TUN', 'Switch to TUN')),
          )
        : TonalBadge(
            icon: Icons.check_circle_outline_rounded,
            backgroundColor: cs.primaryContainer,
            foregroundColor: cs.onPrimaryContainer,
            label: s.t('免配端口', 'Zero-Config'),
          );

    return CommonCard(
      color: tunOn
          ? cs.primaryContainer.withValues(alpha: 0.48)
          : cs.surfaceContainerLow,
      borderColor:
          tunOn ? cs.primary.withValues(alpha: 0.45) : cs.outlineVariant,
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isNarrow = box.maxWidth < 460;
          final headerRow = Row(
            children: [
              CircleAvatar(
                radius: 20,
                backgroundColor:
                    tunOn ? cs.primaryContainer : cs.secondaryContainer,
                foregroundColor:
                    tunOn ? cs.onPrimaryContainer : cs.onSecondaryContainer,
                child: Icon(
                  tunOn ? Icons.router_outlined : Icons.swap_horiz_rounded,
                  size: 20,
                ),
              ),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      tunOn
                          ? s.t('虚拟局域网 (TUN) 已启用', 'Virtual LAN (TUN) Active')
                          : (Platform.isAndroid
                              ? s.t('免 VPN 端口隧道模式', 'No-TUN Port Tunnel Active')
                              : s.t('免权限端口隧道模式', 'Driver-free No-TUN Active')),
                      style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w700),
                    ),
                    const SizedBox(height: 3),
                    Text(
                      tunOn
                          ? s.t(
                              '在游戏或远程工具中直接连接房主 IP（$hostIp）即可互通；自动发现请开启下方广播转发。',
                              'Connect directly via host virtual IP ($hostIp); enable broadcast relay for LAN auto-discovery.',
                            )
                          : s.t(
                              '打开下方应用开关会自动配置端口转发；建议一键切到 TUN 省去端口配置。',
                              'Toggle any app below to auto-forward its ports, or switch to TUN with one click.',
                            ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              if (!isNarrow) ...[
                const SizedBox(width: 12),
                actionWidget,
              ],
            ],
          );

          if (!isNarrow) return headerRow;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              headerRow,
              const SizedBox(height: 10),
              Align(
                alignment: Alignment.centerRight,
                child: actionWidget,
              ),
            ],
          );
        },
      ),
    );
  }

  Widget _buildPresetsCard(BuildContext context, List<GamePreset> presets) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    final visiblePresets = presets.where((p) {
      if (_presetFilter == 'remote') return p.category == 'remote';
      if (_presetFilter == 'game') return p.category != 'remote';
      return true;
    }).toList();

    final snap = c.snapshot;
    final targetRoomLabel = snap.session.isActive
        ? (snap.session.label.isNotEmpty
            ? snap.session.label
            : snap.session.roomName)
        : (snap.activeRoom?.label ?? '');

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.widgets_outlined,
            title: s.t('常用应用预设', 'App & Game Presets'),
            trailing: Wrap(
              spacing: 4,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                if (targetRoomLabel.isNotEmpty)
                  TonalBadge(label: targetRoomLabel),
                if (!Platform.isAndroid)
                  TextButton.icon(
                    onPressed: c.coreConnected
                        ? () async {
                            try {
                              final path = await c.openPluginsDirectory();
                              if (context.mounted && path.isNotEmpty) {
                                context.showToast(
                                  s.t('已打开插件目录（放入 .json 后点刷新）', 'Opened plugins folder'),
                                );
                              }
                            } catch (e) {
                              if (context.mounted) {
                                context.showToast(e.toString());
                              }
                            }
                          }
                        : null,
                    icon: const Icon(Icons.folder_open_rounded, size: 16),
                    label: Text(s.t('插件目录', 'Plugins')),
                  ),
                IconButton(
                  tooltip: s.t('重新加载外部 JSON 插件', 'Reload JSON Plugins'),
                  visualDensity: VisualDensity.compact,
                  onPressed: c.coreConnected
                      ? () async {
                          await c.reloadGamePresets();
                          if (context.mounted) {
                            context.showToast(
                              s.t('已刷新应用预设与外部插件', 'Reloaded presets'),
                            );
                          }
                        }
                      : null,
                  icon: const Icon(Icons.refresh_rounded, size: 18),
                ),
                TonalBadge(
                  label: s.t(
                    '已开 ${presets.where(c.isPresetEnabled).length}/${presets.length}',
                    '${presets.where(c.isPresetEnabled).length}/${presets.length} On',
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 6),
          Text(
            s.t(
              '涵盖局域网游戏与远程桌面 / 串流 / SSH / SMB，按当前房间独立生效，切换房间自动隔离。',
              'Covers LAN games, RDP, Streaming, SSH & SMB; scoped per room automatically.',
            ),
            style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 6,
            children: [
              ChoiceChip(
                showCheckmark: false,
                visualDensity: VisualDensity.compact,
                label: Text(s.t('全部', 'All')),
                selected: _presetFilter == 'all',
                onSelected: (_) => setState(() => _presetFilter = 'all'),
              ),
              ChoiceChip(
                showCheckmark: false,
                visualDensity: VisualDensity.compact,
                label: Text(s.t('游戏', 'Games')),
                selected: _presetFilter == 'game',
                onSelected: (_) => setState(() => _presetFilter = 'game'),
              ),
              ChoiceChip(
                showCheckmark: false,
                visualDensity: VisualDensity.compact,
                label: Text(s.t('远程工具', 'Remote')),
                selected: _presetFilter == 'remote',
                onSelected: (_) => setState(() => _presetFilter = 'remote'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          if (presets.isEmpty)
            Text(
              s.t('正在从引擎加载预设...', 'Loading presets...'),
              style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
            )
          else
            LayoutBuilder(
              builder: (ctx, box) {
                final cols = box.maxWidth >= 760
                    ? 3
                    : box.maxWidth >= 480
                        ? 2
                        : 1;
                const spacing = 12.0;

                Widget buildPresetCard(GamePreset p) {
                  final active = c.isPresetEnabled(p);
                  final busyThis = _togglingPresets.contains(p.id);
                  final fullPortsSummary = p.ports
                      .map((pp) => '${pp.protocol.toUpperCase()} ${pp.port}')
                      .join(' / ');
                  final compactPortsSummary = p.ports.length <= 2
                      ? fullPortsSummary
                      : '${p.ports.take(2).map((pp) => '${pp.protocol.toUpperCase()} ${pp.port}').join(' / ')} +${p.ports.length - 2}';

                  return CommonCard(
                    selected: active,
                    padding: const EdgeInsets.all(14),
                    onTap: !c.coreConnected
                        ? null
                        : () {
                            if (!busyThis) {
                              _onTogglePreset(p, !active);
                            }
                          },
                    child: ConstrainedBox(
                      constraints: BoxConstraints(
                        minHeight: cols > 1 ? 116 : 0,
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Column(
                            mainAxisSize: MainAxisSize.min,
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Row(
                                children: [
                                  Expanded(
                                    child: Text(
                                      s.isZh ? p.nameZh : p.nameEn,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: tt.titleSmall?.copyWith(
                                        fontWeight: FontWeight.w700,
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 6),
                                  SizedBox(
                                    height: 30,
                                    child: FittedBox(
                                      fit: BoxFit.contain,
                                      child: Switch(
                                        value: active,
                                        onChanged: !c.coreConnected
                                            ? null
                                            : (v) {
                                                if (!busyThis) {
                                                  _onTogglePreset(p, v);
                                                }
                                              },
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                              const SizedBox(height: 6),
                              Text(
                                s.isZh ? p.descriptionZh : p.descriptionEn,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: tt.bodySmall
                                    ?.copyWith(color: cs.onSurfaceVariant),
                              ),
                            ],
                          ),
                          Padding(
                            padding: const EdgeInsets.only(top: 10),
                            child: Wrap(
                              spacing: 6,
                              runSpacing: 6,
                              children: [
                                Tooltip(
                                  message: fullPortsSummary,
                                  child: TonalBadge(
                                    backgroundColor: active
                                        ? cs.primaryContainer
                                        : cs.surfaceContainerHighest,
                                    foregroundColor: active
                                        ? cs.onPrimaryContainer
                                        : cs.onSurfaceVariant,
                                    label: compactPortsSummary,
                                  ),
                                ),
                                if (p.category == 'remote')
                                  TonalBadge(
                                    icon: Icons.desktop_windows_outlined,
                                    label: s.t('远程', 'Remote'),
                                  ),
                                if (p.broadcastPort != null)
                                  TonalBadge(
                                    icon: Icons.campaign_outlined,
                                    label: s.t('广播', 'Broadcast'),
                                  ),
                                if (p.isExternalPlugin)
                                  TonalBadge(
                                    icon: Icons.extension_outlined,
                                    label: s.t('插件', 'Plugin'),
                                  ),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                }

                if (cols == 1) {
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      for (var i = 0; i < visiblePresets.length; i++) ...[
                        if (i > 0) const SizedBox(height: spacing),
                        buildPresetCard(visiblePresets[i]),
                      ],
                    ],
                  );
                }

                final rowCount = (visiblePresets.length + cols - 1) ~/ cols;
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (var row = 0; row < rowCount; row++) ...[
                      if (row > 0) const SizedBox(height: spacing),
                      IntrinsicHeight(
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            for (var col = 0; col < cols; col++) ...[
                              if (col > 0) const SizedBox(width: spacing),
                              Expanded(
                                child: (row * cols + col <
                                        visiblePresets.length)
                                    ? buildPresetCard(
                                        visiblePresets[row * cols + col],
                                      )
                                    : const SizedBox.shrink(),
                              ),
                            ],
                          ],
                        ),
                      ),
                    ],
                  ],
                );
              },
            ),
        ],
      ),
    );
  }

  Future<void> _showAddBroadcastPortDialog(List<int> currentPorts) async {
    final c = widget.controller;
    final s = c.strings;
    final portCtrl = TextEditingController();
    var submitting = false;
    String? errorMsg;

    final addedPort = await showMd3Dialog<int>(
      context: context,
      builder: (ctx) => DialogControllerScope(
        notifiers: [portCtrl],
        child: StatefulBuilder(
          builder: (ctx, setDialogState) => AlertDialog(
            icon: const Icon(Icons.campaign_outlined),
            title: Text(s.t('添加当前房间广播端口 (UDP)', 'Add Room Broadcast Port')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 480),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    s.t(
                      '仅对当前房间生效，可点选常见游戏端口或输入自定义 UDP 端口：',
                      'Applies to this room only. Pick a common port or enter a custom UDP port:',
                    ),
                    style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                          color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                          height: 1.4,
                        ),
                  ),
                  const SizedBox(height: 10),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      for (final quick in const [
                        (4445, 'MC Java · 4445'),
                        (19132, 'MC 基岩 · 19132'),
                        (27015, 'Source · 27015'),
                      ])
                        ActionChip(
                          visualDensity: VisualDensity.compact,
                          label: Text(quick.$2),
                          onPressed: submitting
                              ? null
                              : () {
                                  portCtrl.text = '${quick.$1}';
                                  setDialogState(() => errorMsg = null);
                                },
                        ),
                    ],
                  ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: portCtrl,
                    autofocus: true,
                    keyboardType: TextInputType.number,
                    onChanged: (_) {
                      if (errorMsg != null) {
                        setDialogState(() => errorMsg = null);
                      }
                    },
                    decoration: InputDecoration(
                      labelText: s.t('UDP 端口号 (1024-65535)', 'UDP Port (1024-65535)'),
                      hintText: '19132',
                      errorText: errorMsg,
                    ),
                  ),
                ],
              ),
            ),
            actions: [
              TextButton(
                onPressed: submitting ? null : () => Navigator.pop(ctx),
                child: Text(s.t('取消', 'Cancel')),
              ),
              FilledButton(
                onPressed: submitting
                    ? null
                    : () async {
                        final p = int.tryParse(portCtrl.text.trim()) ?? 0;
                        if (p < 1024 ||
                            p > 65535 ||
                            p == 1900 ||
                            p == 5353 ||
                            p == 17892) {
                          setDialogState(
                            () => errorMsg = s.t(
                              '请输入 1024~65535 非保留 UDP 端口',
                              'Enter a non-reserved port (1024-65535)',
                            ),
                          );
                          return;
                        }
                        setDialogState(() {
                          submitting = true;
                          errorMsg = null;
                        });
                        try {
                          final nextPorts = <int>{...currentPorts, p}.toList()
                            ..sort();
                          final activeSid = c.snapshot.session.sessionId;
                          await c.toggleBroadcastRelay(
                            true,
                            ports: nextPorts,
                            sessionId: activeSid.isNotEmpty ? activeSid : null,
                          );
                          if (ctx.mounted) Navigator.pop(ctx, p);
                        } catch (e) {
                          if (ctx.mounted) {
                            setDialogState(() {
                              submitting = false;
                              errorMsg = e.toString();
                            });
                          }
                        }
                      },
                child: Text(
                  submitting
                      ? s.t('应用中...', 'Applying...')
                      : s.t('添加并启用', 'Add & Enable'),
                ),
              ),
            ],
          ),
        ),
      ),
    );
    if (addedPort != null && mounted) {
      context.showToast(s.t('已添加广播端口 UDP $addedPort', 'Added UDP $addedPort'));
    }
  }

  Widget _buildBroadcastRelayCard(
    BuildContext context,
    BroadcastRelayStatus relay,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final snap = c.snapshot;
    final isSessionActive = snap.session.isActive;
    final targetRoomLabel = isSessionActive
        ? (snap.session.label.isNotEmpty
            ? snap.session.label
            : snap.session.roomName)
        : (snap.activeRoom?.label ?? '');
    final effectiveEnabled = isSessionActive
        ? (relay.enabled &&
            (relay.ownerSessionId == null ||
                relay.ownerSessionId == snap.session.sessionId))
        : (snap.activeRoom?.broadcastRelay ?? false);
    RoomProfile? focusedRoomProfile;
    if (isSessionActive && snap.session.roomId != null) {
      for (final r in snap.rooms) {
        if (r.id == snap.session.roomId) {
          focusedRoomProfile = r;
          break;
        }
      }
    }
    focusedRoomProfile ??= snap.activeRoom;
    final roomSavedPorts = focusedRoomProfile?.broadcastPorts ?? const <int>[];
    final displayPorts = effectiveEnabled && isSessionActive && relay.ports.isNotEmpty
        ? relay.ports
        : (roomSavedPorts.isEmpty ? const [4445] : roomSavedPorts);

    return CommonCard(
      selected: effectiveEnabled,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              CircleAvatar(
                radius: 20,
                backgroundColor: effectiveEnabled
                    ? cs.primaryContainer
                    : cs.surfaceContainerHighest,
                foregroundColor: effectiveEnabled
                    ? cs.onPrimaryContainer
                    : cs.onSurfaceVariant,
                child: const Icon(Icons.campaign_outlined, size: 20),
              ),
              const SizedBox(width: 14),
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
                          s.t('当前房间局域网广播转发', 'Room LAN Broadcast Relay'),
                          style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w700),
                        ),
                        if (targetRoomLabel.isNotEmpty)
                          TonalBadge(label: targetRoomLabel),
                      ],
                    ),
                    const SizedBox(height: 2),
                    Text(
                      !c.isTunEnabled
                          ? (Platform.isAndroid
                              ? s.t('仅 TUN 模式生效（免 VPN 模式不建虚拟网卡）。', 'Requires TUN mode.')
                              : s.t(
                                  '仅 TUN 模式生效（免权限模式不建虚拟网卡）。',
                                  'Requires TUN mode.',
                                ))
                          : isSessionActive
                              ? (effectiveEnabled
                                  ? s.t(
                                      '当前房间运行中 · 监听局域网 UDP 广播端口（自动发现房间与服务）',
                                      'Active for this room · relaying LAN discovery broadcasts',
                                    )
                                  : s.t(
                                      '默认关闭 · 仅对当前房间按需开启（多连互不抢端口）',
                                      'Off by default · per-room opt-in (multi-connect safe)',
                                    ))
                              : (effectiveEnabled
                                  ? s.t(
                                      '已为当前选中房间启用 · TUN 联机后自动运行。',
                                      'Enabled for selected room · auto-starts with TUN.',
                                    )
                                  : s.t(
                                      '默认关闭 · 仅在需要局域网自动发现的房间单独开启。',
                                      'Off by default · enable only for rooms needing LAN discovery.',
                                    )),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              Switch(
                value: effectiveEnabled,
                onChanged: (c.coreConnected && (c.isTunEnabled || effectiveEnabled))
                    ? (v) async {
                        try {
                          await c.toggleBroadcastRelay(
                            v,
                            sessionId: isSessionActive &&
                                    snap.session.sessionId.isNotEmpty
                                ? snap.session.sessionId
                                : null,
                          );
                        } catch (e) {
                          if (context.mounted) context.showToast(e.toString());
                        }
                      }
                    : null,
              ),
            ],
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              for (final p in displayPorts)
                InputChip(
                  visualDensity: VisualDensity.compact,
                  materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  backgroundColor: effectiveEnabled
                      ? cs.primaryContainer
                      : cs.surfaceContainerHighest,
                  side: BorderSide.none,
                  labelStyle: tt.labelSmall?.copyWith(
                    color: effectiveEnabled
                        ? cs.onPrimaryContainer
                        : cs.onSurfaceVariant,
                    fontWeight: FontWeight.w600,
                    fontFeatures: kTabularFigures,
                  ),
                  label: Text('UDP $p'),
                  onDeleted: (c.coreConnected &&
                          c.isTunEnabled &&
                          displayPorts.length > 1)
                      ? () async {
                          final next =
                              displayPorts.where((x) => x != p).toList();
                          try {
                            await c.toggleBroadcastRelay(
                              effectiveEnabled,
                              ports: next,
                              sessionId: isSessionActive &&
                                      snap.session.sessionId.isNotEmpty
                                  ? snap.session.sessionId
                                  : null,
                            );
                          } catch (e) {
                            if (context.mounted) {
                              context.showToast(e.toString());
                            }
                          }
                        }
                      : null,
                ),
              if (c.coreConnected && c.isTunEnabled)
                ActionChip(
                  visualDensity: VisualDensity.compact,
                  materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  avatar: Icon(Icons.add_rounded, size: 15, color: cs.primary),
                  label: Text(
                    s.t('添加端口', 'Add Port'),
                    style: tt.labelSmall?.copyWith(
                      color: cs.primary,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  onPressed: () => _showAddBroadcastPortDialog(displayPorts),
                ),
              if (isSessionActive && effectiveEnabled && relay.forwardedPackets > 0)
                TonalBadge(
                  label: s.t(
                    '已转发 ${relay.forwardedPackets} 包',
                    '${relay.forwardedPackets} pkts',
                  ),
                ),
              if (!isSessionActive && effectiveEnabled && c.isTunEnabled)
                TonalBadge(
                  label: s.t('待联机启动', 'Starts on connect'),
                ),
            ],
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

    final snap = c.snapshot;
    final targetRoomLabel = snap.session.isActive
        ? (snap.session.label.isNotEmpty
            ? snap.session.label
            : snap.session.roomName)
        : (snap.activeRoom?.label ?? '');

    return CommonCard(
      child: LayoutBuilder(
        builder: (ctx, cardBox) {
          final isNarrow = cardBox.maxWidth < 460;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              CardHeader(
                icon: Icons.swap_horiz_rounded,
                title: isNarrow
                    ? s.t('当前房间端口转发', 'Room Port Forwarding')
                    : (Platform.isAndroid
                        ? s.t('当前房间端口转发（仅免 VPN）', 'Room Port Forwarding')
                        : s.t('当前房间端口转发（仅免权限）', 'Room Port Forwarding')),
                trailing: Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    if (!isNarrow && targetRoomLabel.isNotEmpty)
                      TonalBadge(label: targetRoomLabel),
                    FilledButton.tonalIcon(
                      style: FilledButton.styleFrom(
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        minimumSize: const Size(0, 40),
                        padding: const EdgeInsets.symmetric(
                          horizontal: 14,
                          vertical: 0,
                        ),
                      ),
                      onPressed: c.coreConnected ? _showAddPortDialog : null,
                      icon: const Icon(Icons.add_rounded, size: 18),
                      label: Text(
                        s.t('自定义端口', 'Add Port'),
                        maxLines: 1,
                        softWrap: false,
                        style: const TextStyle(
                          fontSize: 13.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 4),
              Wrap(
                spacing: 8,
                runSpacing: 4,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  if (isNarrow && targetRoomLabel.isNotEmpty)
                    TonalBadge(label: targetRoomLabel),
                  Text(
                    Platform.isAndroid
                        ? s.t(
                            '绑定到当前房间，切换房间互不干扰（仅免 VPN 模式生效）',
                            'Bound to this room (No-TUN mode only)',
                          )
                        : s.t(
                            '绑定到当前房间，多连与切换房间互不干扰（仅免权限模式生效）',
                            'Bound to this room (No-TUN mode only)',
                          ),
                    style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                  ),
                ],
              ),
              const SizedBox(height: 10),
              if (rules.isEmpty)
                Text(
                  s.t('暂无规则。打开上方应用开关或点「自定义端口」添加。', 'No port rules yet.'),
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
                      visualDensity: const VisualDensity(vertical: -2),
                      contentPadding: EdgeInsets.symmetric(
                        horizontal: isNarrow ? 2 : 8,
                        vertical: 2,
                      ),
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
                        '127.0.0.1:${r.localPort}  →  ${(c.isProMode && r.remoteIp != null && r.remoteIp!.isNotEmpty) ? r.remoteIp : "Host"}:${r.remotePort}',
                        style: tt.bodySmall?.copyWith(
                          color: cs.onSurfaceVariant,
                          fontFeatures: kTabularFigures,
                        ),
                      ),
                      trailing: IconButton(
                        tooltip: s.t('删除规则', 'Delete'),
                        visualDensity: VisualDensity.compact,
                        onPressed: r.id.startsWith('opt-')
                            ? null
                            : () async {
                          final confirmed = await showMd3ConfirmDeleteDialog(
                            context: context,
                            title: s.t('删除端口转发规则？', 'Delete Port Forward?'),
                            message: s.t(
                              '确定删除「${r.name}」（${r.protocol.toUpperCase()} ${r.localPort} → ${r.remotePort}）吗？',
                              'Delete "${r.name}" (${r.protocol.toUpperCase()} ${r.localPort} → ${r.remotePort})?',
                            ),
                            confirmLabel: s.t('删除', 'Delete'),
                            cancelLabel: s.t('取消', 'Cancel'),
                          );
                          if (!confirmed || !context.mounted) return;
                          try {
                            await c.removePortForward(r.id);
                          } catch (e) {
                            if (context.mounted) {
                              context.showToast(e.toString());
                            }
                          }
                        },
                        icon: const Icon(
                          Icons.delete_outline_rounded,
                          size: 19,
                        ),
                      ),
                    );
                  },
                ),
            ],
          );
        },
      ),
    );
  }

  /// Dynamic collapsible section rendering all registered special-protocol game adapters (`snap.adapters`),
  /// strictly scoped per-room (multi-connect safe: switching rooms shows THAT room's adapter state).
  Widget _buildSpecialPluginsCard(
    BuildContext context,
    Civ6AdapterState civ6,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final snap = c.snapshot;
    final isSessionActive = snap.session.isActive;
    final targetRoomLabel = isSessionActive
        ? (snap.session.label.isNotEmpty
            ? snap.session.label
            : snap.session.roomName)
        : (snap.activeRoom?.label ?? '');
    RoomProfile? focusedRoomProfile;
    if (isSessionActive && snap.session.roomId != null) {
      for (final r in snap.rooms) {
        if (r.id == snap.session.roomId) {
          focusedRoomProfile = r;
          break;
        }
      }
    }
    focusedRoomProfile ??= snap.activeRoom;

    bool isAdapterEnabledForCurrentRoom(AdapterSummary adapter) {
      if (isSessionActive) {
        return adapter.enabled &&
            (adapter.ownerSessionId == null ||
                adapter.ownerSessionId == snap.session.sessionId);
      }
      if (adapter.id == 'civ6') {
        return focusedRoomProfile?.civ6Addon ?? false;
      }
      return adapter.enabled;
    }

    final adapters = snap.adapters;
    final activeCount =
        adapters.where(isAdapterEnabledForCurrentRoom).length;
    final anyEnabled = activeCount > 0;
    final civ6RunningForThisRoom = isSessionActive &&
        civ6.enabled &&
        (civ6.ownerSessionId == null ||
            civ6.ownerSessionId == snap.session.sessionId);

    return CommonCard(
      padding: EdgeInsets.zero,
      selected: anyEnabled,
      child: Theme(
        data: Theme.of(context).copyWith(
          dividerColor: Colors.transparent,
          listTileTheme: const ListTileThemeData(
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.all(Radius.circular(16)),
            ),
          ),
        ),
        child: ExpansionTile(
          initiallyExpanded: anyEnabled,
          shape: const Border(),
          collapsedShape: const Border(),
          tilePadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
          childrenPadding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
          leading: Icon(
            Icons.extension_outlined,
            color: anyEnabled ? cs.primary : cs.onSurfaceVariant,
          ),
          title: Wrap(
            spacing: 8,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                s.t('特殊游戏协议插件（按房间）', 'Special Game Plugins (Per-Room)'),
                style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w600),
              ),
              if (targetRoomLabel.isNotEmpty)
                TonalBadge(
                  label: s.t('当前房间：$targetRoomLabel', 'Room: $targetRoomLabel'),
                ),
              if (activeCount > 0)
                TonalBadge(
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  label: s.t('已启用 $activeCount 项', '$activeCount Active'),
                ),
            ],
          ),
          subtitle: Padding(
            padding: const EdgeInsets.only(top: 2),
            child: Text(
              s.t(
                '按当前房间独立配置，多连互不干扰，默认关闭',
                'Configured per room (multi-connect safe), off by default',
              ),
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
            ),
          ),
          children: [
            if (adapters.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 8),
                child: Text(
                  s.t('暂无可用协议插件', 'No protocol adapters registered'),
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                ),
              )
            else
              for (final adapter in adapters) ...[
                Divider(color: cs.outlineVariant.withValues(alpha: 0.45)),
                const SizedBox(height: 10),
                Builder(
                  builder: (ctx) {
                    final adapterEffectiveOn =
                        isAdapterEnabledForCurrentRoom(adapter);
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    s.isZh ? adapter.nameZh : adapter.nameEn,
                                    style: tt.titleSmall?.copyWith(
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                  const SizedBox(height: 2),
                                  Text(
                                    s.isZh
                                        ? adapter.descriptionZh
                                        : adapter.descriptionEn,
                                    style: tt.bodySmall?.copyWith(
                                      color: cs.onSurfaceVariant,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                            Switch(
                              value: adapterEffectiveOn,
                              onChanged: c.coreConnected
                                  ? (v) async {
                                      if (_togglingAdapters
                                          .contains(adapter.id)) {
                                        return;
                                      }
                                      setState(
                                        () => _togglingAdapters.add(adapter.id),
                                      );
                                      try {
                                        await c.toggleAdapter(
                                          adapter.id,
                                          v,
                                          targetHostIp:
                                              _civ6HostIpCtrl.text.trim(),
                                          sessionId: isSessionActive &&
                                                  snap.session.sessionId
                                                      .isNotEmpty
                                              ? snap.session.sessionId
                                              : null,
                                        );
                                      } catch (e) {
                                        if (context.mounted) {
                                          context.showToast(e.toString());
                                        }
                                      } finally {
                                        if (mounted) {
                                          setState(
                                            () => _togglingAdapters
                                                .remove(adapter.id),
                                          );
                                        }
                                      }
                                    }
                                  : null,
                            ),
                          ],
                        ),
                        if (adapterEffectiveOn) ...[
                          const SizedBox(height: 12),
                          if (adapter.id == 'civ6') ...[
                            Wrap(
                              spacing: 8,
                              runSpacing: 8,
                              children: [
                                if (!civ6RunningForThisRoom)
                                  TonalBadge(
                                    backgroundColor: cs.primaryContainer,
                                    foregroundColor: cs.onPrimaryContainer,
                                    label: s.t(
                                      '已为当前房间启用 · 连接后自动生效',
                                      'Enabled for room · starts on connect',
                                    ),
                                  )
                                else ...[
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
                                        ? s.t('游戏运行中', 'Game Running')
                                        : s.t('未检测到游戏进程', 'Game Not Running'),
                                  ),
                                  TonalBadge(
                                    label: civ6.roomPort62900Ready
                                        ? '62900 OK'
                                        : '62900 --',
                                  ),
                                  TonalBadge(
                                    label: civ6.sessionPort62056Ready
                                        ? '62056 OK'
                                        : '62056 --',
                                  ),
                                  TonalBadge(label: civ6.activeMode),
                                ],
                              ],
                            ),
                            const SizedBox(height: 12),
                          ],
                          if (isSessionActive) ...[
                            Row(
                              children: [
                                if (adapter.id == 'civ6')
                                  Expanded(
                                    child: TextField(
                                      controller: _civ6HostIpCtrl,
                                      decoration: InputDecoration(
                                        labelText: s.t(
                                          '房主虚拟 IP（留空自动跟随）',
                                          'Host Virtual IP (Auto)',
                                        ),
                                        hintText: c.snapshot.session
                                                .hostVirtualIp.isNotEmpty
                                            ? c.snapshot.session.hostVirtualIp
                                            : civ6.targetHostIp,
                                        prefixIcon: const Icon(
                                          Icons.radar_rounded,
                                          size: 18,
                                        ),
                                      ),
                                    ),
                                  ),
                                for (final act in adapter.actions) ...[
                                  if (adapter.id == 'civ6')
                                    const SizedBox(width: 10),
                                  FilledButton.tonalIcon(
                                    onPressed: _probingCiv6
                                        ? null
                                        : () async {
                                            setState(() => _probingCiv6 = true);
                                            try {
                                              final msg =
                                                  await c.runAdapterAction(
                                                adapter.id,
                                                act.id,
                                                targetHostIp:
                                                    adapter.id == 'civ6'
                                                        ? _civ6HostIpCtrl.text
                                                            .trim()
                                                        : null,
                                              );
                                              if (context.mounted) {
                                                context.showToast(msg);
                                              }
                                            } catch (e) {
                                              if (context.mounted) {
                                                context.showToast(e.toString());
                                              }
                                            } finally {
                                              if (mounted) {
                                                setState(
                                                  () => _probingCiv6 = false,
                                                );
                                              }
                                            }
                                          },
                                    icon: _probingCiv6
                                        ? const SizedBox(
                                            width: 14,
                                            height: 14,
                                            child: CircularProgressIndicator(
                                              strokeWidth: 2,
                                            ),
                                          )
                                        : const Icon(
                                            Icons.radar_rounded,
                                            size: 17,
                                          ),
                                    label: Text(
                                      s.isZh ? act.labelZh : act.labelEn,
                                    ),
                                  ),
                                ],
                              ],
                            ),
                            if (civ6RunningForThisRoom ||
                                adapter.id != 'civ6') ...[
                              const SizedBox(height: 8),
                              Text(
                                adapter.id == 'civ6'
                                    ? '${adapter.statusText}  ·  62900: ${civ6.discoveryRequests}/${civ6.discoveryResponses}  ·  62056: ${civ6.sessionTxPackets}/${civ6.sessionRxPackets}'
                                    : adapter.statusText,
                                style: tt.bodySmall?.copyWith(
                                  color: cs.onSurfaceVariant,
                                  fontFeatures: kTabularFigures,
                                ),
                              ),
                            ],
                          ],
                        ],
                      ],
                    );
                  },
                ),
              ],
          ],
        ),
      ),
    );
  }
}
