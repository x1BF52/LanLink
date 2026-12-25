import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../theme/breakpoints.dart';
import '../widgets/md3_motion.dart';

/// Compute a finite AlertDialog content width that matches `preferred` on desktop
/// while filling the comfortable mobile dialog width cleanly (zero horizontal squeezing).
double responsiveDialogWidth(BuildContext context, double preferred) {
  final screenW = MediaQuery.sizeOf(context).width;
  if (AppBreakpoints.isMobileWidth(screenW)) {
    // Matches showMd3Dialog's 14dp horizontal insetPadding + 24dp AlertDialog contentPadding.
    final available = screenW - 76.0;
    return available.clamp(200.0, preferred);
  }
  final available = screenW - 128.0;
  return available.clamp(240.0, preferred);
}

/// Semantic tone for floating toasts.
enum ToastTone { auto, info, ok, warning, error }

/// Tracks the currently displayed desktop floating toast so rapid messages cleanly replace each other.
OverlayEntry? _activeToastEntry;

/// Shared UI helpers to provide a refined, compact desktop toast pill (no full-width SnackBar bar)
/// and shared byte formatting across pages.
extension LanLinkUiX on BuildContext {
  void showToast(
    String message, {
    Duration? duration,
    ToastTone tone = ToastTone.auto,
  }) {
    if (!mounted) return;
    final effectiveDuration = duration ??
        Duration(
          milliseconds: (1800 + message.length * 38).clamp(2200, 4200).toInt(),
        );
    final overlay = Overlay.maybeOf(this, rootOverlay: true);
    if (overlay == null) {
      final messenger = ScaffoldMessenger.maybeOf(this);
      if (messenger != null) {
        messenger
          ..hideCurrentSnackBar()
          ..showSnackBar(SnackBar(content: Text(message)));
      }
      return;
    }

    if (_activeToastEntry?.mounted == true) {
      _activeToastEntry!.remove();
    }
    _activeToastEntry = null;

    late final OverlayEntry entry;
    entry = OverlayEntry(
      builder: (ctx) => _DesktopToastPill(
        message: message,
        duration: effectiveDuration,
        tone: tone,
        onDismissed: () {
          if (_activeToastEntry == entry) {
            _activeToastEntry = null;
          }
          if (entry.mounted) {
            entry.remove();
          }
        },
      ),
    );
    _activeToastEntry = entry;
    overlay.insert(entry);
  }
}

class _DesktopToastPill extends StatefulWidget {
  const _DesktopToastPill({
    required this.message,
    required this.duration,
    required this.tone,
    required this.onDismissed,
  });

  final String message;
  final Duration duration;
  final ToastTone tone;
  final VoidCallback onDismissed;

  @override
  State<_DesktopToastPill> createState() => _DesktopToastPillState();
}

