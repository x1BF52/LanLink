import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../widgets/common_card.dart';

class RelaysPage extends StatefulWidget {
  const RelaysPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<RelaysPage> createState() => _RelaysPageState();
}

class _RelaysPageState extends State<RelaysPage> {
  final Set<String> _pingingIds = {};
  bool _pingingAll = false;
  bool _syncingPublic = false;

  static const String _dockerOpenCmd =
      'docker run -d --name easytier --restart always --network host '
      'easytier/easytier:latest --no-tun -l tcp://0.0.0.0:11010 -l udp://0.0.0.0:11010';

  void _toast(String msg) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  Future<void> _showAddRelayDialog() async {
    final c = widget.controller;
    final s = c.strings;
    final nameCtrl = TextEditingController();
    final uriCtrl = TextEditingController();
    final notesCtrl = TextEditingController();

    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.dns_rounded),
        title: Text(s.t('添加自建 EasyTier VPS 节点', 'Add Custom EasyTier VPS')),
        content: SizedBox(
          width: 440,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextField(
                controller: nameCtrl,
                decoration: InputDecoration(
                  labelText: s.t('节点别名', 'Node Name'),
                  hintText: s.t('例如：腾讯云上海 / 阿里云北京', 'e.g. Shanghai VPS'),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: uriCtrl,
                decoration: InputDecoration(
                  labelText: s.t('节点地址 (默认端口 11010)', 'EasyTier URI'),
                  hintText: 'tcp://your-vps.com:11010',
                  helperText: s.t(
                    '支持 tcp://、udp://、wss://、wg:// 或直接填 IP/域名',
                    'Supports tcp://, udp://, wss://, wg:// or bare host',
                  ),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: notesCtrl,
                decoration: InputDecoration(
                  labelText: s.t('备注（可选）', 'Notes (Optional)'),
                  hintText: s.t('带宽、地区等', 'Region / bandwidth'),
                ),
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
            child: Text(s.t('保存节点', 'Save')),
          ),
        ],
      ),
    );

    if (ok == true && uriCtrl.text.trim().isNotEmpty) {
      try {
        await c.addRelay(
          name: nameCtrl.text.trim(),
          uri: uriCtrl.text.trim(),
          notes: notesCtrl.text.trim(),
        );
        _toast(s.t('已保存自建中继节点', 'Relay node saved'));
      } catch (e) {
        _toast(e.toString());
      }
    }

