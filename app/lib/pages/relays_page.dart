import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../state/app_controller.dart';

class RelaysPage extends StatefulWidget {
  const RelaysPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<RelaysPage> createState() => _RelaysPageState();
}

class _RelaysPageState extends State<RelaysPage> {
  final Set<String> _pingingIds = {};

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
                  hintText: s.t('例如：东京轻量云 / 腾讯云上海', 'e.g. Tokyo VPS'),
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
                    'Supports tcp://, udp://, wss://, wg:// or bare IP/host',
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

    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1040),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // Saved relays card
              Card(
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
                              Icon(Icons.cloud_queue_rounded, color: cs.primary),
                              const SizedBox(width: 10),
                              Text(
                                s.t('我的 EasyTier 中继节点', 'My EasyTier Relay Nodes'),
                                style: tt.titleMedium
                                    ?.copyWith(fontWeight: FontWeight.w600),
                              ),
                            ],
                          ),
                          FilledButton.icon(
                            onPressed:
                                c.coreConnected ? _showAddRelayDialog : null,
                            icon: const Icon(Icons.add_rounded),
                            label: Text(s.t('添加 VPS 节点', 'Add Relay')),
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      Text(
                        s.t(
                          'EasyTier 会优先尝试好友间 P2P 直连打洞；仅在严格 NAT 无法直连时才会通过你自建的 VPS 中继转发。',
                          'EasyTier attempts P2P hole-punching first and falls back to your custom VPS relay only under strict NAT.',
                        ),
                        style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                      ),
                      const SizedBox(height: 16),
                      if (relays.isEmpty)
                        Container(
                          width: double.infinity,
                          padding: const EdgeInsets.all(24),
                          decoration: BoxDecoration(
                            color: cs.surfaceContainer,
                            borderRadius: BorderRadius.circular(12),
                          ),
                          child: Column(
                            children: [
                              Icon(
                                Icons.dns_outlined,
                                size: 36,
                                color: cs.onSurfaceVariant,
                              ),
                              const SizedBox(height: 8),
                              Text(
                                s.t(
                                  '还没有保存自建 VPS 节点。点击右上角「添加 VPS 节点」录入，或参考下方 1 行 Docker 命令部署自己的节点。',
                                  'No custom VPS relays yet. Click Add Relay or deploy one with the Docker command below.',
                                ),
                                textAlign: TextAlign.center,
                                style: tt.bodyMedium
                                    ?.copyWith(color: cs.onSurfaceVariant),
                              ),
                            ],
                          ),
                        )
                      else
                        ListView.separated(
                          shrinkWrap: true,
                          physics: const NeverScrollableScrollPhysics(),
                          itemCount: relays.length,
                          separatorBuilder: (_, __) => const Divider(),
                          itemBuilder: (ctx, i) {
                            final node = relays[i];
                            final pinging = _pingingIds.contains(node.id);
                            return ListTile(
                              contentPadding:
                                  const EdgeInsets.symmetric(vertical: 4),
                              leading: CircleAvatar(
                                backgroundColor: node.reachable == true
                                    ? cs.primaryContainer
                                    : node.reachable == false
                                        ? cs.errorContainer
                                        : cs.surfaceContainerHighest,
                                foregroundColor: node.reachable == true
                                    ? cs.onPrimaryContainer
                                    : node.reachable == false
                                        ? cs.onErrorContainer
                                        : cs.onSurfaceVariant,
                                child: Icon(
                                  node.reachable == true
                                      ? Icons.check_rounded
                                      : node.reachable == false
                                          ? Icons.close_rounded
                                          : Icons.dns_rounded,
                                ),
                              ),
                              title: Text(
                                node.name,
                                style: const TextStyle(
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              subtitle: Text(
                                node.notes.isEmpty
                                    ? node.uri
                                    : '${node.uri}  ·  ${node.notes}',
                              ),
                              trailing: Wrap(
                                spacing: 8,
                                crossAxisAlignment: WrapCrossAlignment.center,
                                children: [
                                  if (node.lastRttMs != null)
                                    Chip(
                                      label: Text(
                                        '${node.lastRttMs!.toStringAsFixed(1)} ms',
                                      ),
                                      visualDensity: VisualDensity.compact,
                                    ),
                                  OutlinedButton(
                                    onPressed: pinging
                                        ? null
                                        : () async {
                                            setState(
                                              () => _pingingIds.add(node.id),
                                            );
                                            try {
                                              await c.pingRelay(node.id);
                                            } catch (e) {
                                              _toast(e.toString());
                                            } finally {
                                              if (mounted) {
                                                setState(
                                                  () => _pingingIds
                                                      .remove(node.id),
                                                );
                                              }
                                            }
                                          },
                                    child: Text(
                                      pinging
                                          ? s.t('测速中...', 'Testing...')
                                          : s.t('测速', 'Ping'),
                                    ),
                                  ),
                                  IconButton(
                                    tooltip: s.t('删除节点', 'Remove'),
                                    onPressed: () => c.removeRelay(node.id),
                                    icon: const Icon(
                                      Icons.delete_outline_rounded,
                                    ),
                                  ),
                                ],
                              ),
                            );
                          },
                        ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 20),

              // One-line self-hosted VPS deployment guide
              Card(
                color: cs.surfaceContainer,
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Icon(Icons.terminal_rounded, color: cs.primary),
                          const SizedBox(width: 10),
                          Text(
                            s.t('30 秒自建 EasyTier 中继指南 (VPS)', '30s Self-Hosted EasyTier VPS Guide'),
                            style: tt.titleMedium
                                ?.copyWith(fontWeight: FontWeight.w600),
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      Text(
                        s.t(
                          '在任意一台带公网 IP 的 Linux 云服务器（放行防火墙 TCP/UDP 11010 端口）执行下面这条命令即可完成部署，所有人房间流量均端到端加密：',
                          'Run this single Docker command on any Linux VPS with TCP/UDP 11010 open. All room traffic stays end-to-end encrypted:',
                        ),
                        style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                      ),
                      const SizedBox(height: 12),
                      Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(14),
                        decoration: BoxDecoration(
                          color: cs.surfaceContainerHighest,
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: const SelectableText(
                          _dockerOpenCmd,
                          style: TextStyle(
                            fontFamily: 'monospace',
                            fontSize: 12.5,
                          ),
                        ),
                      ),
                      const SizedBox(height: 12),
                      Align(
                        alignment: Alignment.centerRight,
                        child: FilledButton.tonalIcon(
                          onPressed: () async {
                            await Clipboard.setData(
                              const ClipboardData(text: _dockerOpenCmd),
                            );
                            _toast(s.t('部署命令已复制', 'Docker command copied'));
                          },
                          icon: const Icon(Icons.copy_rounded, size: 18),
                          label: Text(s.t('复制部署命令', 'Copy Command')),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