class _DesktopToastPillState extends State<_DesktopToastPill>
    with SingleTickerProviderStateMixin {
  late final AnimationController _ctrl;
  late final Animation<double> _opacity;
  late final Animation<double> _scale;
  late final Animation<Offset> _slide;
  Timer? _autoDismissTimer;
  DateTime? _timerStartedAt;
  late int _remainingMs;
  bool _dismissing = false;

  @override
  void initState() {
    super.initState();
    _remainingMs = widget.duration.inMilliseconds;
    _ctrl = AnimationController(
      vsync: this,
      duration: kMd3ShortDuration,
      reverseDuration: const Duration(milliseconds: 140),
    );
    final curved = CurvedAnimation(
      parent: _ctrl,
      curve: kMd3EmphasizedDecelerate,
      reverseCurve: Curves.easeInCubic,
    );
    _opacity = curved;
    _scale = Tween<double>(begin: 0.96, end: 1.0).animate(curved);
    _slide = Tween<Offset>(
      begin: const Offset(0, 0.22),
      end: Offset.zero,
    ).animate(curved);
    _ctrl.forward();

    _startDismissTimer();
  }

  void _startDismissTimer() {
    _autoDismissTimer?.cancel();
    _timerStartedAt = DateTime.now();
    _autoDismissTimer = Timer(Duration(milliseconds: _remainingMs), _dismiss);
  }

  void _pauseDismissTimer() {
    if (_autoDismissTimer != null && _timerStartedAt != null) {
      final elapsed = DateTime.now().difference(_timerStartedAt!).inMilliseconds;
      _remainingMs = (_remainingMs - elapsed).clamp(1200, 10000);
    }
    _autoDismissTimer?.cancel();
    _autoDismissTimer = null;
  }

  void _resumeDismissTimer() {
    if (_dismissing || !mounted) return;
    _startDismissTimer();
  }

  Future<void> _dismiss() async {
    if (_dismissing || !mounted) return;
    _dismissing = true;
    _autoDismissTimer?.cancel();
    try {
      await _ctrl.reverse();
    } catch (_) {}
    if (mounted) {
      widget.onDismissed();
    }
  }

  @override
  void dispose() {
    _autoDismissTimer?.cancel();
    _ctrl.dispose();
    super.dispose();
  }

  bool _startsWithEmoji(String text) {
    final t = text.trimLeft();
    if (t.isEmpty) return false;
    final first = t.runes.first;
    return first >= 0x1F300 || (first >= 0x2600 && first <= 0x27BF);
  }

  static final RegExp _enErrorPattern = RegExp(
    r'\b(error|failed|fail|timeout|denied|invalid|conflict|required|cannot|unable|missing)\b',
  );
  static final RegExp _enOkPattern = RegExp(
    r'\b(copied|saved|updated|restored|switched|synced|accepted|sent|done|installed|uninstalled|reconnected)\b',
  );

  ToastTone _inferTone(String text) {
    final lower = text.toLowerCase();
    // Evaluate error hints BEFORE neutral info hints so messages like "取消失败" are never softened to info.
    const zhImmediateOkPrefixes = [
      '已复制',
      '已导出',
      '已保存',
    ];
    for (final p in zhImmediateOkPrefixes) {
      if (lower.startsWith(p)) return ToastTone.ok;
    }
    if (RegExp(r'\b(copied|exported)\b').hasMatch(lower) &&
        !lower.contains('fail') &&
        !lower.contains('unable')) {
      return ToastTone.ok;
    }
    const zhErrorHints = [
      '失败',
      '错误',
      '异常',
      '无法',
      '超时',
      '冲突',
      '拒绝',
      '未找到',
      '未完成',
      '未成功',
      '未获取',
      '不支持',
      '必须',
      '缺少',
    ];
    for (final k in zhErrorHints) {
      if (lower.contains(k)) return ToastTone.error;
    }
    if (_enErrorPattern.hasMatch(lower)) return ToastTone.error;
    const zhInfoHints = ['已取消', '已暂停', '已停止'];
    final enInfoPattern =
        RegExp(r'\b(cancelled|canceled|paused|stopped)\b');
    for (final k in zhInfoHints) {
      if (lower.contains(k)) return ToastTone.info;
    }
    if (enInfoPattern.hasMatch(lower)) return ToastTone.info;
    const zhOkHints = [
      '已复制',
      '已保存',
      '已添加',
      '已更新',
      '已开启',
      '已关闭',
      '已切换',
      '已恢复',
      '已安装',
      '已卸载',
      '已同步',
      '已放行',
      '已发送',
      '已移除',
      '已完成',
      '成功',
    ];
    for (final k in zhOkHints) {
      if (lower.contains(k)) return ToastTone.ok;
    }
    if (_enOkPattern.hasMatch(lower)) return ToastTone.ok;
    return ToastTone.info;
  }

  ({IconData icon, Color color, Color badgeBg})? _resolveLeadingIcon(
    String text,
    ToastTone tone,
  ) {
    if (_startsWithEmoji(text)) return null;
    // Floating toast pills always use a calm dark charcoal surface in both light & dark themes,
    // so bright high-contrast semantic accents remain crisp and glare-free across all 6 color presets.
    switch (tone) {
      case ToastTone.ok:
        const okColor = Color(0xFF4ADE80);
        return (
          icon: Icons.check_circle_outline_rounded,
          color: okColor,
          badgeBg: okColor.withValues(alpha: 0.16),
        );
      case ToastTone.warning:
        const warnColor = Color(0xFFFBBF24);
        return (
          icon: Icons.warning_amber_rounded,
          color: warnColor,
          badgeBg: warnColor.withValues(alpha: 0.16),
        );
      case ToastTone.error:
        const errColor = Color(0xFFFCA5A5);
        return (
          icon: Icons.error_outline_rounded,
          color: errColor,
          badgeBg: errColor.withValues(alpha: 0.16),
        );
      case ToastTone.info:
      case ToastTone.auto:
        const infoColor = Color(0xFF60A5FA);
        return (
          icon: Icons.info_outline_rounded,
          color: infoColor,
          badgeBg: infoColor.withValues(alpha: 0.16),
        );
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final isDark = theme.brightness == Brightness.dark;
    final media = MediaQuery.of(context);
    // Keep the floating toast clear of BOTH the bottom NavigationBar (66dp) AND the
    // extended FAB (56dp + 16dp margin = 138dp) on mobile widths (< 600dp).
    final bottomOffset =
        (AppBreakpoints.isMobileWidth(media.size.width) ? 146.0 : 22.0) +
            media.viewPadding.bottom;

    final bgColor = isDark ? const Color(0xFF262932) : const Color(0xFF23262E);
    final fgColor = isDark ? const Color(0xFFF1F3F7) : Colors.white;
    final borderColor = Colors.white.withValues(alpha: isDark ? 0.12 : 0.08);
    final shadowColor = Colors.black.withValues(alpha: isDark ? 0.52 : 0.24);
    final resolvedTone = widget.tone == ToastTone.auto
        ? _inferTone(widget.message)
        : widget.tone;
    final leading = _resolveLeadingIcon(widget.message, resolvedTone);

    return Positioned(
      left: 20,
      right: 20,
      bottom: bottomOffset,
      child: Center(
        child: MouseRegion(
          onEnter: (_) => _pauseDismissTimer(),
          onExit: (_) => _resumeDismissTimer(),
          child: Semantics(
            liveRegion: true,
            label: widget.message,
            child: SlideTransition(
            position: _slide,
            child: FadeTransition(
              opacity: _opacity,
              child: ScaleTransition(
                scale: _scale,
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 440),
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      color: bgColor,
                      borderRadius: BorderRadius.circular(18),
                      border: Border.all(color: borderColor, width: 1),
                      boxShadow: [
                        BoxShadow(
                          color: shadowColor,
                          blurRadius: isDark ? 24 : 20,
                          spreadRadius: 0,
                          offset: const Offset(0, 8),
                        ),
                      ],
                    ),
                    child: Material(
                      type: MaterialType.transparency,
                      borderRadius: BorderRadius.circular(18),
                      clipBehavior: Clip.antiAlias,
                      child: InkWell(
                        borderRadius: BorderRadius.circular(18),
                        onTap: _dismiss,
                        child: Padding(
                          padding: EdgeInsets.fromLTRB(
                            leading != null ? 11 : 16,
                            9.5,
                            16,
                            Platform.isWindows ? 10.5 : 9.5,
                          ),
                          child: ExcludeSemantics(
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                if (leading != null) ...[
                                  Container(
                                    width: 22,
                                    height: 22,
                                    decoration: BoxDecoration(
                                      color: leading.badgeBg,
                                      shape: BoxShape.circle,
                                    ),
                                    alignment: Alignment.center,
                                    child: Icon(
                                      leading.icon,
                                      size: 14,
                                      color: leading.color,
                                    ),
                                  ),
                                  const SizedBox(width: 9),
                                ],
                                Flexible(
                                  child: Text(
                                    widget.message,
                                    textAlign: leading == null
                                        ? TextAlign.center
                                        : TextAlign.start,
                                    maxLines: 3,
                                    overflow: TextOverflow.ellipsis,
                                    style: theme.textTheme.bodyMedium?.copyWith(
                                      fontSize: 13,
                                      color: fgColor,
                                      fontWeight: FontWeight.w500,
                                      height: 1.28,
                                      leadingDistribution:
                                          TextLeadingDistribution.even,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    ),
  );
  }
}

/// Formats byte counts compactly (`0 B`, `1.2 KB`, `4.5 MB`, `1.10 GB`).
String formatCompactBytes(int bytes) => formatBytes(bytes);