    nameCtrl.dispose();
    uriCtrl.dispose();
    notesCtrl.dispose();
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

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(14, 4, 14, 36),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // Action Toolbar
              Wrap(
                spacing: 10,
                runSpacing: 10,
                children: [
                  FilledButton.icon(
                    onPressed: c.coreConnected ? _showAddRelayDialog : null,
                    icon: const Icon(Icons.add_rounded, size: 18),
                    label: Text(s.t('添加自建 VPS', 'Add Custom VPS')),
                  ),
                  FilledButton.tonalIcon(
                    onPressed: (_pingingAll || !c.coreConnected)
                        ? null
                        : () async {
                            setState(() => _pingingAll = true);
                            try {
                              await c.pingAllRelays();
                              _toast(s.t('全部节点测速完成', 'Finished pinging all nodes'));
                            } catch (e) {
                              _toast(e.toString());
                            } finally {
                              if (mounted) setState(() => _pingingAll = false);
                            }
                          },
                    icon: _pingingAll
                        ? const SizedBox(
                            width: 15,
                            height: 15,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.speed_rounded, size: 18),
                    label: Text(s.t('全部测速', 'Ping All')),
                  ),
                  OutlinedButton.icon(
                    onPressed: (_syncingPublic || !c.coreConnected)
                        ? null
                        : () async {
                            setState(() => _syncingPublic = true);
                            try {
                              await c.syncPublicRelays();
                              _toast(s.t('已同步并测速社区公益节点', 'Synced public relays'));
                            } catch (e) {
                              _toast(e.toString());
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
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.cloud_sync_outlined, size: 18),
                    label: Text(s.t('同步社区公益节点', 'Sync Public Nodes')),
                  ),
                ],
              ),
              const SizedBox(height: 16),

              // Section 1: Verified Public EasyTier Nodes
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.public_rounded,
                      title: s.t('内置公益 EasyTier 节点（已实测握手可用）', 'Verified Public EasyTier Nodes'),
                      trailing: TonalBadge(
                        label: '${publicRelays.length}',
                        backgroundColor: cs.primaryContainer,
                        foregroundColor: cs.onPrimaryContainer,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      s.t(
                        '所有节点均已通过 EasyTier 协议实测握手，默认用于协助双方 P2P 打洞并在严格 NAT 下自动中继（全程端到端加密，节点无法窥探游戏流量）。',
                        'Verified with real EasyTier handshake. Used for P2P hole-punching and encrypted relay fallback.',
                      ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                    const SizedBox(height: 10),
                    if (publicRelays.isEmpty)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 12),
                        child: Text(
                          s.t('暂无公益节点，点击上方「同步社区公益节点」即可恢复。', 'Click Sync Public Nodes to restore.'),
                          style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                        ),
                      )
                    else
                      ..._buildRelayList(context, publicRelays),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // Section 2: Custom Self-Hosted VPS Nodes
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.dns_outlined,
                      title: s.t('我的自建 VPS 节点', 'Custom Self-Hosted VPS'),
                      trailing: TonalBadge(label: '${customRelays.length}'),
                    ),
                    const SizedBox(height: 10),
                    if (customRelays.isEmpty)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 12),
                        child: Text(
                          s.t(
                            '未添加自建节点。如果你自己有云服务器，可点击上方「添加自建 VPS」获得更稳定的专属带宽。',
                            'No custom VPS added yet. Built-in public nodes already work out of the box.',
                          ),
                          style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                        ),
                      )
                    else
                      ..._buildRelayList(context, customRelays),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // Section 3: 30s Docker Deployment Guide
              CommonCard(
                color: cs.surfaceContainerLow,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.terminal_rounded,
                      title: s.t('30 秒自建专属 EasyTier 中继 (Docker)', '30s Self-Hosted EasyTier VPS'),
                      trailing: FilledButton.tonalIcon(
                        style: FilledButton.styleFrom(
                          visualDensity: VisualDensity.compact,
                        ),
                        onPressed: () async {
                          await Clipboard.setData(
                            const ClipboardData(text: _dockerOpenCmd),
                          );
                          _toast(s.t('部署命令已复制', 'Docker command copied'));
                        },
                        icon: const Icon(Icons.copy_rounded, size: 16),
                        label: Text(s.t('复制命令', 'Copy')),
                      ),
                    ),
                    const SizedBox(height: 8),
                    Text(
                      s.t(
                        '在任意放行 TCP/UDP 11010 端口的 Linux 云服务器执行下面命令即可拥有私人低延迟中继：',
                        'Run on any Linux VPS with TCP/UDP 11010 open:',
                      ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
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
                        _dockerOpenCmd,
                        style: TextStyle(
                          fontFamily: 'monospace',
                          fontSize: 12,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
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

      if (i > 0) items.add(const Divider());
      items.add(
        ListTile(
          dense: true,
          contentPadding: const EdgeInsets.symmetric(vertical: 2),
          leading: CircleAvatar(
            radius: 18,
            backgroundColor: ok
                ? cs.primaryContainer
                : failed
                    ? cs.errorContainer
                    : cs.surfaceContainerHighest,
            foregroundColor: ok
                ? cs.onPrimaryContainer
                : failed
                    ? cs.onErrorContainer
                    : cs.onSurfaceVariant,
            child: Icon(
              node.isPublic ? Icons.public_rounded : Icons.dns_rounded,
              size: 18,
            ),
          ),
          title: Row(
            children: [
              Flexible(
                child: Text(
                  node.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: tt.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
              ),
              const SizedBox(width: 8),
              if (node.lastRttMs != null)
                TonalBadge(
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  label: '${node.lastRttMs!.toStringAsFixed(0)} ms',
                )
              else if (failed)
                TonalBadge(
                  backgroundColor: cs.errorContainer,
                  foregroundColor: cs.onErrorContainer,
                  label: s.t('不可达', 'Unreachable'),
                ),
            ],
          ),
          subtitle: Text(
            node.notes.isEmpty ? node.uri : '${node.uri}  ·  ${node.notes}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: tt.bodySmall?.copyWith(
              color: cs.onSurfaceVariant,
              fontFeatures: kTabularFigures,
            ),
          ),
          trailing: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextButton(
                onPressed: isPinging
                    ? null
                    : () async {
                        setState(() => _pingingIds.add(node.id));
                        try {
                          final res = await c.pingRelay(node.id);
                          _toast(
                            res.reachable == true
                                ? s.t(
                                    '${res.name}: 连通 (${res.lastRttMs?.toStringAsFixed(0) ?? '-'} ms)',
                                    '${res.name}: OK (${res.lastRttMs?.toStringAsFixed(0) ?? '-'} ms)',
                                  )
                                : s.t('${res.name}: 无法连通', '${res.name}: unreachable'),
                          );
                        } catch (e) {
                          _toast(e.toString());
                        } finally {
                          if (mounted) {
                            setState(() => _pingingIds.remove(node.id));
                          }
                        }
                      },
                child: Text(isPinging ? '...' : s.t('测速', 'Ping')),
              ),
              IconButton(
                tooltip: s.t('删除', 'Delete'),
                onPressed: () => c.removeRelay(node.id),
                icon: const Icon(Icons.delete_outline_rounded, size: 18),
              ),
            ],
          ),
        ),
      );
    }
    return items;
  }
}
