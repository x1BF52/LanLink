import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../services/android_bridge.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';

class RelaysPage extends StatefulWidget {
  const RelaysPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<RelaysPage> createState() => _RelaysPageState();
}

class _RelaysPageState extends State<RelaysPage> with WidgetsBindingObserver {
  final Set<String> _pingingIds = {};
  final Set<String> _busyRelayIds = {};
  bool _pingingAll = false;
  bool _syncingPublic = false;
  bool _externalVpnActive = false;

  @override
  void initState() {
    super.initState();
    if (Platform.isAndroid) {
      WidgetsBinding.instance.addObserver(this);
      unawaited(_refreshExternalVpnStatus());
    }
  }

  @override
  void dispose() {
    if (Platform.isAndroid) {
      WidgetsBinding.instance.removeObserver(this);
    }
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && Platform.isAndroid) {
      unawaited(_refreshExternalVpnStatus());
    }
  }

  Future<void> _refreshExternalVpnStatus() async {
    try {
      final active = await AndroidBridge.instance.hasExternalVpn();
      if (mounted && active != _externalVpnActive) {
        setState(() => _externalVpnActive = active);
      }
    } catch (_) {}
  }

  static const String _dockerWhitelistCmd =
      'docker run -d --name easytier --restart always --network host '
      'easytier/easytier:v2.6.4 --no-tun -l tcp://0.0.0.0:11010 -l udp://0.0.0.0:11010 '
      '--relay-network-whitelist "myteam-*"';

  Future<void> _showAddRelayDialog({RelayNode? existing}) async {
    final c = widget.controller;
    final s = c.strings;
    final isEdit = existing != null;
    final nameCtrl = TextEditingController(text: existing?.name ?? '');
    final uriCtrl = TextEditingController(text: existing?.uri ?? '');
    final notesCtrl = TextEditingController(text: existing?.notes ?? '');

    String? uriError;
    var submitting = false;
    final ok = await showMd3Dialog<bool>(
      context: context,
      builder: (ctx) => DialogControllerScope(
        notifiers: [nameCtrl, uriCtrl, notesCtrl],
        child: StatefulBuilder(
          builder: (ctx, setDialogState) => AlertDialog(
            icon: Icon(isEdit ? Icons.edit_outlined : Icons.dns_rounded),
            title: Text(
              isEdit
                  ? s.t('编辑 EasyTier 节点', 'Edit EasyTier Node')
                  : s.t('添加 EasyTier 节点', 'Add EasyTier Node'),
            ),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 500),
              child: SingleChildScrollView(
                padding: const EdgeInsets.only(top: 8),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    TextField(
                      controller: nameCtrl,
                      decoration: InputDecoration(
                        labelText: s.t('节点名称', 'Node Name'),
                        hintText: s.t('输入节点显示名称', 'Enter node name'),
                      ),
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      controller: uriCtrl,
                      onChanged: (_) {
                        if (uriError != null) {
                          setDialogState(() => uriError = null);
                        }
                      },
                      decoration: InputDecoration(
                        labelText: s.t('节点地址', 'Node Address'),
                        hintText: 'tcp://example.com:11010',
                        errorText: uriError,
                        helperText: s.t(
                          '默认端口 11010；支持 tcp://、udp://、ws://、wss://、wg://、quic://、faketcp:// 或直接填 IP/域名',
                          'Default port 11010; supports tcp://, udp://, ws://, wss://, wg://, quic://, faketcp:// or bare host',
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      controller: notesCtrl,
                      decoration: InputDecoration(
                        labelText: s.t('备注', 'Notes'),
                        hintText: s.t('地区或线路说明', 'Region / ISP notes'),
                      ),
                    ),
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
                        final raw = uriCtrl.text.trim();
                        if (raw.isEmpty) {
                          setDialogState(
                            () => uriError =
                                s.t('请填写节点地址', 'Node URI is required'),
                          );
                          return;
                        }
                        if (raw.contains('://')) {
                          final scheme = raw.split('://').first.toLowerCase();
                          const allowed = {
                            'tcp',
                            'udp',
                            'ws',
                            'wss',
                            'wg',
                            'quic',
                            'faketcp',
                          };
                          if (!allowed.contains(scheme)) {
                            setDialogState(
                              () => uriError = s.t(
                                '不支持 $scheme://，仅支持 tcp/udp/ws/wss/wg/quic/faketcp',
                                'Unsupported scheme $scheme:// (use tcp/udp/ws/wss/wg/quic/faketcp)',
                              ),
                            );
                            return;
                          }
                        }
                        setDialogState(() {
                          submitting = true;
                          uriError = null;
                        });
                        try {
                          if (isEdit) {
                            if (mounted) {
                              setState(() => _busyRelayIds.add(existing.id));
                            }
                            try {
                              await c.updateRelay(
                                id: existing.id,
                                name: nameCtrl.text.trim(),
                                uri: raw,
                                notes: notesCtrl.text.trim(),
                              );
                            } finally {
                              if (mounted) {
                                setState(
                                    () => _busyRelayIds.remove(existing.id));
                              }
                            }
                          } else {
                            await c.addRelay(
                              name: nameCtrl.text.trim(),
                              uri: raw,
                              notes: notesCtrl.text.trim(),
                            );
                          }
                          if (ctx.mounted) Navigator.pop(ctx, true);
                        } catch (e) {
                          if (ctx.mounted) {
                            setDialogState(() {
                              submitting = false;
                              uriError = e.toString();
                            });
                          }
                        }
                      },
                child: Text(
                  submitting ? s.t('保存中…', 'Saving…') : s.t('保存节点', 'Save'),
                ),
              ),
            ],
          ),
        ),
      ),
    );

    if (ok == true && mounted) {
      context.showToast(
        isEdit
            ? s.t('已更新节点', 'Node updated')
            : s.t('已添加节点', 'Node added'),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final relays = c.snapshot.relays;
    final publicRelays = relays.where((r) => r.isPublic).toList();
    final customRelays = relays.where((r) => !r.isPublic).toList();
    final enabledCount = relays.where((r) => r.enabled).length;

    final pingAllBtn = FilledButton.tonalIcon(
      style: FilledButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 40),
        padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
      ),
      onPressed: (_pingingAll || !c.coreConnected)
          ? null
          : () async {
              setState(() => _pingingAll = true);
              try {
                await c.pingAllRelays();
                if (context.mounted) {
                  context.showToast(
                    s.t(
                      '全部节点测速完成',
                      'Finished probing all nodes',
                    ),
                  );
                }
              } catch (e) {
                if (context.mounted) {
                  context.showToast(e.toString());
                }
              } finally {
                if (mounted) {
                  setState(() => _pingingAll = false);
                }
              }
            },
      icon: _pingingAll
          ? const SizedBox(
              width: 15,
              height: 15,
              child: CircularProgressIndicator(
                strokeWidth: 2,
              ),
            )
          : const Icon(Icons.speed_rounded, size: 17),
      label: Text(
        s.t('一键测速', 'Ping All'),
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.ellipsis,
      ),
    );

    final syncPublicBtn = OutlinedButton.icon(
      style: OutlinedButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 40),
        padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
      ),
      onPressed: (_syncingPublic || !c.coreConnected)
          ? null
          : () async {
              setState(() => _syncingPublic = true);
              try {
                await c.syncPublicRelays();
                if (context.mounted) {
                  context.showToast(
                    s.t(
                      '已同步节点列表并完成测速',
                      'Synced nodes & probed',
                    ),
                  );
                }
              } catch (e) {
                if (context.mounted) {
                  context.showToast(e.toString());
                }
              } finally {
                if (mounted) {
                  setState(() => _syncingPublic = false);
                }
              }
            },
      icon: _syncingPublic
          ? const SizedBox(
              width: 15,
              height: 15,
              child: CircularProgressIndicator(
                strokeWidth: 2,
              ),
            )
          : const Icon(
              Icons.cloud_sync_outlined,
              size: 17,
            ),
      label: Text(
        s.t('同步社区节点', 'Sync Public'),
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.ellipsis,
      ),
    );

    return LayoutBuilder(
      builder: (ctx, outerBox) {
        final isCompact = AppBreakpoints.isMobileWidth(outerBox.maxWidth);
        final hPad = isCompact ? 14.0 : 24.0;
        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(hPad, 8, hPad, 32),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 920),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (Platform.isAndroid && _externalVpnActive) ...[
                    CommonCard(
                      color: cs.tertiaryContainer,
                      borderColor: cs.tertiary.withValues(alpha: 0.4),
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 10,
                      ),
                      child: Row(
                        children: [
                          Icon(
                            Icons.vpn_lock_outlined,
                            size: 18,
                            color: cs.onTertiaryContainer,
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Text(
                              s.t(
                                '检测到其他 VPN 运行中，节点测速延迟可能受代理分流影响。',
                                'Another VPN is active; node latency results may be affected by proxy routing.',
                              ),
                              style: tt.bodySmall?.copyWith(
                                color: cs.onTertiaryContainer,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 10),
                  ],
                  CommonCard(
                    color: cs.surfaceContainerLow,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 12,
                    ),
                    child: LayoutBuilder(
                      builder: (ctx, barBox) {
                        final statusRow = Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              Icons.hub_outlined,
                              size: 19,
                              color: cs.primary,
                            ),
                            const SizedBox(width: 10),
                            Flexible(
                              child: Text.rich(
                                TextSpan(
                                  children: s.isZh
                                      ? [
                                          TextSpan(
                                            text: '已启用 ',
                                            style: tt.bodySmall?.copyWith(
                                              color: cs.onSurfaceVariant,
                                              fontWeight: FontWeight.w500,
                                            ),
                                          ),
                                          TextSpan(
                                            text: '$enabledCount',
                                            style: tt.titleMedium?.copyWith(
                                              fontSize: 16,
                                              color: cs.primary,
                                              fontWeight: FontWeight.w800,
                                              fontFeatures: kTabularFigures,
                                            ),
                                          ),
                                          TextSpan(
                                            text: ' 个节点',
                                            style: tt.bodySmall?.copyWith(
                                              color: cs.onSurfaceVariant,
                                              fontWeight: FontWeight.w500,
                                            ),
                                          ),
                                        ]
                                      : [
                                          TextSpan(
                                            text: '$enabledCount',
                                            style: tt.titleMedium?.copyWith(
                                              fontSize: 16,
                                              color: cs.primary,
                                              fontWeight: FontWeight.w800,
                                              fontFeatures: kTabularFigures,
                                            ),
                                          ),
                                          TextSpan(
                                            text: ' nodes enabled',
                                            style: tt.bodySmall?.copyWith(
                                              color: cs.onSurfaceVariant,
                                              fontWeight: FontWeight.w500,
                                            ),
                                          ),
                                        ],
                                ),
                              ),
                            ),
                          ],
                        );
                        if (barBox.maxWidth < 500) {
                          return Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              statusRow,
                              const SizedBox(height: 10),
                              Row(
                                children: [
                                  Expanded(child: pingAllBtn),
                                  const SizedBox(width: 8),
                                  Expanded(child: syncPublicBtn),
                                ],
                              ),
                            ],
                          );
                        }
                        return SizedBox(
                          width: double.infinity,
                          child: Wrap(
                            spacing: 12,
                            runSpacing: 10,
                            alignment: WrapAlignment.spaceBetween,
                            crossAxisAlignment: WrapCrossAlignment.center,
                            children: [
                              statusRow,
                              Wrap(
                                spacing: 8,
                                runSpacing: 8,
                                crossAxisAlignment: WrapCrossAlignment.center,
                                children: [pingAllBtn, syncPublicBtn],
                              ),
                            ],
                          ),
                        );
                      },
                    ),
                  ),
              const SizedBox(height: 14),

              // Community public nodes
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.public_rounded,
                      title: s.t('社区公共节点', 'Community Public Nodes'),
                      subtitle: s.t(
                        '内置社区公共节点，可同步获取最新可用列表。',
                        'Built-in community nodes; sync to fetch the latest list.',
                      ),
                      trailing: TonalBadge(
                        backgroundColor: cs.primaryContainer,
                        foregroundColor: cs.onPrimaryContainer,
                        label: s.t(
                          '启用 ${publicRelays.where((r) => r.enabled).length}/${publicRelays.length}',
                          '${publicRelays.where((r) => r.enabled).length}/${publicRelays.length} On',
                        ),
                      ),
                    ),
                    SizedBox(height: publicRelays.isEmpty ? 8 : 12),
                    if (publicRelays.isEmpty)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 8),
                        child: Row(
                          children: [
                            Icon(
                              Icons.public_rounded,
                              size: 28,
                              color: cs.onSurfaceVariant,
                            ),
                            const SizedBox(width: 10),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    s.t('暂无社区节点', 'No community nodes yet'),
                                    style: tt.bodyMedium?.copyWith(
                                      color: cs.onSurfaceVariant,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                  const SizedBox(height: 2),
                                  Text(
                                    s.t(
                                      '点击上方「同步社区节点」即可加载。',
                                      'Tap "Sync Public" above to load nodes.',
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
                      ..._buildRelayList(context, publicRelays),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // Custom nodes
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.dns_outlined,
                      title: s.t(
                        '自定义节点（${customRelays.length}）',
                        'Custom Nodes (${customRelays.length})',
                      ),
                      trailing: FilledButton.tonalIcon(
                        style: FilledButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          minimumSize: const Size(0, 40),
                          padding: lanLinkButtonPadding(
                            horizontal: 15,
                            hasIcon: true,
                          ),
                        ),
                        onPressed:
                            c.coreConnected ? _showAddRelayDialog : null,
                        icon: const Icon(Icons.add_rounded, size: 18),
                        label: Text(
                          s.t('添加节点', 'Add Node'),
                          maxLines: 1,
                          softWrap: false,
                          style: const TextStyle(
                            fontSize: 13.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 8),
                    if (customRelays.isEmpty)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 8),
                        child: Row(
                          children: [
                            Icon(
                              Icons.dns_outlined,
                              size: 28,
                              color: cs.onSurfaceVariant,
                            ),
                            const SizedBox(width: 10),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    s.t('暂无自定义节点', 'No custom nodes yet'),
                                    style: tt.bodyMedium?.copyWith(
                                      color: cs.onSurfaceVariant,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                  const SizedBox(height: 2),
                                  Text(
                                    s.t(
                                      '点击右上角「添加节点」接入私有中继节点。',
                                      'Tap "Add Node" to add a private relay node.',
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
                      ..._buildRelayList(context, customRelays),
                  ],
                ),
              ),
              if (!Platform.isAndroid) ...[
              const SizedBox(height: 14),

              // Docker guide (desktop)
              CommonCard(
                padding: EdgeInsets.zero,
                color: cs.surfaceContainerLow,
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
                    shape: const Border(),
                    collapsedShape: const Border(),
                    tilePadding: const EdgeInsets.symmetric(
                      horizontal: 16,
                      vertical: 8,
                    ),
                    childrenPadding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
                    leading: Icon(Icons.terminal_rounded, color: cs.primary),
                    title: Text(
                      s.t(
                        '自建私有中继节点（Docker）',
                        'Self-Host a Private Relay (Docker)',
                      ),
                      style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                    ),
                    subtitle: Padding(
                      padding: const EdgeInsets.only(top: 2),
                      child: Text(
                        s.t(
                          '使用 Docker 部署私有中继节点',
                          'Deploy a private relay with Docker',
                        ),
                        style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                      ),
                    ),
                    children: [
                      LayoutBuilder(
                        builder: (ctx, dockBox) {
                          final descText = Text(
                            s.t(
                              '在开放 TCP/UDP 11010 端口的 Linux 服务器上运行，并将 myteam-* 替换为你的房间前缀白名单：',
                              'Run on a Linux server with TCP/UDP 11010 open and replace myteam-* with your room prefix:',
                            ),
                            style: tt.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                            ),
                          );
                          final copyCmdBtn = FilledButton.tonalIcon(
                            onPressed: () async {
                              await Clipboard.setData(
                                const ClipboardData(text: _dockerWhitelistCmd),
                              );
                              if (context.mounted) {
                                context.showToast(
                                  s.t('部署命令已复制', 'Docker command copied'),
                                );
                              }
                            },
                            icon: const Icon(Icons.copy_rounded, size: 16),
                            label: Text(s.t('复制命令', 'Copy')),
                          );
                          if (AppBreakpoints.isCompactToolbar(dockBox.maxWidth)) {
                            return Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: [
                                descText,
                                const SizedBox(height: 8),
                                Align(
                                  alignment: Alignment.centerRight,
                                  child: copyCmdBtn,
                                ),
                              ],
                            );
                          }
                          return Row(
                            children: [
                              Expanded(child: descText),
                              const SizedBox(width: 10),
                              copyCmdBtn,
                            ],
                          );
                        },
                      ),
                      const SizedBox(height: 10),
                      Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(12),
                        decoration: BoxDecoration(
                          color: cs.surfaceContainerLowest,
                          borderRadius: BorderRadius.circular(12),
                          border: Border.all(
                            color: cs.outlineVariant.withValues(alpha: 0.6),
                          ),
                        ),
                        child: const SelectableText(
                          _dockerWhitelistCmd,
                          style: TextStyle(
                            fontFamily: kLanLinkMonoFontFamily,
                            fontFamilyFallback: kLanLinkMonoFontFallback,
                            fontSize: 12,
                          ),
                        ),
                      ),
                      const SizedBox(height: 8),
                      Text(
                        s.t(
                          '提示：如需仅限单一固定房间使用，可将 --relay-network-whitelist 替换为 --private-mode true --network-name <房间名> --network-secret <密码>；也建议修改 11010 为随机高位端口。',
                          'Tip: For a single locked room, replace --relay-network-whitelist with --private-mode true --network-name <room> --network-secret <password>; also change 11010 to a random high port.',
                        ),
                        style: tt.bodySmall?.copyWith(
                          color: cs.onSurfaceVariant,
                          height: 1.45,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              ],
            ],
          ),
        ),
      ),
        );
      },
    );
  }

  List<Widget> _buildRelayList(BuildContext context, List<RelayNode> nodes) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final items = <Widget>[];

    for (var i = 0; i < nodes.length; i++) {
      final node = nodes[i];
      final isPinging = _pingingIds.contains(node.id);
      final ok = node.reachable == true;
      final failed = node.reachable == false;

      final Widget? latencyBadge;
      if (failed) {
        latencyBadge = TonalBadge(
          backgroundColor: cs.errorContainer,
          foregroundColor: cs.onErrorContainer,
          label: s.t('不可达', 'Offline'),
        );
      } else if (node.lastRttMs != null) {
        final rtt = node.lastRttMs!;
        final Color bg;
        final Color fg;
        if (rtt < 80) {
          bg = cs.primaryContainer;
          fg = cs.onPrimaryContainer;
        } else if (rtt < 150) {
          bg = cs.secondaryContainer;
          fg = cs.onSecondaryContainer;
        } else {
          bg = cs.tertiaryContainer;
          fg = cs.onTertiaryContainer;
        }
        latencyBadge = TonalBadge(
          backgroundColor: bg,
          foregroundColor: fg,
          label: '${rtt.toStringAsFixed(0)} ms',
        );
      } else if (ok && node.isUdpLike) {
        latencyBadge = TonalBadge(
          backgroundColor: cs.secondaryContainer,
          foregroundColor: cs.onSecondaryContainer,
          label: s.t('UDP 就绪', 'UDP Ready'),
        );
      } else {
        latencyBadge = null;
      }

      Future<void> onPing() async {
        if (_pingingAll || _pingingIds.contains(node.id)) return;
        setState(() => _pingingIds.add(node.id));
        try {
          final res = await c.pingRelay(node.id);
          if (context.mounted) {
            final msg = res.reachable == true
                ? (res.lastRttMs != null
                    ? '${res.name}: ${res.lastRttMs!.toStringAsFixed(0)} ms'
                    : '${res.name}: ${s.t('UDP 解析正常', 'UDP ready')}')
                : '${res.name}: ${s.t('连接超时', 'Timeout')}';
            context.showToast(msg);
          }
        } catch (e) {
          if (context.mounted) context.showToast(e.toString());
        } finally {
          if (mounted) {
            setState(() => _pingingIds.remove(node.id));
          }
        }
      }

      Future<void> onDelete() async {
        final confirmed = await showMd3ConfirmDeleteDialog(
          context: context,
          title: s.t('删除节点？', 'Delete Node?'),
          message: s.t(
            '将删除「${node.name}」\n${node.uri}',
            'Remove "${node.name}"\n${node.uri}',
          ),
          confirmLabel: s.t('删除', 'Delete'),
          cancelLabel: s.t('取消', 'Cancel'),
        );
        if (!confirmed || !mounted) return;
        setState(() => _busyRelayIds.add(node.id));
        try {
          await c.removeRelay(node.id);
        } catch (e) {
          if (context.mounted) context.showToast(e.toString());
        } finally {
          if (mounted) {
            setState(() => _busyRelayIds.remove(node.id));
          }
        }
      }

      final toggleSwitch = SizedBox(
        height: 28,
        child: FittedBox(
          fit: BoxFit.contain,
          child: Switch(
            value: node.enabled,
            onChanged: c.coreConnected
                ? (v) async {
                    if (_busyRelayIds.contains(node.id)) return;
                    setState(() => _busyRelayIds.add(node.id));
                    try {
                      await c.toggleRelay(node.id, v);
                    } catch (e) {
                      if (context.mounted) {
                        context.showToast(e.toString());
                      }
                    } finally {
                      if (mounted) {
                        setState(() => _busyRelayIds.remove(node.id));
                      }
                    }
                  }
                : null,
          ),
        ),
      );

      final subtitleText =
          node.notes.isNotEmpty ? '${node.uri}  ·  ${node.notes}' : node.uri;

      if (i > 0) items.add(const Divider(height: 12));
      items.add(
        LayoutBuilder(
          builder: (ctx, tileBox) {
            // Mobile 2-row layout (< 460px) keeps name and URI edge-to-edge.
            if (AppBreakpoints.isCompactToolbar(tileBox.maxWidth)) {
              return Padding(
                padding: const EdgeInsets.symmetric(vertical: 2),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            node.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: tt.bodyMedium?.copyWith(
                              fontWeight: FontWeight.w600,
                              color: node.enabled
                                  ? cs.onSurface
                                  : cs.onSurfaceVariant,
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        toggleSwitch,
                      ],
                    ),
                    const SizedBox(height: 3),
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            node.uri,
                            maxLines: 1,
                            softWrap: false,
                            overflow: TextOverflow.ellipsis,
                            style: tt.bodySmall?.copyWith(
                              fontSize: 12.5,
                              letterSpacing: -0.1,
                              color: cs.onSurfaceVariant,
                              fontFeatures: kTabularFigures,
                            ),
                          ),
                        ),
                        if (latencyBadge != null) ...[
                          const SizedBox(width: 6),
                          latencyBadge,
                        ],
                        const SizedBox(width: 4),
                        IconButton(
                          padding: EdgeInsets.zero,
                          constraints: const BoxConstraints.tightFor(
                            width: 34,
                            height: 34,
                          ),
                          style: const ButtonStyle(
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          ),
                          tooltip: s.t('测速', 'Ping'),
                          onPressed: (!c.coreConnected || isPinging)
                              ? null
                              : onPing,
                          icon: isPinging
                              ? const SizedBox(
                                  width: 14,
                                  height: 14,
                                  child: CircularProgressIndicator(
                                    strokeWidth: 2,
                                  ),
                                )
                              : const Icon(
                                  Icons.network_ping_rounded,
                                  size: 17,
                                ),
                        ),
                        if (!node.isBuiltin)
                          PopupMenuButton<String>(
                            padding: EdgeInsets.zero,
                            tooltip: s.t('更多操作', 'More'),
                            enabled: c.coreConnected &&
                                !_busyRelayIds.contains(node.id),
                            icon: Icon(
                              Icons.more_horiz_rounded,
                              size: 19,
                              color: cs.onSurfaceVariant,
                            ),
                            style: const ButtonStyle(
                              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                              minimumSize: WidgetStatePropertyAll(Size(34, 34)),
                              fixedSize: WidgetStatePropertyAll(Size(34, 34)),
                            ),
                            onSelected: (action) {
                              if (action == 'edit') {
                                _showAddRelayDialog(existing: node);
                              } else if (action == 'delete') {
                                onDelete();
                              }
                            },
                            itemBuilder: (_) => [
                              if (!node.isPublic)
                                PopupMenuItem<String>(
                                  value: 'edit',
                                  enabled: c.coreConnected,
                                  child: Row(
                                    children: [
                                      const Icon(Icons.edit_outlined, size: 18),
                                      const SizedBox(width: 10),
                                      Text(s.t('编辑节点', 'Edit Node')),
                                    ],
                                  ),
                                ),
                              PopupMenuItem<String>(
                                value: 'delete',
                                enabled: c.coreConnected,
                                child: Row(
                                  children: [
                                    Icon(
                                      Icons.delete_outline_rounded,
                                      size: 18,
                                      color: cs.error,
                                    ),
                                    const SizedBox(width: 10),
                                    Text(
                                      s.t('删除节点', 'Delete Node'),
                                      style: TextStyle(color: cs.error),
                                    ),
                                  ],
                                ),
                              ),
                            ],
                          ),
                      ],
                    ),
                  ],
                ),
              );
            }

            // Desktop 1-line layout (>= 460px) with status dot.
            final dotColor = !node.enabled
                ? cs.outlineVariant
                : ok
                    ? cs.primary
                    : failed
                        ? cs.error
                        : cs.onSurfaceVariant.withValues(alpha: 0.45);
            return Padding(
              padding: const EdgeInsets.symmetric(vertical: 2),
              child: ListTile(
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(10),
                ),
                visualDensity: const VisualDensity(vertical: -2),
                contentPadding: const EdgeInsets.fromLTRB(12, 2, 10, 2),
                title: Row(
                children: [
                  Container(
                    width: 8,
                    height: 8,
                    decoration: BoxDecoration(
                      color: dotColor,
                      shape: BoxShape.circle,
                    ),
                  ),
                  const SizedBox(width: 10),
                  Flexible(
                    child: Text(
                      node.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: tt.bodyMedium?.copyWith(
                        fontWeight: FontWeight.w600,
                        color: node.enabled
                            ? cs.onSurface
                            : cs.onSurfaceVariant,
                      ),
                    ),
                  ),
                  if (latencyBadge != null) ...[
                    const SizedBox(width: 8),
                    latencyBadge,
                  ],
                ],
              ),
              subtitle: Padding(
                padding: const EdgeInsets.only(left: 18, top: 3),
                child: Text(
                  subtitleText,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.bodySmall?.copyWith(
                    color: cs.onSurfaceVariant,
                    fontFamily: kLanLinkMonoFontFamily,
                    fontFamilyFallback: kLanLinkMonoFontFallback,
                  ),
                ),
              ),
              trailing: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  IconButton(
                    tooltip: s.t('测速', 'Ping'),
                    onPressed: (!c.coreConnected || isPinging)
                        ? null
                        : onPing,
                    icon: isPinging
                        ? const SizedBox(
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.network_ping_rounded, size: 18),
                  ),
                  if (!node.isBuiltin) ...[
                    if (!node.isPublic)
                      IconButton(
                        tooltip: s.t('编辑', 'Edit'),
                        onPressed: (!c.coreConnected ||
                                _busyRelayIds.contains(node.id))
                            ? null
                            : () => _showAddRelayDialog(existing: node),
                        icon: const Icon(Icons.edit_outlined, size: 18),
                      ),
                    IconButton(
                      tooltip: s.t('删除', 'Delete'),
                      onPressed: (!c.coreConnected ||
                              _busyRelayIds.contains(node.id))
                          ? null
                          : onDelete,
                      icon: const Icon(Icons.delete_outline_rounded, size: 18),
                    ),
                  ],
                  toggleSwitch,
                ],
              ),
              ),
            );
          },
        ),
      );
    }
    return items;
  }
}
