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
import '../widgets/tun_helper.dart';

/// Unified Apps, Broadcast & Game Adapters page, scoped per room.
/// TUN mode promotes broadcast relay and the Civ VI adapter; No-TUN mode promotes
/// app presets and port forward rules.
class GamesPage extends StatefulWidget {
  const GamesPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<GamesPage> createState() => _GamesPageState();
}

class _GamesPageState extends State<GamesPage> {
  final _civ6HostIpCtrl = TextEditingController();
  final Set<String> _togglingPresets = {};
  final Set<String> _togglingAdapters = {};
  String _presetFilter = 'all'; // 'all' | 'game' | 'remote'
  bool _probingCiv6 = false;
  bool _showNoTunSectionInTun = false;
  bool _showCiv6CustomIp = false;
  String? _lastCiv6ScopeKey;

  @override
  void dispose() {
    _civ6HostIpCtrl.dispose();
    super.dispose();
  }

  String _targetRoomLabel(AppSnapshot snap) {
    if (snap.session.isActive) {
      return snap.session.label.isNotEmpty
          ? snap.session.label
          : snap.session.roomName;
    }
    return snap.activeRoom?.label ?? '';
  }

  RoomProfile? _focusedRoomProfile(AppSnapshot snap) {
    if (snap.session.isActive) {
      if (snap.session.roomId == null) return null;
      for (final r in snap.rooms) {
        if (r.id == snap.session.roomId) return r;
      }
      return null;
    }
    return snap.activeRoom;
  }

  String _currentBusyScope(AppSnapshot snap) {
    if (snap.session.isActive && snap.session.sessionId.isNotEmpty) {
      return 'sess:${snap.session.sessionId}';
    }
    return 'room:${_focusedRoomProfile(snap)?.id ?? 'none'}';
  }

