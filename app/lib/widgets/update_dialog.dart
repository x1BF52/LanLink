import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import 'md3_motion.dart';

/// Two-line FlClash / Clash Verge / Mihomo override rules (no editing downloaded subscription YAML!).
const String kFlClashOverrideRules =
    '- PROCESS-NAME,easytier-core.exe,DIRECT\n'
    '- IP-CIDR,10.144.144.0/24,DIRECT,no-resolve';

/// Shows an MD3 update dialog with release notes, domestic-mirror 1-click self-update,
/// and browser release page fallback.
Future<void> showUpdateDialog(
  BuildContext context,
  AppController controller, {
  Future<void> Function()? onExitForUpdate,
}) async {
  final info = controller.snapshot.updateInfo;
  if (info == null) return;
  final s = controller.strings;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => _UpdateDialogContent(
      controller: controller,
      initialInfo: info,
      isZh: s.isZh,
      onExitForUpdate: onExitForUpdate,
    ),
  );
}

class _UpdateDialogContent extends StatefulWidget {
  const _UpdateDialogContent({
    required this.controller,
    required this.initialInfo,
    required this.isZh,
    this.onExitForUpdate,
  });

  final AppController controller;
  final UpdateInfo initialInfo;
  final bool isZh;
  final Future<void> Function()? onExitForUpdate;

  @override
  State<_UpdateDialogContent> createState() => _UpdateDialogContentState();
}

class _UpdateDialogContentState extends State<_UpdateDialogContent> {
  bool _downloading = false;
  String? _errorText;

  String t(String zh, String en) => widget.isZh ? zh : en;

  Future<void> _onApply() async {
    setState(() {
      _downloading = true;
      _errorText = null;
    });
    try {
      final res = await widget.controller.applyUpdate();
      if (!mounted) return;
      final exitCb = widget.onExitForUpdate;
      context.showToast(res.message);
      if (res.willRestart) {
        await Future<void>.delayed(const Duration(milliseconds: 500));
        if (exitCb != null) {
          await exitCb();
        } else {
          await widget.controller.shutdownCleanly();
          exit(0);
        }
        return;
      }
      if (mounted) Navigator.pop(context);
    } catch (e) {
      if (mounted) {
        setState(() {
          _downloading = false;
          _errorText = e.toString();
        });
      }
    }
  }

