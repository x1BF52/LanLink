import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import 'md3_motion.dart';

/// Two-line FlClash / Clash Verge / Mihomo override rules (covers all LanLink 10.144.x.0/24 subnets).
const String kFlClashOverrideRules =
    '- PROCESS-NAME,easytier-core.exe,DIRECT\n'
    '- IP-CIDR,10.144.0.0/16,DIRECT,no-resolve';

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
    barrierDismissible: false,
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
  double _maxSeenFraction = 0.0;

  @override
  void initState() {
    super.initState();
    final stage = widget.controller.updateProgress?.stage;
    if (stage != null &&
        stage != 'idle' &&
        stage != 'done' &&
        stage != 'error') {
      _downloading = true;
    }
    widget.controller.addListener(_syncMaxProgress);
    _syncMaxProgress();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_syncMaxProgress);
    super.dispose();
  }

  void _syncMaxProgress() {
    final progress = widget.controller.updateProgress;
    final stage = progress?.stage ?? 'racing';
    final rawFraction = progress?.fraction;
    if (stage == 'downloading' && rawFraction != null) {
      final clamped = rawFraction.clamp(0.0, 1.0);
      if (clamped > _maxSeenFraction) {
        _maxSeenFraction = clamped;
      }
    } else if (stage == 'verifying') {
      _maxSeenFraction = 1.0;
    }
  }

  String t(String zh, String en) => widget.isZh ? zh : en;

  Future<void> _onApply() async {
    if (Platform.isAndroid || Platform.isLinux) {
      if (_downloading) return;
      setState(() {
        _downloading = true;
        _errorText = null;
      });
      var popped = false;
      try {
        final info =
            widget.controller.snapshot.updateInfo ?? widget.initialInfo;
        String? url;
        for (final candidate in [info.downloadUrl, info.releaseUrl]) {
          final trimmed = candidate.trim();
          if (trimmed.startsWith('https://') &&
              trimmed.length > 'https://'.length) {
            url = trimmed;
            break;
          }
        }
        if (url == null) {
          if (mounted) {
            context.showToast(
              t(
                '暂无可用下载链接，请前往 GitHub Releases 手动下载',
                'No download URL available',
              ),
            );
          }
          return;
        }
        final opened = await widget.controller.openExternalUrl(url);
        if (!mounted) return;
        if (!opened) {
          context.showToast(
            t(
              '无法打开浏览器或下载链接，请手动访问 GitHub Releases',
              'Failed to open browser; please download from GitHub Releases manually',
            ),
            tone: ToastTone.error,
          );
          return;
        }
        Navigator.pop(context);
        popped = true;
        return;
      } catch (_) {
        if (mounted) {
          context.showToast(
            t(
              '无法打开浏览器或下载链接，请手动访问 GitHub Releases',
              'Failed to open browser; please download from GitHub Releases manually',
            ),
            tone: ToastTone.error,
          );
        }
        return;
      } finally {
        if (!popped) {
          if (mounted) {
            setState(() => _downloading = false);
          } else {
            _downloading = false;
          }
        }
      }
    }
    setState(() {
      _downloading = true;
      _errorText = null;
      _maxSeenFraction = 0.0;
    });
    try {
      final res = await widget.controller.applyUpdate();
      if (!mounted) return;
      final exitCb = widget.onExitForUpdate;
      context.showToast(res.message);
      if (res.willRestart) {
        await Future<void>.delayed(const Duration(milliseconds: 500));
        if (!mounted) return;
        try {
          if (exitCb != null) {
            await exitCb();
          } else {
            await widget.controller.shutdownCleanly();
            exit(0);
          }
        } catch (e) {
          if (mounted) {
            setState(() {
              _downloading = false;
              _errorText = e.toString();
            });
            context.showToast(
              t(
                '退出应用失败，请手动重启完成更新',
                'Failed to exit app; please restart manually to finish updating',
              ),
              tone: ToastTone.error,
            );
          }
          return;
        }
        if (!mounted) return;
        setState(() {
          _downloading = false;
          _errorText = t(
            '更新已就绪，但应用未能自动退出，请手动重启完成更新',
            'Update ready, but the app did not exit automatically — please restart manually',
          );
        });
        context.showToast(
          t(
            '更新已就绪，请手动重启应用完成更新',
            'Update ready — please restart the app to finish updating',
          ),
          tone: ToastTone.warning,
        );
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
      return '${(bps / (1024 * 1024)).toStringAsFixed(2)} MB/s';
    }
    return '${(bps / 1024).toStringAsFixed(0)} KB/s';
  }

  /// Lightweight Markdown inline parser (`**bold**` and `` `code` ``) so GitHub release
  /// notes render cleanly instead of showing raw Markdown punctuation.
  List<InlineSpan> _parseInlineMarkdown(
    String text,
    TextStyle baseStyle,
    ColorScheme cs,
  ) {
    final spans = <InlineSpan>[];
    final tokenRe = RegExp(r'\*\*(.+?)\*\*|`([^`]+)`');
    var cursor = 0;
    for (final m in tokenRe.allMatches(text)) {
      if (m.start > cursor) {
        spans.add(
          TextSpan(text: text.substring(cursor, m.start), style: baseStyle),
        );
      }
      final boldText = m.group(1);
      final codeText = m.group(2);
      if (boldText != null) {
        spans.add(
          TextSpan(
            text: boldText,
            style: baseStyle.copyWith(
              fontWeight: FontWeight.w700,
              color: cs.onSurface,
            ),
          ),
        );
      } else if (codeText != null) {
        spans.add(
          TextSpan(
            text: ' $codeText ',
            style: baseStyle.copyWith(
              fontFamily: kLanLinkMonoFontFamily,
              fontFamilyFallback: kLanLinkMonoFontFallback,
              fontSize: (baseStyle.fontSize ?? 12.5) - 0.5,
              color: cs.primary,
              backgroundColor: cs.primaryContainer.withValues(alpha: 0.4),
            ),
          ),
        );
      }
      cursor = m.end;
    }
    if (cursor < text.length) {
      spans.add(TextSpan(text: text.substring(cursor), style: baseStyle));
    }
    return spans;
  }

  Widget _buildReleaseNotesBody(
    BuildContext context,
    String rawNotes,
    ColorScheme cs,
    TextTheme tt,
  ) {
    final baseStyle = (tt.bodySmall ?? const TextStyle(fontSize: 12.5))
        .copyWith(height: 1.55, color: cs.onSurfaceVariant);
    final lines = rawNotes.replaceAll('\r\n', '\n').split('\n');
    final widgets = <Widget>[];

    for (final raw in lines) {
      final line = raw.trim();
      if (line.isEmpty) {
        if (widgets.isNotEmpty) widgets.add(const SizedBox(height: 6));
        continue;
      }
      if (line.startsWith('### ') || line.startsWith('## ') || line.startsWith('# ')) {
        final title = line.replaceFirst(RegExp(r'^#{1,3}\s+'), '').trim();
        if (widgets.isNotEmpty) widgets.add(const SizedBox(height: 8));
        widgets.add(
          Text(
            title,
            style: tt.labelLarge?.copyWith(
              fontWeight: FontWeight.w700,
              color: cs.onSurface,
            ),
          ),
        );
        widgets.add(const SizedBox(height: 3));
        continue;
      }
      if (line.startsWith('- ') || line.startsWith('* ') || line.startsWith('• ')) {
        final itemText = line.substring(2).trim();
        widgets.add(
          Padding(
            padding: const EdgeInsets.only(bottom: 4),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Padding(
                  padding: const EdgeInsets.only(top: 7, right: 8),
                  child: Container(
                    width: 4.5,
                    height: 4.5,
                    decoration: BoxDecoration(
                      color: cs.primary.withValues(alpha: 0.8),
                      shape: BoxShape.circle,
                    ),
                  ),
                ),
                Expanded(
                  child: RichText(
                    text: TextSpan(
                      children: _parseInlineMarkdown(itemText, baseStyle, cs),
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
        continue;
      }
      widgets.add(
        Padding(
          padding: const EdgeInsets.only(bottom: 4),
          child: RichText(
            text: TextSpan(
              children: _parseInlineMarkdown(line, baseStyle, cs),
            ),
          ),
        ),
      );
    }

    return SelectionArea(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: widgets,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return PopScope(
      canPop: !_downloading,
      child: ListenableBuilder(
        listenable: widget.controller,
        builder: (context, _) {
        final info = widget.controller.snapshot.updateInfo ?? widget.initialInfo;
        final progress = widget.controller.updateProgress;
        final stage = progress?.stage ?? 'racing';
        final rawFraction = progress?.fraction;
        final isIndeterminate = !_downloading ||
            progress == null ||
            stage == 'racing' ||
            stage == 'connecting' ||
            (stage == 'downloading' && rawFraction == null);

        final String stageLabel;
        if (progress == null || stage == 'racing') {
          stageLabel = t('正在并发测速选源...', 'Racing fastest mirrors...');
        } else if (stage == 'connecting') {
          stageLabel = t('正在连接加速镜像...', 'Connecting to mirror...');
        } else if (stage == 'verifying') {
          stageLabel = t('校验 Ed25519 官方签名...', 'Verifying Ed25519 signature...');
        } else {
          stageLabel = t('多线程加速下载中', 'Downloading update');
        }

        final String sizeText;
        if (progress != null && progress.downloadedBytes > 0) {
          final got = formatBytes(progress.downloadedBytes);
          sizeText = progress.totalBytes != null
              ? '$got / ${formatBytes(progress.totalBytes!)}'
              : got;
        } else {
          sizeText = t('准备下载...', 'Preparing...');
        }

        final speedPart = _formatSpeed(progress?.speedBps);
        final mirrorPart = progress?.mirror ?? '';
        final rightMeta = [
          if (speedPart.isNotEmpty) speedPart,
          if (mirrorPart.isNotEmpty) mirrorPart,
        ].join(' · ');

        final isCompactUpdateDialog =
            AppBreakpoints.isMobileWidth(MediaQuery.sizeOf(context).width);
        return AlertDialog(
          insetPadding: AppBreakpoints.dialogInsetPadding(context),
          contentPadding: isCompactUpdateDialog
              ? const EdgeInsets.fromLTRB(16, 16, 16, 12)
              : const EdgeInsets.fromLTRB(24, 18, 24, 14),
          icon: Container(
            width: 48,
            height: 48,
            decoration: BoxDecoration(
              color: cs.primaryContainer,
              shape: BoxShape.circle,
            ),
            child: Icon(
              Icons.arrow_circle_up_rounded,
              size: 28,
              color: cs.onPrimaryContainer,
            ),
          ),
          title: Text(
            t(
              '发现新版本 v${info.latestVersion}',
              'Update Available: v${info.latestVersion}',
            ),
            textAlign: TextAlign.center,
          ),
          content: SizedBox(
            width: responsiveDialogWidth(context, 540),
            child: SingleChildScrollView(
              padding: const EdgeInsets.only(right: 8),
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
                            horizontal: 11,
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
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 9,
                              vertical: 4,
                            ),
                            decoration: BoxDecoration(
                              color: cs.surfaceContainerHighest
                                  .withValues(alpha: 0.7),
                              borderRadius: BorderRadius.circular(999),
                            ),
                            child: Text(
                              '${t('检测源：', 'Source: ')}${info.checkedVia}',
                              style: tt.labelSmall?.copyWith(
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                          ),
                        if (!Platform.isAndroid && !Platform.isLinux)
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 9,
                              vertical: 4,
                            ),
                            decoration: BoxDecoration(
                              color:
                                  cs.secondaryContainer.withValues(alpha: 0.7),
                              borderRadius: BorderRadius.circular(999),
                            ),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Icon(
                                  Icons.verified_user_outlined,
                                  size: 13,
                                  color: cs.onSecondaryContainer,
                                ),
                                const SizedBox(width: 4),
                                Text(
                                  t('签名校验', 'Signed'),
                                  style: tt.labelSmall?.copyWith(
                                    color: cs.onSecondaryContainer,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ],
                            ),
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 14),
                  if (info.releaseNotes.isNotEmpty) ...[
                    Text(
                      t('更新内容', 'What’s New'),
                      style: tt.labelLarge?.copyWith(
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Container(
                      width: double.infinity,
                      constraints: const BoxConstraints(maxHeight: 200),
                      padding: const EdgeInsets.fromLTRB(14, 12, 8, 12),
                      decoration: BoxDecoration(
                        color: cs.surfaceContainerLow,
                        borderRadius: BorderRadius.circular(14),
                        border: Border.all(
                          color: cs.outlineVariant.withValues(alpha: 0.5),
                        ),
                      ),
                      child: SingleChildScrollView(
                        padding: const EdgeInsets.only(right: 8),
                        child: _buildReleaseNotesBody(
                          context,
                          info.releaseNotes,
                          cs,
                          tt,
                        ),
                      ),
                    ),
                    const SizedBox(height: 14),
                  ],
                  AnimatedSize(
                    duration: kMd3MediumDuration,
                    curve: Curves.easeOutCubic,
                    child: _downloading
                        ? Container(
                            width: double.infinity,
                            padding: const EdgeInsets.all(14),
                            decoration: BoxDecoration(
                              color: cs.surfaceContainerLow,
                              borderRadius: BorderRadius.circular(14),
                              border: Border.all(
                                color: cs.primary.withValues(alpha: 0.35),
                              ),
                            ),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Row(
                                  crossAxisAlignment: CrossAxisAlignment.center,
                                  children: [
                                    Icon(
                                      stage == 'racing'
                                          ? Icons.speed_rounded
                                          : stage == 'verifying'
                                              ? Icons.verified_user_outlined
                                              : stage == 'downloading'
                                                  ? Icons.downloading_rounded
                                                  : Icons.sync_rounded,
                                      size: 15,
                                      color: cs.primary,
                                    ),
                                    const SizedBox(width: 7),
                                    Expanded(
                                      child: Text(
                                        stageLabel,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: tt.labelLarge?.copyWith(
                                          color: cs.onSurface,
                                          fontWeight: FontWeight.w600,
                                        ),
                                      ),
                                    ),
                                    if (!isIndeterminate)
                                      TweenAnimationBuilder<double>(
                                        tween: Tween<double>(
                                          end: _maxSeenFraction * 100.0,
                                        ),
                                        duration:
                                            const Duration(milliseconds: 280),
                                        curve: Curves.easeOutCubic,
                                        builder: (_, pct, __) => Text(
                                          '${pct.round()}%',
                                          style: tt.titleMedium?.copyWith(
                                            fontSize: 17,
                                            height: 1.15,
                                            color: cs.primary,
                                            fontWeight: FontWeight.w700,
                                            fontFeatures: kTabularFigures,
                                          ),
                                        ),
                                      ),
                                  ],
                                ),
                                const SizedBox(height: 9),
                                ClipRRect(
                                  borderRadius: BorderRadius.circular(999),
                                  child: isIndeterminate || stage == 'verifying'
                                      ? const LinearProgressIndicator(
                                          minHeight: 8,
                                        )
                                      : TweenAnimationBuilder<double>(
                                          tween: Tween<double>(
                                            end: _maxSeenFraction,
                                          ),
                                          duration: const Duration(
                                            milliseconds: 280,
                                          ),
                                          curve: Curves.easeOutCubic,
                                          builder: (_, animatedVal, __) =>
                                              LinearProgressIndicator(
                                            value: animatedVal,
                                            minHeight: 8,
                                          ),
                                        ),
                                ),
                                const SizedBox(height: 8),
                                Row(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.baseline,
                                  textBaseline: TextBaseline.alphabetic,
                                  children: [
                                    Text(
                                      sizeText,
                                      style: tt.bodySmall?.copyWith(
                                        color: cs.onSurfaceVariant,
                                        fontWeight: FontWeight.w500,
                                        fontFeatures: kTabularFigures,
                                      ),
                                    ),
                                    const SizedBox(width: 8),
                                    Expanded(
                                      child: Text(
                                        rightMeta,
                                        textAlign: TextAlign.right,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: tt.labelMedium?.copyWith(
                                          fontSize: 12.5,
                                          color: cs.primary,
                                          fontWeight: FontWeight.w600,
                                          fontFeatures: kTabularFigures,
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ],
                            ),
                          )
                        : Text(
                            Platform.isAndroid
                                ? t(
                                    '点击下方前往下载最新 Android 安装包 (APK)',
                                    'Open the release page to download the latest Android APK.',
                                  )
                                : Platform.isLinux
                                    ? t(
                                        '点击下方前往下载最新 Linux 安装包',
                                        'Open the release page to download the latest Linux package.',
                                      )
                                    : t(
                                        '自动择优下载并校验签名，完成后重启生效。',
                                        'Races mirrors automatically, verifies the official Ed25519 signature, and restarts cleanly.',
                                      ),
                            style: tt.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                              height: 1.45,
                            ),
                          ),
                  ),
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
                label: Text(t('打开发布页', 'Open Release Page')),
              ),
            FilledButton.icon(
              onPressed: _downloading ? null : _onApply,
              icon: _downloading
                  ? const SizedBox(
                      width: 15,
                      height: 15,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Icon(Icons.arrow_circle_up_rounded, size: 18),
              label: Text(
                Platform.isAndroid
                    ? t('下载新版 APK', 'Download APK')
                    : Platform.isLinux
                        ? t('下载 Linux 新版', 'Download Update')
                        : (_downloading
                            ? t('升级中...', 'Updating...')
                            : t('立即升级', 'Update Now')),
              ),
            ),
          ],
          );
        },
      ),
    );
  }
}

/// Plain-language proxy TUN coexistence helper dialog.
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
        s.t('代理 TUN 共存建议', 'Proxy TUN Coexistence'),
      ),
      content: SizedBox(
        width: responsiveDialogWidth(ctx, 540),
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
                    '多数情况下在规则模式下即可直接联机，无需额外配置。',
                    'No changes are needed in most setups — LanLink works directly under Rule mode.',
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
                  '如果成员持续显示「中继」或延迟偏高，可任选以下方式排查：',
                  'If peers stay on Relay or latency is elevated, try one of the following:',
                ),
                style: tt.labelLarge?.copyWith(fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 8),
              Text(
                s.t(
                  '1. 确认代理处于规则模式，或联机时临时关闭代理 TUN。',
                  '1. Ensure your proxy client is in Rule mode (not Global), or temporarily pause proxy TUN.',
                ),
                style: tt.bodySmall?.copyWith(height: 1.5),
              ),
              const SizedBox(height: 8),
              Text(
                s.t(
                  '2. 可在 FlClash / Clash Verge 覆写规则中追加以下 2 行：',
                  '2. Optional: Add these 2 rules to FlClash / Clash Verge override rules:',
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
        TextButton(
          onPressed: () => Navigator.pop(ctx),
          child: Text(s.t('知道了', 'Got it')),
        ),
        FilledButton.icon(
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
      ],
    ),
  );
}