  Future<void> _onTogglePreset(GamePreset preset, bool enable) async {
    final c = widget.controller;
    final s = c.strings;
    final snap = c.snapshot;
    final targetRoomId = _focusedRoomProfile(snap)?.id;
    final pinnedSessionId = snap.session.sessionId;
    final isTunEnabled = c.isTunEnabled;
    final busyKey = '${_currentBusyScope(snap)}|${preset.id}';
    setState(() => _togglingPresets.add(busyKey));
    try {
      await c.toggleGamePreset(
        preset,
        enable,
        roomId: targetRoomId,
        sessionId: pinnedSessionId,
      );
      if (mounted) {
        final broadcastNote = (isTunEnabled && preset.broadcastPort != null)
            ? s.t('与局域网广播', ' & LAN broadcast')
            : '';
        context.showToast(
          enable
              ? s.t(
                  '已开启「${preset.nameZh}」联动转发$broadcastNote',
                  'Enabled ${preset.nameEn} forwarding$broadcastNote',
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
        setState(() => _togglingPresets.remove(busyKey));
      }
    }
  }

  Future<void> _showAddPortDialog() async {
    final c = widget.controller;
    final s = c.strings;
    final initialSnap = c.snapshot;
    final pinnedRoomId = _focusedRoomProfile(initialSnap)?.id;
    final pinnedSessionId = initialSnap.session.sessionId;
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
            insetPadding: AppBreakpoints.dialogInsetPadding(ctx),
            icon: const Icon(Icons.add_road_rounded),
            title: Text(s.t('添加自定义端口转发', 'Add Custom Port Forward')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 500),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                  TextField(
                    controller: nameCtrl,
                    decoration: InputDecoration(
                      labelText: s.t('应用 / 规则名称', 'App / Rule Name'),
                    ),
                  ),
                  const SizedBox(height: 12),
                  SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: SegmentedButton<String>(
                      segments: const [
                        ButtonSegment(value: 'tcp', label: Text('TCP')),
                        ButtonSegment(value: 'udp', label: Text('UDP')),
                        ButtonSegment(value: 'both', label: Text('TCP+UDP')),
                      ],
                      selected: {proto},
                      onSelectionChanged: (v) =>
                          setDialogState(() => proto = v.first),
                    ),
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
                          '目标设备 IP',
                          'Target IP (Optional, defaults to Host)',
                        ),
                        hintText: '10.144.144.10',
                        helperText: Platform.isAndroid
                            ? s.t(
                                '免 VPN 模式下可分别映射房间内多台主机或远端内网设备',
                                'Forward to any room peer or routed LAN device in No-VPN mode',
                              )
                            : s.t(
                                '免权限模式下可分别映射房间内多台主机或远端内网设备',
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
                        final curSnap = c.snapshot;
                        final curRoomId = _focusedRoomProfile(curSnap)?.id;
                        final curSid = curSnap.session.sessionId;
                        if (curRoomId != pinnedRoomId ||
                            (pinnedSessionId.isNotEmpty &&
                                curSid != pinnedSessionId)) {
                          setDialogState(
                            () => errorMsg = s.t(
                              '当前焦点房间已切换或断开，请重新打开弹窗再添加',
                              'Focused room changed or disconnected — please reopen this dialog',
                            ),
                          );
                          return;
                        }
                        final lp = int.tryParse(localPortCtrl.text.trim()) ?? 0;
                        final rawRemotePort = remotePortCtrl.text.trim();
                        final rp = rawRemotePort.isEmpty
                            ? lp
                            : (int.tryParse(rawRemotePort) ?? 0);
                        if (lp <= 0 || lp > 65535 || rp <= 0 || rp > 65535) {
                          setDialogState(
                            () => errorMsg = s.t(
                              '请输入有效的端口号（1–65535）',
                              'Invalid port (1–65535)',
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
                            roomId: pinnedRoomId,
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
                  submitting ? s.t('添加中…', 'Adding…') : s.t('添加并生效', 'Add'),
                ),
              ),
            ],
          ),
        ),
      ),
    );

    if (ok == true && mounted) {
      context.showToast(s.t('端口转发已添加', 'Port rule added'));
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final snap = c.snapshot;
    final civ6ScopeKey = snap.session.isActive
        ? 'sess:${snap.session.sessionId}'
        : 'room:${snap.activeRoomId ?? ''}';
    if (_lastCiv6ScopeKey != null && _lastCiv6ScopeKey != civ6ScopeKey) {
      _lastCiv6ScopeKey = civ6ScopeKey;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        _civ6HostIpCtrl.clear();
        if (_showCiv6CustomIp) {
          setState(() => _showCiv6CustomIp = false);
        }
      });
    } else {
      _lastCiv6ScopeKey ??= civ6ScopeKey;
    }
    final genericPresets =
        c.presets.where((p) => !p.requiresSpecialAdapter).toList();
    final tunOn = c.isTunEnabled;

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
                  _buildModeBannerCard(context, snap),
                  const SizedBox(height: 14),
                  if (tunOn) ...[
                    // TUN mode: broadcast relay and Civ VI adapter run in TUN.
                    _buildBroadcastRelayCard(context, snap.broadcastRelay),
                    if (!Platform.isAndroid) ...[
                      const SizedBox(height: 14),
                      _buildSpecialPluginsCard(context, snap.civ6),
                    ],
                    const SizedBox(height: 14),
                    _buildTunPortForwardsAccordion(
                      context,
                      genericPresets,
                      snap.portForwards,
                    ),
                  ] else ...[
                    // No-TUN mode: presets and port forward rules are primary.
                    _buildPresetsCard(context, genericPresets),
                    const SizedBox(height: 14),
                    _buildPortForwardsCard(context, snap.portForwards),
                    if (!Platform.isAndroid) ...[
                      const SizedBox(height: 14),
                      _buildSpecialPluginsCard(context, snap.civ6),
                    ],
                    const SizedBox(height: 14),
                    _buildBroadcastRelayCard(context, snap.broadcastRelay),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildModeBannerCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final tunOn = c.isTunEnabled;
    final hostIp = snap.session.hostVirtualIp.isNotEmpty
        ? snap.session.hostVirtualIp
        : '10.144.144.1';
    final roomLabel = _targetRoomLabel(snap);
    final isLive = snap.session.isActive;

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
            label: s.t('全端口直通', 'All Ports Open'),
          );

    final isDark = Theme.of(context).brightness == Brightness.dark;
    return CommonCard(
      color: tunOn
          ? cs.primaryContainer.withValues(alpha: isDark ? 0.30 : 0.44)
          : cs.surfaceContainerLow,
      borderColor: tunOn
          ? cs.primary.withValues(alpha: isDark ? 0.30 : 0.42)
          : cs.outlineVariant.withValues(alpha: isDark ? 0.80 : 0.55),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isNarrow = AppBreakpoints.isCompactToolbar(box.maxWidth);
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
                    Wrap(
                      spacing: 8,
                      runSpacing: 4,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        Text(
                          tunOn
                              ? s.t('虚拟局域网（TUN）已启用', 'Virtual LAN (TUN) Active')
                              : (Platform.isAndroid
                                  ? s.t('免 VPN 端口隧道模式', 'No-VPN Port Tunnel')
                                  : s.t('免权限端口隧道模式', 'No-TUN Port Tunnel')),
                          style: tt.titleSmall
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                        if (roomLabel.isNotEmpty)
                          TonalBadge(
                            backgroundColor: isLive
                                ? cs.secondaryContainer
                                : cs.surfaceContainerHighest,
                            foregroundColor: isLive
                                ? cs.onSecondaryContainer
                                : cs.onSurfaceVariant,
                            label: isLive
                                ? s.t('生效房间：$roomLabel', 'Live: $roomLabel')
                                : s.t('当前房间：$roomLabel', 'Room: $roomLabel'),
                          ),
                      ],
                    ),
                    const SizedBox(height: 5),
                    if (tunOn)
                      Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          Text(
                            s.t('直连房主 IP', 'Connect directly to'),
                            style: tt.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                              height: 1.4,
                            ),
                          ),
                          Material(
                            color: cs.primaryContainer.withValues(alpha: 0.72),
                            shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(8),
                              side: BorderSide(
                                color: cs.primary.withValues(alpha: 0.35),
                              ),
                            ),
                            clipBehavior: Clip.antiAlias,
                            child: InkWell(
                              onTap: () async {
                                await Clipboard.setData(
                                  ClipboardData(text: hostIp),
                                );
                                if (context.mounted) {
                                  context.showToast(
                                    s.t('已复制 $hostIp', 'Copied $hostIp'),
                                  );
                                }
                              },
                              child: Padding(
                                padding: EdgeInsets.fromLTRB(
                                  8,
                                  3,
                                  7,
                                  3 + kWindowsCjkButtonBottomLift,
                                ),
                                child: FittedBox(
                                  fit: BoxFit.scaleDown,
                                  alignment: Alignment.centerLeft,
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: [
                                      Text(
                                        hostIp,
                                        style: tt.labelLarge?.copyWith(
                                          fontSize: 13.5,
                                          fontWeight: FontWeight.w800,
                                          color: cs.onPrimaryContainer,
                                          fontFeatures: kTabularFigures,
                                        ),
                                      ),
                                      const SizedBox(width: 5),
                                      Icon(
                                        Icons.copy_rounded,
                                        size: 13.5,
                                        color: cs.primary,
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                          Text(
                            s.t(
                              '即可；需自动搜房可开启下方广播转发。',
                              '— no port forwarding needed; enable broadcast below for LAN discovery.',
                            ),
                            style: tt.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                              height: 1.4,
                            ),
                          ),
                        ],
                      )
                    else
                      Text(
                        s.t(
                          '开启预设或添加规则后，在应用中连接 127.0.0.1:端口。',
                          'Enable a preset or add a rule below, then connect to 127.0.0.1:<port>.',
                        ),
                        style: tt.bodySmall?.copyWith(
                          color: cs.onSurfaceVariant,
                          height: 1.4,
                        ),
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
              Align(alignment: Alignment.centerRight, child: actionWidget),
            ],
          );
        },
      ),
    );
  }

  /// Collapsible No-TUN port presets & forward rules card used in TUN mode.
  Widget _buildTunPortForwardsAccordion(
    BuildContext context,
    List<GamePreset> presets,
    List<PortForwardRule> rules,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        CommonCard(
          onTap: () =>
              setState(() => _showNoTunSectionInTun = !_showNoTunSectionInTun),
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 13),
          child: Row(
            children: [
              Icon(
                Icons.swap_horiz_rounded,
                size: 20,
                color: cs.onSurfaceVariant,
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
                          Platform.isAndroid
                              ? s.t(
                                  '免 VPN 模式端口转发与预设',
                                  'No-VPN Port Presets & Rules',
                                )
                              : s.t(
                                  '免权限模式端口转发与预设',
                                  'No-TUN Port Presets & Rules',
                                ),
                          style: tt.titleSmall
                              ?.copyWith(fontWeight: FontWeight.w600),
                        ),
                        TonalBadge(
                          backgroundColor: rules.isNotEmpty
                              ? cs.secondaryContainer
                              : cs.surfaceContainerHighest,
                          foregroundColor: rules.isNotEmpty
                              ? cs.onSecondaryContainer
                              : cs.onSurfaceVariant,
                          label: rules.isNotEmpty
                              ? s.t('已预置 ${rules.length} 条', '${rules.length} Saved')
                              : s.t('TUN 下无需配置', 'Not needed in TUN'),
                        ),
                      ],
                    ),
                    const SizedBox(height: 2),
                    Text(
                      Platform.isAndroid
                          ? s.t(
                              '当前 TUN 模式已全端口直通；如需为免 VPN 成员预配邀请端口，可展开设置。',
                              'TUN already passes all ports directly. Expand only to pre-configure ports for No-VPN peers.',
                            )
                          : s.t(
                              '当前 TUN 模式已全端口直通；如需为免权限成员预配邀请端口，可展开设置。',
                              'TUN already passes all ports directly. Expand only to pre-configure ports for No-TUN peers.',
                            ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              Icon(
                _showNoTunSectionInTun
                    ? Icons.expand_less_rounded
                    : Icons.expand_more_rounded,
                color: cs.onSurfaceVariant,
              ),
            ],
          ),
        ),
        if (_showNoTunSectionInTun) ...[
          const SizedBox(height: 12),
          _buildPresetsCard(context, presets),
          const SizedBox(height: 12),
          _buildPortForwardsCard(context, rules),
        ],
      ],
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

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.widgets_outlined,
            title: s.t('常用应用与游戏端口预设', 'App & Game Port Presets'),
            trailing: Wrap(
              spacing: 6,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                if (!Platform.isAndroid)
                  TextButton.icon(
                    style: TextButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                    ),
                    onPressed: c.coreConnected
                        ? () async {
                            try {
                              final dir = await c.openPluginsDirectory();
                              if (context.mounted && dir.isNotEmpty) {
                                context.showToast(
                                  s.t(
                                    '已打开外部插件目录: $dir',
                                    'Opened plugins folder: $dir',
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
                    icon: const Icon(Icons.folder_open_rounded, size: 16),
                    label: Text(s.t('插件目录', 'Plugins')),
                  ),
                IconButton(
                  tooltip: s.t('重新加载外部 JSON 插件', 'Reload JSON Plugins'),
                  visualDensity: VisualDensity.compact,
                  onPressed: c.coreConnected
                      ? () async {
                          try {
                            await c.reloadGamePresets();
                            if (context.mounted) {
                              context.showToast(
                                s.t('已刷新应用预设与外部插件', 'Reloaded presets'),
                              );
                            }
                          } catch (e) {
                            if (context.mounted) {
                              context.showToast(e.toString());
                            }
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
              '一键配置常用应用端口与局域网广播。',
              'Auto-adds 127.0.0.1 port forwards per room; LAN-discovery games also link broadcast ports in TUN.',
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
              s.t('正在从引擎加载预设…', 'Loading presets…'),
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
                  final busyThis = _togglingPresets
                      .contains('${_currentBusyScope(c.snapshot)}|${p.id}');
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
    final initialSnap = c.snapshot;
    final pinnedRoomId = _focusedRoomProfile(initialSnap)?.id;
    final pinnedSessionId = initialSnap.session.sessionId;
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
            title: Text(s.t('添加当前房间广播端口（UDP）', 'Add Room Broadcast Port')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 480),
              child: SingleChildScrollView(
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
                        (6112, '魔兽3 · 6112'),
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
                      labelText:
                          s.t('UDP 端口号（1024–65535）', 'UDP Port (1024–65535)'),
                      hintText: '19132',
                      errorText: errorMsg,
                    ),
                  ),
                ],
              ),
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
                        final curSnap = c.snapshot;
                        final curRoomId = _focusedRoomProfile(curSnap)?.id;
                        final curSid = curSnap.session.sessionId;
                        if (curRoomId != pinnedRoomId ||
                            (pinnedSessionId.isNotEmpty &&
                                curSid != pinnedSessionId)) {
                          setDialogState(
                            () => errorMsg = s.t(
                              '当前焦点房间已切换或断开，已阻止跨房间写入广播端口，请重新打开弹窗',
                              'Focused room changed or disconnected — please reopen this dialog',
                            ),
                          );
                          return;
                        }
                        final p = int.tryParse(portCtrl.text.trim()) ?? 0;
                        if (p < 1024 ||
                            p > 65535 ||
                            p == 1900 ||
                            p == 5353 ||
                            p == 17892 ||
                            p == 17893) {
                          setDialogState(
                            () => errorMsg = s.t(
                              '请输入 1024–65535 非保留 UDP 端口',
                              'Enter a non-reserved port (1024–65535)',
                            ),
                          );
                          return;
                        }
                        setDialogState(() {
                          submitting = true;
                          errorMsg = null;
                        });
                        try {
                          // Re-read the latest ports for this focused room so concurrent updates
                          // made while the dialog was open are never overwritten by a stale copy.
                          final latestRelay = curSnap.broadcastRelay;
                          final latestActive = curSnap.session.isActive;
                          final latestOwned = latestRelay.enabled &&
                              (latestRelay.ownerSessionId == null ||
                                  latestRelay.ownerSessionId ==
                                      curSnap.session.sessionId);
                          final latestSaved =
                              _focusedRoomProfile(curSnap)?.broadcastPorts ??
                                  const <int>[];
                          final latestPorts = latestOwned &&
                                  latestActive &&
                                  latestRelay.ports.isNotEmpty
                              ? latestRelay.ports
                              : (latestSaved.isEmpty
                                  ? currentPorts
                                  : latestSaved);
                          final nextPorts = <int>{...latestPorts, p}.toList()
                            ..sort();
                          await c.toggleBroadcastRelay(
                            true,
                            ports: nextPorts,
                            sessionId: pinnedSessionId.isNotEmpty
                                ? pinnedSessionId
                                : null,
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
                      ? s.t('应用中…', 'Applying…')
                      : s.t('添加并启用', 'Add & Enable'),
                ),
              ),
            ],
          ),
        ),
      ),
    );
    if (addedPort != null && mounted) {
      context.showToast(
        s.t('已添加广播端口 UDP $addedPort', 'Added UDP $addedPort'),
      );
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
    final effectiveEnabled = isSessionActive
        ? (relay.enabled &&
            (relay.ownerSessionId == null ||
                relay.ownerSessionId == snap.session.sessionId))
        : (snap.activeRoom?.broadcastRelay ?? false);
    final focusedRoomProfile = _focusedRoomProfile(snap);
    final roomSavedPorts = focusedRoomProfile?.broadcastPorts ?? const <int>[];
    final displayPorts =
        effectiveEnabled && isSessionActive && relay.ports.isNotEmpty
            ? relay.ports
            : (roomSavedPorts.isEmpty ? const [4445] : roomSavedPorts);

    // Compact muted card in No-TUN mode when broadcast relay is unavailable.
    if (!c.isTunEnabled && !effectiveEnabled) {
      return CommonCard(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 13),
        child: Row(
          children: [
            Icon(
              Icons.campaign_outlined,
              size: 20,
              color: cs.onSurfaceVariant,
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    s.t('局域网广播转发', 'LAN Broadcast Relay'),
                    style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    s.t(
                      '仅 TUN 模式可用，用于局域网自动搜房。',
                      'Available in Virtual LAN (TUN) mode only.',
                    ),
                    style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                  ),
                ],
              ),
            ),
            const SizedBox(width: 8),
            TextButton(
              onPressed: (!c.coreConnected || c.busy)
                  ? null
                  : () => handleTunToggle(context, c, true),
              child: Text(s.t('切到 TUN', 'Use TUN')),
            ),
          ],
        ),
      );
    }

    const quickGameBroadcasts = [
      (4445, 'MC Java · 4445'),
      (19132, 'MC 基岩 · 19132'),
      (27015, 'Source · 27015'),
      (6112, '魔兽3 · 6112'),
    ];

    Future<void> toggleQuickBroadcastPort(int port) async {
      final hasPort = displayPorts.contains(port);
      final List<int> next;
      if (hasPort && effectiveEnabled) {
        next = displayPorts.where((x) => x != port).toList();
      } else {
        next = <int>{...displayPorts, port}.toList()..sort();
      }
      final sid = isSessionActive && snap.session.sessionId.isNotEmpty
          ? snap.session.sessionId
          : null;
      try {
        if (next.isEmpty) {
          await c.toggleBroadcastRelay(false, sessionId: sid);
        } else {
          await c.toggleBroadcastRelay(true, ports: next, sessionId: sid);
        }
      } catch (e) {
        if (context.mounted) context.showToast(e.toString());
      }
    }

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
                          s.t('局域网广播转发', 'LAN Broadcast Relay'),
                          style: tt.titleSmall
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                        if (isSessionActive &&
                            effectiveEnabled &&
                            relay.forwardedPackets > 0)
                          TonalBadge(
                            backgroundColor: cs.primaryContainer,
                            foregroundColor: cs.onPrimaryContainer,
                            label: s.t(
                              '已转发 ${relay.forwardedPackets} 包',
                              '${relay.forwardedPackets} pkts',
                            ),
                          )
                        else if (!isSessionActive && effectiveEnabled)
                          TonalBadge(
                            label: s.t('联机后自动启动', 'Starts on connect'),
                          ),
                      ],
                    ),
                    const SizedBox(height: 4),
                    Text(
                      effectiveEnabled
                          ? (isSessionActive
                              ? s.t(
                                  '正在转发下方 UDP 广播，支持自动发现的游戏将在局域网列表中显示房间。',
                                  'Relaying UDP discovery broadcasts across the room.',
                                )
                              : s.t(
                                  '已开启，联机后自动生效。',
                                  'Enabled; starts on connect.',
                                ))
                          : s.t(
                              '用于局域网自动搜房，直连 IP 无需开启。',
                              'For LAN-discovery games like Minecraft; direct-IP apps do not need it.',
                            ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              Switch(
                value: effectiveEnabled,
                onChanged: (c.coreConnected &&
                        (c.isTunEnabled || effectiveEnabled))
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
              // Common game broadcast chips
              for (final quick in quickGameBroadcasts)
                FilterChip(
                  showCheckmark: false,
                  visualDensity: VisualDensity.compact,
                  materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  selected: effectiveEnabled && displayPorts.contains(quick.$1),
                  label: Text(
                    quick.$2,
                    style: tt.labelSmall?.copyWith(
                      fontWeight: FontWeight.w600,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                  onSelected: (c.coreConnected && c.isTunEnabled)
                      ? (_) => toggleQuickBroadcastPort(quick.$1)
                      : null,
                ),
              // Custom broadcast ports not covered by the quick presets
              for (final p in displayPorts.where(
                (port) => !quickGameBroadcasts.any((q) => q.$1 == port),
              ))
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
                  onDeleted: (c.coreConnected && c.isTunEnabled)
                      ? () async {
                          final next =
                              displayPorts.where((x) => x != p).toList();
                          final sid = isSessionActive &&
                                  snap.session.sessionId.isNotEmpty
                              ? snap.session.sessionId
                              : null;
                          try {
                            final targetPorts =
                                next.isEmpty ? const [4445] : next;
                            await c.toggleBroadcastRelay(
                              effectiveEnabled,
                              ports: targetPorts,
                              sessionId: sid,
                            );
                            if (next.isEmpty && context.mounted) {
                              context.showToast(
                                s.t(
                                  '已移除自定义端口并恢复默认 UDP 4445',
                                  'Removed custom port; restored default UDP 4445',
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
                ),
              if (c.coreConnected && c.isTunEnabled)
                ActionChip(
                  visualDensity: VisualDensity.compact,
                  materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  avatar: Icon(Icons.add_rounded, size: 15, color: cs.primary),
                  label: Text(
                    s.t('自定义广播端口', 'Custom Broadcast Port'),
                    style: tt.labelSmall?.copyWith(
                      color: cs.primary,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  onPressed: () => _showAddBroadcastPortDialog(displayPorts),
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
    final liveNoTun = snap.session.isConnected && snap.session.mode == 'no_tun';
    final canBindNoTunForwards =
        liveNoTun && (snap.settings.proMode || snap.session.role == 'client');
    final noTunModeName = Platform.isAndroid
        ? s.t('免 VPN 模式', 'No-VPN mode')
        : s.t('免权限模式', 'No-TUN mode');

    return CommonCard(
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isNarrow = AppBreakpoints.isCompactToolbar(box.maxWidth);
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              CardHeader(
                icon: Icons.swap_horiz_rounded,
                title: s.t('当前房间端口转发列表', 'Room Port Forward Rules'),
                subtitle: canBindNoTunForwards
                    ? s.t(
                        '规则已生效，复制本地地址 127.0.0.1:端口 即可连接。',
                        'Active — copy 127.0.0.1:<port> to connect.',
                      )
                    : s.t(
                        '仅在$noTunModeName下生效，按房间独立保存。',
                        'Active in $noTunModeName; saved per room.',
                      ),
                trailing: FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 38),
                    padding: lanLinkButtonPadding(horizontal: 14, hasIcon: true),
                  ),
                  onPressed: c.coreConnected ? _showAddPortDialog : null,
                  icon: const Icon(Icons.add_rounded, size: 17),
                  label: Text(s.t('添加端口', 'Add Port')),
                ),
              ),
              const SizedBox(height: 10),
              if (rules.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 12),
                  child: Row(
                    children: [
                      Icon(
                        Icons.swap_horiz_rounded,
                        size: 28,
                        color: cs.onSurfaceVariant,
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              s.t(
                                '暂无端口转发规则',
                                'No port forward rules yet',
                              ),
                              style: tt.bodyMedium?.copyWith(
                                color: cs.onSurfaceVariant,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                            const SizedBox(height: 2),
                            Text(
                              s.t(
                                '点击右上角「添加端口」映射 127.0.0.1:端口 到房内主机。',
                                'Tap "Add Port" to map 127.0.0.1:<port> to a room host.',
                              ),
                              style: tt.bodySmall?.copyWith(
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                )
              else
                ListView.separated(
                  shrinkWrap: true,
                  physics: const NeverScrollableScrollPhysics(),
                  itemCount: rules.length,
                  separatorBuilder: (_, __) => const Divider(height: 12),
                  itemBuilder: (ctx, i) {
                    final r = rules[i];
                    final localEndpoint = '127.0.0.1:${r.localPort}';
                    final targetHost = (c.isProMode &&
                            r.remoteIp != null &&
                            r.remoteIp!.isNotEmpty)
                        ? r.remoteIp!
                        : (snap.session.hostVirtualIp.isNotEmpty
                            ? snap.session.hostVirtualIp
                            : 'Host');
                    return ListTile(
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(10),
                      ),
                      visualDensity: const VisualDensity(vertical: -2),
                      contentPadding: EdgeInsets.symmetric(
                        horizontal: isNarrow ? 8 : 12,
                        vertical: 4,
                      ),
                      leading: TonalBadge(
                        label: r.protocol.toUpperCase(),
                        backgroundColor: liveNoTun
                            ? cs.primaryContainer
                            : cs.secondaryContainer,
                        foregroundColor: liveNoTun
                            ? cs.onPrimaryContainer
                            : cs.onSecondaryContainer,
                      ),
                      title: Wrap(
                        spacing: 6,
                        runSpacing: 4,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          Text(
                            r.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: tt.bodyMedium
                                ?.copyWith(fontWeight: FontWeight.w600),
                          ),
                          if (r.presetId != null)
                            TonalBadge(label: s.t('预设', 'Preset')),
                          if (canBindNoTunForwards && r.enabled)
                            TonalBadge(
                              backgroundColor: cs.primaryContainer,
                              foregroundColor: cs.onPrimaryContainer,
                              label: s.t('已映射', 'Live'),
                            ),
                        ],
                      ),
                      subtitle: Text(
                        '$localEndpoint  →  $targetHost:${r.remotePort}',
                        maxLines: isNarrow ? 2 : 1,
                        overflow: TextOverflow.ellipsis,
                        style: tt.bodySmall?.copyWith(
                          color: cs.onSurfaceVariant,
                          fontFeatures: kTabularFigures,
                        ),
                      ),
                      trailing: isNarrow
                          ? PopupMenuButton<String>(
                              tooltip: s.t('更多操作', 'More'),
                              padding: EdgeInsets.zero,
                              icon: Icon(
                                Icons.more_vert_rounded,
                                size: 20,
                                color: cs.onSurfaceVariant,
                              ),
                              onSelected: (action) async {
                                if (action == 'copy') {
                                  await Clipboard.setData(
                                    ClipboardData(text: localEndpoint),
                                  );
                                  if (context.mounted) {
                                    context.showToast(
                                      s.t(
                                        '已复制 $localEndpoint',
                                        'Copied $localEndpoint',
                                      ),
                                    );
                                  }
                                } else if (action == 'delete') {
                                  final confirmed =
                                      await showMd3ConfirmDeleteDialog(
                                    context: context,
                                    title: s.t(
                                      '删除端口转发规则？',
                                      'Delete Port Forward?',
                                    ),
                                    message: s.t(
                                      '删除「${r.name}」（${r.protocol.toUpperCase()} ${r.localPort} → ${r.remotePort}）？',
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
                                }
                              },
                              itemBuilder: (_) => [
                                PopupMenuItem<String>(
                                  value: 'copy',
                                  child: Row(
                                    children: [
                                      const Icon(Icons.copy_rounded, size: 18),
                                      const SizedBox(width: 10),
                                      Text(s.t('复制本地地址', 'Copy Local Addr')),
                                    ],
                                  ),
                                ),
                                if (!r.id.startsWith('opt-'))
                                  PopupMenuItem<String>(
                                    value: 'delete',
                                    child: Row(
                                      children: [
                                        Icon(
                                          Icons.delete_outline_rounded,
                                          size: 18,
                                          color: cs.error,
                                        ),
                                        const SizedBox(width: 10),
                                        Text(
                                          s.t('删除规则', 'Delete Rule'),
                                          style: TextStyle(color: cs.error),
                                        ),
                                      ],
                                    ),
                                  ),
                              ],
                            )
                          : Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                IconButton(
                                  tooltip: s.t(
                                    '复制 $localEndpoint',
                                    'Copy $localEndpoint',
                                  ),
                                  visualDensity: VisualDensity.compact,
                                  onPressed: () async {
                                    await Clipboard.setData(
                                      ClipboardData(text: localEndpoint),
                                    );
                                    if (context.mounted) {
                                      context.showToast(
                                        s.t(
                                          '已复制 $localEndpoint',
                                          'Copied $localEndpoint',
                                        ),
                                      );
                                    }
                                  },
                                  icon:
                                      const Icon(Icons.copy_rounded, size: 17),
                                ),
                                IconButton(
                                  tooltip: s.t('删除规则', 'Delete'),
                                  visualDensity: VisualDensity.compact,
                                  onPressed: r.id.startsWith('opt-')
                                      ? null
                                      : () async {
                                          final confirmed =
                                              await showMd3ConfirmDeleteDialog(
                                            context: context,
                                            title: s.t(
                                              '删除端口转发规则？',
                                              'Delete Port Forward?',
                                            ),
                                            message: s.t(
                                              '删除「${r.name}」（${r.protocol.toUpperCase()} ${r.localPort} → ${r.remotePort}）？',
                                              'Delete "${r.name}" (${r.protocol.toUpperCase()} ${r.localPort} → ${r.remotePort})?',
                                            ),
                                            confirmLabel: s.t('删除', 'Delete'),
                                            cancelLabel: s.t('取消', 'Cancel'),
                                          );
                                          if (!confirmed || !context.mounted) {
                                            return;
                                          }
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
                              ],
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

  /// Role-aware card for special game protocol adapters (Civilization VI).
  /// Compact switch when off; reveals host/client controls and telemetry when running.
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
    final isHost = snap.session.role == 'host';
    final focusedRoomProfile = _focusedRoomProfile(snap);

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
    if (adapters.isEmpty) return const SizedBox.shrink();

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (var idx = 0; idx < adapters.length; idx++) ...[
          if (idx > 0) const SizedBox(height: 12),
          Builder(
            builder: (ctx) {
              final adapter = adapters[idx];
              final isCiv6 = adapter.id == 'civ6';
              final enabledForRoom = isAdapterEnabledForCurrentRoom(adapter);
              final runningForRoom = isSessionActive && enabledForRoom;
              final adapterBusyKey = '${_currentBusyScope(snap)}|${adapter.id}';
              final busyThis = _togglingAdapters.contains(adapterBusyKey);
              final defaultHostIp = snap.session.hostVirtualIp.isNotEmpty
                  ? snap.session.hostVirtualIp
                  : civ6.targetHostIp;
              final effectiveHostIp = (runningForRoom &&
                      isCiv6 &&
                      civ6.targetHostIp.isNotEmpty)
                  ? civ6.targetHostIp
                  : defaultHostIp;
              final isNoTunMode = isSessionActive
                  ? snap.session.mode == 'no_tun'
                  : !c.isTunEnabled;

              return CommonCard(
                selected: enabledForRoom,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        CircleAvatar(
                          radius: 20,
                          backgroundColor: enabledForRoom
                              ? cs.primaryContainer
                              : cs.surfaceContainerHighest,
                          foregroundColor: enabledForRoom
                              ? cs.onPrimaryContainer
                              : cs.onSurfaceVariant,
                          child: const Icon(
                            Icons.extension_outlined,
                            size: 20,
                          ),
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
                                    s.isZh ? adapter.nameZh : adapter.nameEn,
                                    style: tt.titleSmall?.copyWith(
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                  if (runningForRoom)
                                    TonalBadge(
                                      backgroundColor: cs.primaryContainer,
                                      foregroundColor: cs.onPrimaryContainer,
                                      label: isHost
                                          ? s.t('房主桥接中', 'Host Active')
                                          : s.t('加入者桥接中', 'Client Active'),
                                    )
                                  else if (enabledForRoom)
                                    TonalBadge(
                                      label: s.t(
                                        '联机后自动启动',
                                        'Starts on connect',
                                      ),
                                    ),
                                ],
                              ),
                              const SizedBox(height: 2),
                              Text(
                                enabledForRoom
                                    ? (!isSessionActive
                                        ? s.t(
                                            '已开启，联机后自动启动 UDP 62900 / 62056 桥接。',
                                            'Enabled; starts UDP 62900/62056 bridge on connect.',
                                          )
                                        : isHost
                                            ? s.t(
                                                '房主桥接已就绪，在文明 6 中创建局域网游戏即可。',
                                                'Host bridge ready. Create a LAN game in Civ VI.',
                                              )
                                            : s.t(
                                                '正在桥接至房主 $effectiveHostIp，打开文明 6 局域网列表即可加入。',
                                                'Bridging to $effectiveHostIp. Open the Civ VI LAN lobby.',
                                              ))
                                    : (s.isZh
                                        ? adapter.descriptionZh
                                        : adapter.descriptionEn),
                                style: tt.bodySmall
                                    ?.copyWith(color: cs.onSurfaceVariant),
                              ),
                              if (isCiv6 && isNoTunMode) ...[
                                const SizedBox(height: 4),
                                Text(
                                  s.t(
                                    '免权限模式仅建议 2 人联机（房主与加入者均需开启免权限与文明 6 插件）；3 人及以上请统一使用 TUN 虚拟网卡模式。',
                                    'Driver-free mode is recommended for 2-player games only (both host & client must use driver-free + Civ VI add-on); use TUN mode for 3+ players.',
                                  ),
                                  style: tt.labelSmall?.copyWith(
                                    color: cs.tertiary,
                                  ),
                                ),
                              ],
                            ],
                          ),
                        ),
                        const SizedBox(width: 8),
                        Switch(
                          value: enabledForRoom,
                          onChanged: (!c.coreConnected || busyThis)
                              ? null
                              : (v) async {
                                  setState(
                                    () => _togglingAdapters.add(adapterBusyKey),
                                  );
                                  try {
                                    await c.toggleAdapter(
                                      adapter.id,
                                      v,
                                      targetHostIp: (v &&
                                              isCiv6 &&
                                              _showCiv6CustomIp &&
                                              _civ6HostIpCtrl.text
                                                  .trim()
                                                  .isNotEmpty)
                                          ? _civ6HostIpCtrl.text.trim()
                                          : null,
                                      sessionId: isSessionActive &&
                                              snap.session.sessionId.isNotEmpty
                                          ? snap.session.sessionId
                                          : null,
                                    );
                                    if (!v && isCiv6 && mounted) {
                                      setState(() {
                                        _showCiv6CustomIp = false;
                                        _civ6HostIpCtrl.clear();
                                      });
                                    }
                                    if (context.mounted) {
                                      final name = s.isZh
                                          ? adapter.nameZh
                                          : adapter.nameEn;
                                      context.showToast(
                                        v
                                            ? s.t('已开启 $name', 'Enabled $name')
                                            : s.t(
                                                '已关闭 $name',
                                                'Disabled $name',
                                              ),
                                      );
                                    }
                                  } catch (e) {
                                    if (context.mounted) {
                                      context.showToast(e.toString());
                                    }
                                  } finally {
                                    if (mounted) {
                                      setState(
                                        () => _togglingAdapters
                                            .remove(adapterBusyKey),
                                      );
                                    }
                                  }
                                },
                        ),
                      ],
                    ),
                    // Only reveal live telemetry & Client probe controls when actively running!
                    if (runningForRoom) ...[
                      const SizedBox(height: 10),
                      Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          if (isCiv6)
                            Tooltip(
                              message: s.t(
                                '发现端口 62900-62903 · 会话端口 62056',
                                'Discovery ports 62900-62903 · Session port 62056',
                              ),
                              child: TonalBadge(
                                label: s.t(
                                  '发现 ${civ6.discoveryRequests}/${civ6.discoveryResponses} · 会话 ${civ6.sessionTxPackets}/${civ6.sessionRxPackets}',
                                  'Discovery ${civ6.discoveryRequests}/${civ6.discoveryResponses} · Session ${civ6.sessionTxPackets}/${civ6.sessionRxPackets}',
                                ),
                              ),
                            ),
                          // Only Client needs "探测房主" & optional custom host IP override
                          if (!isHost) ...[
                            for (final act in adapter.actions)
                              FilledButton.tonalIcon(
                                style: FilledButton.styleFrom(
                                  visualDensity: VisualDensity.compact,
                                ),
                                onPressed: _probingCiv6
                                    ? null
                                    : () async {
                                        setState(() => _probingCiv6 = true);
                                        try {
                                          final customIp = _showCiv6CustomIp
                                              ? _civ6HostIpCtrl.text.trim()
                                              : '';
                                          final msg = await c.runAdapterAction(
                                            adapter.id,
                                            act.id,
                                            targetHostIp:
                                                (isCiv6 && customIp.isNotEmpty)
                                                    ? customIp
                                                    : null,
                                            sessionId: snap.session.sessionId
                                                    .isNotEmpty
                                                ? snap.session.sessionId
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
                                        size: 16,
                                      ),
                                label: Text(
                                  s.isZh ? act.labelZh : act.labelEn,
                                ),
                              ),
                            if (isCiv6)
                              TextButton.icon(
                                style: TextButton.styleFrom(
                                  visualDensity: VisualDensity.compact,
                                ),
                                onPressed: () => setState(
                                  () => _showCiv6CustomIp = !_showCiv6CustomIp,
                                ),
                                icon: Icon(
                                  _showCiv6CustomIp
                                      ? Icons.expand_less_rounded
                                      : Icons.tune_rounded,
                                  size: 16,
                                ),
                                label: Text(
                                  s.t('覆盖房主 IP', 'Override Host IP'),
                                ),
                              ),
                          ],
                        ],
                      ),
                      if (isCiv6 && civ6.lastActivity.trim().isNotEmpty) ...[
                        const SizedBox(height: 6),
                        Text(
                          civ6.lastActivity.trim(),
                          style: tt.labelSmall?.copyWith(
                            color: cs.onSurfaceVariant,
                          ),
                        ),
                      ],
                      if (isCiv6 && !isHost && _showCiv6CustomIp) ...[
                        const SizedBox(height: 10),
                        Row(
                          children: [
                            Expanded(
                              child: TextField(
                                controller: _civ6HostIpCtrl,
                                decoration: InputDecoration(
                                  isDense: true,
                                  labelText: s.t(
                                    '覆盖房主 IP',
                                    'Override Host IP',
                                  ),
                                  hintText: s.t(
                                    '留空恢复房间房主 $defaultHostIp',
                                    'Blank = room host $defaultHostIp',
                                  ),
                                  prefixIcon: const Icon(
                                    Icons.radar_rounded,
                                    size: 18,
                                  ),
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            FilledButton(
                              style: FilledButton.styleFrom(
                                visualDensity: VisualDensity.compact,
                              ),
                              onPressed: busyThis
                                  ? null
                                  : () async {
                                      final ip = _civ6HostIpCtrl.text.trim();
                                      setState(
                                        () => _togglingAdapters
                                            .add(adapterBusyKey),
                                      );
                                      try {
                                        await c.toggleAdapter(
                                          adapter.id,
                                          true,
                                          targetHostIp:
                                              ip.isEmpty ? null : ip,
                                          sessionId: snap.session.isActive &&
                                                  snap.session.sessionId
                                                      .isNotEmpty
                                              ? snap.session.sessionId
                                              : null,
                                        );
                                        if (context.mounted) {
                                          context.showToast(
                                            ip.isEmpty
                                                ? s.t(
                                                    '已恢复自动跟随房主 IP',
                                                    'Restored auto host IP',
                                                  )
                                                : s.t(
                                                    '已更新文明 6 目标房主为 $ip',
                                                    'Updated Civ VI target host to $ip',
                                                  ),
                                          );
                                        }
                                      } catch (e) {
                                        if (context.mounted) {
                                          context.showToast(e.toString());
                                        }
                                      } finally {
                                        if (mounted) {
                                          setState(
                                            () => _togglingAdapters
                                                .remove(adapterBusyKey),
                                          );
                                        }
                                      }
                                    },
                              child: Text(s.t('应用', 'Apply')),
                            ),
                          ],
                        ),
                      ],
                    ],
                  ],
                ),
              );
            },
          ),
        ],
      ],
    );
  }
}