  String _formatSpeed(int? bps) {
    if (bps == null || bps <= 0) return '';
    if (bps >= 1024 * 1024) {
      return ' · ${(bps / (1024 * 1024)).toStringAsFixed(2)} MB/s';
    }
    return ' · ${(bps / 1024).toStringAsFixed(0)} KB/s';
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final info = widget.controller.snapshot.updateInfo ?? widget.initialInfo;
        final progress = widget.controller.updateProgress;
        final fraction = progress?.fraction;
        final String progressText;
        if (progress == null || progress.stage == 'racing') {
          progressText = t(
            '正在并发测速选择最快镜像并获取官方签名...',
            'Racing mirrors for fastest download & fetching signature...',
          );
        } else if (progress.stage == 'connecting') {
          final mirrorHint = progress.mirror.isNotEmpty
              ? '（${progress.mirror}）'
              : '';
          progressText = t(
            '正在连接高速镜像$mirrorHint...',
            'Connecting to mirror$mirrorHint...',
          );
        } else if (progress.stage == 'verifying') {
          progressText = t(
            '下载完成（${formatBytes(progress.downloadedBytes)}），正在校验 Ed25519 官方数字签名...',
            'Downloaded (${formatBytes(progress.downloadedBytes)}), verifying Ed25519 signature...',
          );
        } else {
          final got = formatBytes(progress.downloadedBytes);
          final totalStr = progress.totalBytes != null
              ? ' / ${formatBytes(progress.totalBytes!)}'
              : '';
          final pct = fraction != null ? ' (${(fraction * 100).round()}%)' : '';
          final spd = _formatSpeed(progress.speedBps);
          final via =
              progress.mirror.isNotEmpty ? ' · ${progress.mirror}' : '';
          progressText = t(
            '已下载 $got$totalStr$pct$spd$via',
            'Downloaded $got$totalStr$pct$spd$via',
          );
        }

        return AlertDialog(
          icon: const Icon(Icons.system_update_alt_rounded),
          title: Text(
            t(
              '发现新版本 v${info.latestVersion}',
              'Update Available: v${info.latestVersion}',
            ),
            textAlign: TextAlign.center,
          ),
          content: SizedBox(
            width: 460,
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Center(
                    child: Wrap(
                      spacing: 8,
                      runSpacing: 6,
                      alignment: WrapAlignment.center,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 4,
                          ),
                          decoration: BoxDecoration(
                            color: cs.primaryContainer,
                            borderRadius: BorderRadius.circular(999),
                          ),
                          child: Text(
                            'v${info.currentVersion}  →  v${info.latestVersion}',
                            style: tt.labelMedium?.copyWith(
                              color: cs.onPrimaryContainer,
                              fontWeight: FontWeight.w700,
                              fontFeatures: kTabularFigures,
                            ),
                          ),
                        ),
                        if (info.checkedVia.isNotEmpty)
                          Text(
                            t(
                              '来源：${info.checkedVia}',
                              'Via ${info.checkedVia}',
                            ),
                            style: tt.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 12),
                  if (info.releaseNotes.isNotEmpty) ...[
                    Text(
                      t('更新内容', 'Release Notes'),
                      style: tt.labelLarge?.copyWith(
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Container(
                      width: double.infinity,
                      constraints: const BoxConstraints(maxHeight: 200),
                      padding: const EdgeInsets.all(12),
                      decoration: BoxDecoration(
                        color: cs.surfaceContainerLow,
                        borderRadius: BorderRadius.circular(12),
                      ),
                      child: SingleChildScrollView(
                        child: SelectableText(
                          info.releaseNotes,
                          style: tt.bodySmall?.copyWith(height: 1.5),
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),
                  ],
                  Text(
                    t(
                      '点击下方按钮将自动通过国内高速镜像下载新版 LanLink.exe，校验完整性后自动替换并重启。',
                      'Downloads the latest LanLink.exe via accelerated mirrors, verifies integrity, and restarts automatically.',
                    ),
                    style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                  ),
                  if (_downloading) ...[
                    const SizedBox(height: 14),
                    ClipRRect(
                      borderRadius: BorderRadius.circular(999),
                      child: LinearProgressIndicator(
                        value: (progress?.stage == 'verifying' ||
                                progress?.stage == 'racing')
                            ? null
                            : fraction,
                        minHeight: 6,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      progressText,
                      style: tt.bodySmall?.copyWith(
                        color: cs.primary,
                        fontFeatures: kTabularFigures,
                      ),
                    ),
                  ],
                  if (_errorText != null) ...[
                    const SizedBox(height: 10),
                    Container(
                      width: double.infinity,
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(
                        color: cs.errorContainer,
                        borderRadius: BorderRadius.circular(10),
                      ),
                      child: Text(
                        _errorText!,
                        style: tt.bodySmall?.copyWith(
                          color: cs.onErrorContainer,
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
              onPressed: _downloading ? null : () => Navigator.pop(context),
              child: Text(t('稍后提醒', 'Later')),
            ),
            if (info.releaseUrl.isNotEmpty)
              OutlinedButton.icon(
                onPressed: _downloading
                    ? null
                    : () => widget.controller.openExternalUrl(info.releaseUrl),
                icon: const Icon(Icons.open_in_new_rounded, size: 16),
                label: Text(t('手动下载', 'Open Release')),
              ),
            FilledButton.icon(
              onPressed: _downloading ? null : _onApply,
              icon: _downloading
                  ? const SizedBox(
                      width: 15,
                      height: 15,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Icon(Icons.download_rounded, size: 17),
              label: Text(
                _downloading
                    ? t('下载中...', 'Updating...')
                    : t('一键加速更新', 'Update Now'),
              ),
            ),
          ],
        );
      },
    );
  }
}

/// Plain-language proxy TUN coexistence helper dialog (no hand-editing airport YAML files!).
Future<void> showProxyTunGuideDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  final cs = Theme.of(context).colorScheme;
  final tt = Theme.of(context).textTheme;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: const Icon(Icons.alt_route_rounded),
      title: Text(
        s.t('梯子 (FlClash / Clash) 联机共存指南', 'Proxy TUN Coexistence Tips'),
      ),
      content: SizedBox(
        width: 480,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                width: double.infinity,
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: cs.primaryContainer.withValues(alpha: 0.55),
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Text(
                  s.t(
                    '✅ 绝大多数情况下你什么都不用改！在「规则模式 (Rule)」下，通常可以直接正常开黑，完全不需要去翻改机场下载的 YAML 配置文件。',
                    'In most cases no changes are needed! Under Rule mode, LanLink usually works out of the box without editing subscription YAML files.',
                  ),
                  style: tt.bodySmall?.copyWith(
                    color: cs.onPrimaryContainer,
                    fontWeight: FontWeight.w600,
                    height: 1.45,
                  ),
                ),
              ),
              const SizedBox(height: 14),
              Text(
                s.t(
                  '仅当你发现房间里队友一直显示「中继」或延迟偏高时，任选其一即可：',
                  'Only if peers stay stuck on Relay or have unusually high ping, pick one:',
                ),
                style: tt.labelLarge?.copyWith(fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 8),
              Text(
                s.t(
                  '1. 最省事：确认梯子不是「全局模式」，或打联机游戏时随手把梯子的 TUN 开关关掉，打完再开。',
                  '1. Easiest: Make sure your proxy is in Rule mode (not Global), or temporarily pause proxy TUN while gaming.',
                ),
                style: tt.bodySmall?.copyWith(height: 1.5),
              ),
              const SizedBox(height: 8),
              Text(
                s.t(
                  '2. 进阶一劳永逸：在 FlClash / Clash Verge 的「覆写 / 自定义规则」里追加以下 2 行（点订阅更新也不会被冲掉）：',
                  '2. Permanent (optional): Paste these 2 rules into FlClash / Clash Verge Override rules (never overwritten by subscription updates):',
                ),
                style: tt.bodySmall?.copyWith(height: 1.5),
              ),
              const SizedBox(height: 8),
              Container(
                width: double.infinity,
                padding: const EdgeInsets.all(10),
                decoration: BoxDecoration(
                  color: cs.surfaceContainerLow,
                  borderRadius: BorderRadius.circular(10),
                  border: Border.all(color: cs.outlineVariant),
                ),
                child: const SelectableText(
                  kFlClashOverrideRules,
                  style: TextStyle(
                    fontFamily: kLanLinkMonoFontFamily,
                    fontFamilyFallback: kLanLinkMonoFontFallback,
                    fontSize: 12,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
      actions: [
        OutlinedButton.icon(
          onPressed: () async {
            try {
              await Clipboard.setData(
                const ClipboardData(text: kFlClashOverrideRules),
              );
              if (ctx.mounted) {
                ctx.showToast(
                  s.t('已复制 2 行直连覆写规则', 'Copied 2 DIRECT override rules'),
                );
              }
            } catch (e) {
              if (ctx.mounted) ctx.showToast(e.toString());
            }
          },
          icon: const Icon(Icons.copy_rounded, size: 16),
          label: Text(s.t('一键复制覆写规则', 'Copy Override Rules')),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(ctx),
          child: Text(s.t('知道了', 'Got it')),
        ),
      ],
    ),
  );
}
