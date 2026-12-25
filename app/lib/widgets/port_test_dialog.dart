import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../utils/ui_helpers.dart';
import 'md3_motion.dart';

/// Focused MD3 dialog for testing virtual-LAN game port reachability (TCP/UDP/Both).
Future<void> showPortTestDialog(
  BuildContext context,
  AppController controller,
  String defaultIp,
) async {
  final s = controller.strings;
  final pinnedSessionId = controller.snapshot.session.isActive &&
          controller.snapshot.session.sessionId.isNotEmpty
      ? controller.snapshot.session.sessionId
      : null;
  final ipCtrl = TextEditingController(text: defaultIp);
  final portCtrl = TextEditingController(text: '25565');
  final pingPortCtrl = TextEditingController();
  var diagTab = 'port'; // 'port' | 'ping'
  var proto = 'tcp';
  bool testing = false;
  var reqSeq = 0;
  String? portError;
  PortTestResult? result;
  ContinuousPingReport? pingReport;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [ipCtrl, portCtrl, pingPortCtrl],
      child: StatefulBuilder(
        builder: (ctx, setDialogState) {
          final cs = Theme.of(ctx).colorScheme;
          final tt = Theme.of(ctx).textTheme;

          Future<void> runTest() async {
            final mySeq = ++reqSeq;
            if (diagTab == 'ping') {
              final rawPingPort = pingPortCtrl.text.trim();
              int? optPort;
              if (rawPingPort.isNotEmpty) {
                final parsed = int.tryParse(rawPingPort);
                if (parsed == null || parsed <= 0 || parsed > 65535) {
                  setDialogState(() {
                    pingReport = ContinuousPingReport(
                      targetIp: ipCtrl.text.trim(),
                      method: 'error',
                      lossPct: 100,
                      detail: s.t(
                        '可选 TCP 端口无效（请输入 1–65535，或留空使用 ICMP Ping）',
                        'Invalid optional TCP port (enter 1–65535, or leave empty for ICMP Ping)',
                      ),
                    );
                  });
                  return;
                }
                optPort = parsed;
              }
              setDialogState(() {
                testing = true;
                pingReport = null;
              });
              try {
                final rep = await controller.runContinuousPing(
                  targetIp: ipCtrl.text.trim(),
                  port: optPort,
                  count: 6,
                  sessionId: pinnedSessionId,
                );
                if (!ctx.mounted || mySeq != reqSeq) return;
                setDialogState(() => pingReport = rep);
              } catch (e) {
                if (!ctx.mounted || mySeq != reqSeq) return;
                setDialogState(
                  () => pingReport = ContinuousPingReport(
                    targetIp: ipCtrl.text.trim(),
                    method: 'error',
                    lossPct: 100,
                    detail: e.toString(),
                  ),
                );
              } finally {
                if (ctx.mounted && mySeq == reqSeq) {
                  setDialogState(() => testing = false);
                }
              }
              return;
            }

            final p = int.tryParse(portCtrl.text.trim()) ?? 0;
            if (p <= 0 || p > 65535) {
              setDialogState(() {
                portError = s.t(
                  '请输入 1–65535 之间的端口',
                  'Enter a port between 1 and 65535',
                );
              });
              return;
            }
            setDialogState(() {
              testing = true;
              portError = null;
              result = null;
            });
            try {
              final res = await controller.testRemotePort(
                targetIp: ipCtrl.text.trim(),
                port: p,
                protocol: proto,
              );
              if (!ctx.mounted || mySeq != reqSeq) return;
              setDialogState(() => result = res);
            } catch (e) {
              if (!ctx.mounted || mySeq != reqSeq) return;
              setDialogState(
                () => result = PortTestResult(
                  reachable: false,
                  status: 'unknown',
                  detail: e.toString(),
                ),
              );
            } finally {
              if (ctx.mounted && mySeq == reqSeq) {
                setDialogState(() => testing = false);
              }
            }
          }

          final quickPresets = [
            ('RDP', '3389', 'tcp'),
            ('SSH', '22', 'tcp'),
            ('SMB', '445', 'tcp'),
            ('MC Java', '25565', 'tcp'),
            (s.t('泰拉瑞亚', 'Terraria'), '7777', 'tcp'),
            (s.t('星露谷', 'Stardew'), '24642', 'udp'),
          ];

          final isCompactDialog =
              AppBreakpoints.isCompactToolbar(MediaQuery.sizeOf(ctx).width);
          return AlertDialog(
            insetPadding: AppBreakpoints.dialogInsetPadding(ctx),
            icon: const Icon(Icons.troubleshoot_rounded),
            title: Text(s.t('端口与延迟诊断', 'Port & Latency Diagnostics')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 540),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SizedBox(
                      width: double.infinity,
                      child: SegmentedButton<String>(
                        showSelectedIcon: false,
                        segments: [
                          ButtonSegment(
                            value: 'port',
                            label: Text(
                              isCompactDialog
                                  ? s.t('端口测试', 'Port')
                                  : s.t('端口连通性', 'Port Test'),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                          ButtonSegment(
                            value: 'ping',
                            label: Text(
                              isCompactDialog
                                  ? s.t('延迟 · 丢包', 'Ping')
                                  : s.t('连续延迟 / 丢包', 'Continuous Ping'),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                        ],
                        selected: {diagTab},
                        onSelectionChanged: testing
                            ? null
                            : (v) => setDialogState(() => diagTab = v.first),
                      ),
                    ),
                    const SizedBox(height: 12),
                    if (diagTab == 'port') ...[
                      Text(
                        s.t(
                          '检测目标虚拟 IP 的指定端口是否可达。',
                          'Check whether the target port is reachable over the virtual LAN.',
                        ),
                        style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                      ),
                      const SizedBox(height: 12),
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: [
                          for (final preset in quickPresets)
                            ActionChip(
                              visualDensity: VisualDensity.compact,
                              label: Text('${preset.$1} · ${preset.$2}'),
                              onPressed: testing
                                  ? null
                                  : () {
                                      setDialogState(() {
                                        reqSeq++;
                                        portCtrl.text = preset.$2;
                                        portError = null;
                                        result = null;
                                        proto = preset.$3;
                                      });
                                    },
                            ),
                        ],
                      ),
                      const SizedBox(height: 12),
                      Row(
                        children: [
                          Expanded(
                            flex: 3,
                            child: TextField(
                              controller: ipCtrl,
                              onChanged: (_) => setDialogState(() {
                                reqSeq++;
                                testing = false;
                                result = null;
                                pingReport = null;
                              }),
                              decoration: InputDecoration(
                                labelText: s.t('目标虚拟 IP', 'Target IP'),
                              ),
                            ),
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            flex: 2,
                            child: TextField(
                              controller: portCtrl,
                              keyboardType: TextInputType.number,
                              onChanged: (_) => setDialogState(() {
                                reqSeq++;
                                testing = false;
                                portError = null;
                                result = null;
                              }),
                              decoration: InputDecoration(
                                labelText: s.t('目标端口', 'Port'),
                                errorText: portError,
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 10),
                      SegmentedButton<String>(
                        showSelectedIcon: false,
                        segments: const [
                          ButtonSegment(value: 'tcp', label: Text('TCP')),
                          ButtonSegment(value: 'udp', label: Text('UDP')),
                          ButtonSegment(value: 'both', label: Text('TCP+UDP')),
                        ],
                        selected: {proto},
                        onSelectionChanged: testing
                            ? null
                            : (v) => setDialogState(() {
                                  proto = v.first;
                                  result = null;
                                  portError = null;
                                }),
                      ),
                      AnimatedSize(
                        duration: kMd3MediumDuration,
                        curve: Curves.easeOutCubic,
                        child: result == null
                            ? const SizedBox.shrink()
                            : Padding(
                                padding: const EdgeInsets.only(top: 12),
                                child: Container(
                                  width: double.infinity,
                                  padding: const EdgeInsets.all(12),
                                  decoration: BoxDecoration(
                                    color: result!.reachable
                                        ? cs.primaryContainer
                                            .withValues(alpha: 0.65)
                                        : (result!.isUnknown
                                            ? cs.secondaryContainer
                                                .withValues(alpha: 0.65)
                                            : cs.errorContainer),
                                    borderRadius: BorderRadius.circular(12),
                                  ),
                                  child: Row(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      Icon(
                                        result!.reachable
                                            ? Icons.check_circle_outline_rounded
                                            : (result!.isUnknown
                                                ? Icons.help_outline_rounded
                                                : Icons.error_outline_rounded),
                                        size: 18,
                                        color: result!.reachable
                                            ? cs.onPrimaryContainer
                                            : (result!.isUnknown
                                                ? cs.onSecondaryContainer
                                                : cs.onErrorContainer),
                                      ),
                                      const SizedBox(width: 8),
                                      Expanded(
                                        child: Text(
                                          result!.detail,
                                          style: tt.bodySmall?.copyWith(
                                            color: result!.reachable
                                                ? cs.onPrimaryContainer
                                                : (result!.isUnknown
                                                    ? cs.onSecondaryContainer
                                                    : cs.onErrorContainer),
                                            fontWeight: FontWeight.w500,
                                          ),
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                      ),
                    ] else ...[
                      Text(
                        s.t(
                          '连续 6 次探测延迟抖动与丢包。',
                          'Runs 6 probes to measure RTT jitter, packet loss and live tunnel route.',
                        ),
                        style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                      ),
                      const SizedBox(height: 12),
                      Row(
                        children: [
                          Expanded(
                            flex: 3,
                            child: TextField(
                              controller: ipCtrl,
                              onChanged: (_) => setDialogState(() {
                                reqSeq++;
                                testing = false;
                                result = null;
                                pingReport = null;
                              }),
                              decoration: InputDecoration(
                                labelText: s.t('目标虚拟/内网 IP', 'Target IP'),
                              ),
                            ),
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            flex: 2,
                            child: TextField(
                              controller: pingPortCtrl,
                              keyboardType: TextInputType.number,
                              onChanged: (_) => setDialogState(() {
                                reqSeq++;
                                testing = false;
                                pingReport = null;
                              }),
                              decoration: InputDecoration(
                                labelText: s.t('TCP 端口', 'TCP Port'),
                                hintText: s.t('留空 ICMP', 'ICMP'),
                              ),
                            ),
                          ),
                        ],
                      ),
                      AnimatedSize(
                        duration: kMd3MediumDuration,
                        curve: Curves.easeOutCubic,
                        child: pingReport == null
                            ? const SizedBox.shrink()
                            : Padding(
                                padding: const EdgeInsets.only(top: 12),
                                child: Container(
                                  width: double.infinity,
                                  padding: const EdgeInsets.all(12),
                                  decoration: BoxDecoration(
                                    color: pingReport!.received > 0
                                        ? cs.primaryContainer
                                            .withValues(alpha: 0.65)
                                        : cs.errorContainer,
                                    borderRadius: BorderRadius.circular(12),
                                  ),
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      Row(
                                        crossAxisAlignment:
                                            CrossAxisAlignment.start,
                                        children: [
                                          Icon(
                                            pingReport!.received > 0
                                                ? Icons
                                                    .check_circle_outline_rounded
                                                : Icons.error_outline_rounded,
                                            size: 18,
                                            color: pingReport!.received > 0
                                                ? cs.onPrimaryContainer
                                                : cs.onErrorContainer,
                                          ),
                                          const SizedBox(width: 8),
                                          Expanded(
                                            child: Text(
                                              pingReport!.detail,
                                              style: tt.bodySmall?.copyWith(
                                                color:
                                                    pingReport!.received > 0
                                                        ? cs.onPrimaryContainer
                                                        : cs.onErrorContainer,
                                                fontWeight: FontWeight.w600,
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                      if (pingReport!.routeType != null) ...[
                                        const SizedBox(height: 4),
                                        Text(
                                          s.t(
                                            '当前通道：${pingReport!.routeType == "p2p" ? "P2P 直连" : "中继转发"} · 协议 ${pingReport!.tunnelProto ?? "-"} · 探测方式 ${pingReport!.method}',
                                            'Route: ${pingReport!.routeType} · Proto: ${pingReport!.tunnelProto ?? "-"} · ${pingReport!.method}',
                                          ),
                                          style: tt.labelSmall?.copyWith(
                                            color: cs.onSurfaceVariant,
                                          ),
                                        ),
                                      ],
                                      if (pingReport!.samplesMs.isNotEmpty) ...[
                                        const SizedBox(height: 8),
                                        Wrap(
                                          spacing: 6,
                                          runSpacing: 6,
                                          children: [
                                            for (var i = 0;
                                                i <
                                                    pingReport!
                                                        .samplesMs.length;
                                                i++)
                                              Container(
                                                padding:
                                                    const EdgeInsets.symmetric(
                                                  horizontal: 8,
                                                  vertical: 4,
                                                ),
                                                decoration: BoxDecoration(
                                                  color: pingReport!
                                                              .samplesMs[i] !=
                                                          null
                                                      ? cs.surfaceContainerHighest
                                                      : cs.errorContainer,
                                                  borderRadius:
                                                      BorderRadius.circular(8),
                                                ),
                                                child: Text(
                                                  pingReport!.samplesMs[i] !=
                                                          null
                                                      ? '#${i + 1} ${pingReport!.samplesMs[i]!.toStringAsFixed(1)}ms'
                                                      : '#${i + 1} ${s.t("超时", "Timeout")}',
                                                  style: tt.labelSmall?.copyWith(
                                                    fontWeight: FontWeight.w600,
                                                  ),
                                                ),
                                              ),
                                          ],
                                        ),
                                      ],
                                    ],
                                  ),
                                ),
                              ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(ctx),
                child: Text(s.t('关闭', 'Close')),
              ),
              FilledButton.icon(
                onPressed: testing ? null : runTest,
                icon: testing
                    ? const SizedBox(
                        width: 15,
                        height: 15,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.radar_rounded, size: 17),
                label: Text(
                  diagTab == 'ping'
                      ? s.t('开始连续探测', 'Run Ping')
                      : s.t('开始测试', 'Test Port'),
                ),
              ),
            ],
          );
        },
      ),
    ),
  );
}
