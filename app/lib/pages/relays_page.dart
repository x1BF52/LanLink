import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../services/android_bridge.dart';
import '../state/app_controller.dart';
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
    final active = await AndroidBridge.instance.hasExternalVpn();
    if (mounted && active != _externalVpnActive) {
      setState(() => _externalVpnActive = active);
    }
  }

  static const String _dockerWhitelistCmd =
      'docker run -d --name easytier --restart always --network host '
      'easytier/easytier:latest --no-tun -l tcp://0.0.0.0:11010 -l udp://0.0.0.0:11010 '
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
                        labelText: s.t('节点地址 (默认端口 11010)', 'Node URI'),
                        hintText: 'tcp://example.com:11010',
                        errorText: uriError,
                        helperText: s.t(
                          '支持 tcp://、udp://、wss://、wg://、quic:// 或直接填 IP/域名',
                          'Supports tcp://, udp://, wss://, wg://, quic:// or bare host',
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
                                '不支持 $scheme://，仅支持 tcp/udp/ws/wss/wg/quic',
                                'Unsupported scheme $scheme://',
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
                  submitting ? s.t('保存中...', 'Saving...') : s.t('保存节点', 'Save'),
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
            : s.t('已添加节点', 'Node saved'),
      );
    }
  }

  Future<void> _showRelayFeedDialog() async {
    final c = widget.controller;
    final s = c.strings;
    final currentFeed = c.snapshot.settings.relayFeedUrl;
    final ctrl = TextEditingController(text: currentFeed);
    String? errText;
    var saving = false;

    final savedAndSync = await showMd3Dialog<bool>(
      context: context,
      builder: (ctx) => DialogControllerScope(
        notifiers: [ctrl],
        child: StatefulBuilder(
          builder: (ctx, setDialogState) => AlertDialog(
            icon: const Icon(Icons.rss_feed_rounded),
            title: Text(s.t('公共节点订阅源', 'Public Node Feed URL')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 500),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    s.t(
                      '留空将自动使用 LanLink 官方内置节点列表（国内多镜像并发加速）。也可填写自定义 relays.json 的 HTTPS 链接。',
                      'Leave blank to use the built-in official feed. Or enter a custom HTTPS relays.json URL.',
                    ),
                    style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                          color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                          height: 1.45,
                        ),
                  ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: ctrl,
                    onChanged: (_) {
                      setDialogState(() => errText = null);
                    },
                    decoration: InputDecoration(
                      labelText: s.t('订阅源 URL（留空恢复默认）', 'Feed URL (Blank = Default)'),
                      hintText: 'https://example.com/relays.json',
                      errorText: errText,
                      suffixIcon: ctrl.text.isNotEmpty
                          ? IconButton(
                              tooltip: s.t('清空恢复默认', 'Reset to default'),
                              onPressed: () {
                                ctrl.clear();
                                setDialogState(() => errText = null);
                              },
                              icon: const Icon(Icons.clear_rounded, size: 18),
                            )
                          : null,
                    ),
                  ),
                ],
              ),
            ),
            actions: [
              TextButton(
                onPressed: saving ? null : () => Navigator.pop(ctx, false),
                child: Text(s.t('取消', 'Cancel')),
              ),
              FilledButton(
                onPressed: saving
                    ? null
                    : () async {
                        final raw = ctrl.text.trim();
                        if (raw.isNotEmpty && !raw.startsWith('https://')) {
                          setDialogState(
                            () => errText = s.t(
                              '请填写以 https:// 开头的公网订阅地址，或留空使用默认源',
                              'Must start with https:// or leave blank for default',
                            ),
                          );
                          return;
                        }
                        setDialogState(() {
                          saving = true;
                          errText = null;
                        });
                        try {
                          await c.updateSettings(
                            c.snapshot.settings.copyWith(relayFeedUrl: raw),
                          );
                          if (ctx.mounted) Navigator.pop(ctx, true);
                        } catch (e) {
                          if (ctx.mounted) {
                            setDialogState(() {
                              saving = false;
                              errText = e.toString();
                            });
                          }
                        }
                      },
                child: Text(
                  saving ? s.t('保存中...', 'Saving...') : s.t('保存并同步', 'Save & Sync'),
                ),
              ),
            ],
          ),
        ),
      ),
    );

    if (savedAndSync == true && mounted) {
      setState(() => _syncingPublic = true);
      try {
        await c.syncPublicRelays();
        if (mounted) {
          context.showToast(
            s.t('订阅源已更新并完成节点测速', 'Feed updated & nodes probed'),
          );
        }
      } catch (e) {
        if (mounted) context.showToast(e.toString());
      } finally {
        if (mounted) setState(() => _syncingPublic = false);
      }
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
    final customFeed = c.settings.relayFeedUrl.trim();

    final pingAllBtn = FilledButton.tonalIcon(
      style: FilledButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 40),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 0),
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
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 0),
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
        customFeed.isEmpty
            ? s.t('同步社区节点', 'Sync Public')
            : s.t('同步订阅源', 'Sync Feed'),
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.ellipsis,
      ),
    );

    final feedConfigBtn = IconButton.outlined(
      style: IconButton.styleFrom(
        fixedSize: const Size(40, 40),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        backgroundColor: customFeed.isNotEmpty ? cs.primaryContainer : null,
        foregroundColor: customFeed.isNotEmpty ? cs.onPrimaryContainer : null,
      ),
      tooltip: s.t('配置公共节点订阅源', 'Configure Node Feed URL'),
      onPressed: (_syncingPublic || !c.coreConnected) ? null : _showRelayFeedDialog,
      icon: const Icon(Icons.rss_feed_rounded, size: 18),
    );

    return LayoutBuilder(
      builder: (ctx, outerBox) {
        final isCompact = outerBox.maxWidth < 600;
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
                      color: cs.tertiaryContainer.withValues(alpha: 0.42),
                      borderColor: cs.tertiary.withValues(alpha: 0.35),
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 10,
                      ),
                      child: Row(
                        children: [
                          Icon(
                            Icons.vpn_lock_outlined,
                            size: 18,
                            color: cs.tertiary,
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
                  // Unified compact status & action bar (parallel node status + Ping All / Sync Public)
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
                              child: Text(
                                s.t(
                                  '已启用 $enabledCount 个节点',
                                  '$enabledCount nodes enabled',
                                ),
                                style: tt.bodySmall?.copyWith(
                                  color: cs.onSurfaceVariant,
                                  fontWeight: FontWeight.w500,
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
                                  const SizedBox(width: 8),
                                  feedConfigBtn,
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
                                children: [pingAllBtn, syncPublicBtn, feedConfigBtn],
                              ),
                            ],
                          ),
                        );
                      },
                    ),
                  ),
              const SizedBox(height: 14),

              // Section 1: Community Public Nodes
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.public_rounded,
                      title: s.t('社区公共节点', 'Community Public Nodes'),
                      trailing: TonalBadge(
                        backgroundColor: cs.primaryContainer,
                        foregroundColor: cs.onPrimaryContainer,
                        label: s.t(
                          '启用 ${publicRelays.where((r) => r.enabled).length}/${publicRelays.length}',
                          '${publicRelays.where((r) => r.enabled).length}/${publicRelays.length} On',
                        ),
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      customFeed.isEmpty
                          ? s.t(
                              '内置社区公共节点，可同步获取最新可用列表。',
                              'Built-in community nodes; sync to fetch the latest list.',
                            )
                          : s.t('订阅源：$customFeed', 'Feed: $customFeed'),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                    const SizedBox(height: 10),
                    if (publicRelays.isEmpty)
                      Text(
                        s.t('点击上方「同步社区节点」获取最新列表', 'Click Sync Public above'),
                        style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
                      )
                    else
                      ..._buildRelayList(context, publicRelays),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // Section 2: Custom Nodes
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.dns_outlined,
                      title: s.t(
                        '自定义节点 (${customRelays.length})',
                        'Custom Nodes (${customRelays.length})',
                      ),
                      trailing: FilledButton.tonalIcon(
                        style: FilledButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          minimumSize: const Size(0, 40),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 14,
                            vertical: 0,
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
                      Text(
                        s.t(
                          '暂无自定义节点',
                          'No custom nodes',
                        ),
                        style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                      )
                    else
                      ..._buildRelayList(context, customRelays),
                  ],
                ),
              ),
              if (!Platform.isAndroid) ...[
              const SizedBox(height: 14),

              // Section 3: Collapsible Self-host Docker Guide (unobtrusive, desktop only)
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
                      s.t('自建私有节点 (Docker)', 'Self-Host a Node (Docker)'),
                      style: tt.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                    ),
                    subtitle: Padding(
                      padding: const EdgeInsets.only(top: 2),
                      child: Text(
                        s.t('使用 Docker 部署自有中继节点', 'Deploy a private relay with Docker'),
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
                          if (dockBox.maxWidth < 460) {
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
                          '提示：如需仅限单一固定房间使用，可将 --relay-network-whitelist 替换为 --private-mode true --network-name 房名 --network-secret 密码；也建议修改 11010 为随机高位端口。',
                          'Tip: For a single locked room, replace --relay-network-whitelist with --private-mode true --network-name <name> --network-secret <pass>.',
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

      final Widget? latencyBadge = node.lastRttMs != null
          ? TonalBadge(
              backgroundColor: cs.primaryContainer,
              foregroundColor: cs.onPrimaryContainer,
              label: '${node.lastRttMs!.toStringAsFixed(0)} ms',
            )
          : (ok && node.isUdpLike)
              ? TonalBadge(
                  backgroundColor: cs.secondaryContainer,
                  foregroundColor: cs.onSecondaryContainer,
                  label: s.t('UDP 就绪', 'UDP Ready'),
                )
              : failed
                  ? TonalBadge(
                      backgroundColor: cs.errorContainer,
                      foregroundColor: cs.onErrorContainer,
                      label: s.t('不可达', 'Offline'),
                    )
                  : null;

      Future<void> onPing() async {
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
            '确定删除节点「${node.name}」（${node.uri}）吗？',
            'Remove relay node "${node.name}" (${node.uri})?',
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
            // Clean 2-row mobile layout (< 460px): omits redundant globe icon so full node
            // name and full URI + port breathe edge-to-edge without truncation.
            if (tileBox.maxWidth < 460) {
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
                        const SizedBox(width: 2),
                        IconButton(
                          padding: EdgeInsets.zero,
                          constraints: const BoxConstraints.tightFor(
                            width: 28,
                            height: 28,
                          ),
                          style: const ButtonStyle(
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          ),
                          tooltip: s.t('测速', 'Ping'),
                          onPressed: isPinging ? null : onPing,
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
                                  size: 16,
                                ),
                        ),
                        if (!node.isBuiltin) ...[
                          if (!node.isPublic)
                            IconButton(
                              padding: EdgeInsets.zero,
                              constraints: const BoxConstraints.tightFor(
                                width: 28,
                                height: 28,
                              ),
                              style: const ButtonStyle(
                                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                              ),
                              tooltip: s.t('编辑', 'Edit'),
                              onPressed: _busyRelayIds.contains(node.id)
                                  ? null
                                  : () => _showAddRelayDialog(existing: node),
                              icon: const Icon(
                                Icons.edit_outlined,
                                size: 16,
                              ),
                            ),
                          IconButton(
                            padding: EdgeInsets.zero,
                            constraints: const BoxConstraints.tightFor(
                              width: 28,
                              height: 28,
                            ),
                            style: const ButtonStyle(
                              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            ),
                            tooltip: s.t('删除', 'Delete'),
                            onPressed:
                                _busyRelayIds.contains(node.id) ? null : onDelete,
                            icon: const Icon(
                              Icons.delete_outline_rounded,
                              size: 16,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ],
                ),
              );
            }

            // Desktop 1-line ListTile (>= 460px): clean 10px subordinate indent with
            // subtle status dot instead of redundant repeating globe avatars.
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
                    onPressed: isPinging ? null : onPing,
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
                        onPressed: _busyRelayIds.contains(node.id)
                            ? null
                            : () => _showAddRelayDialog(existing: node),
                        icon: const Icon(Icons.edit_outlined, size: 18),
                      ),
                    IconButton(
                      tooltip: s.t('删除', 'Delete'),
                      onPressed:
                          _busyRelayIds.contains(node.id) ? null : onDelete,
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
