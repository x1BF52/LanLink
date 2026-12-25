import 'package:flutter/material.dart';
import 'package:window_manager/window_manager.dart';

import '../services/desktop_window_service.dart';
import 'md3_motion.dart';

/// Wraps any header / drag region so users can drag the frameless desktop window
/// and double-click to maximize/restore. Safe no-op without custom frameless chrome.
class DesktopDragArea extends StatelessWidget {
  const DesktopDragArea({
    super.key,
    required this.child,
    this.enableDoubleTapMaximize = true,
  });

  final Widget child;
  final bool enableDoubleTapMaximize;

  @override
  Widget build(BuildContext context) {
    final svc = DesktopWindowService.instance;
    if (!svc.isCustomFramelessActive) {
      return child;
    }
    return GestureDetector(
      behavior: HitTestBehavior.translucent,
      onDoubleTap: enableDoubleTapMaximize ? svc.toggleMaximize : null,
      child: DragToMoveArea(child: child),
    );
  }
}

/// Clean MD3-styled desktop caption buttons (Minimize / Maximize-Restore / Close).
class DesktopWindowControls extends StatelessWidget {
  const DesktopWindowControls({
    super.key,
    this.isZh = true,
    this.showDivider = true,
    this.compact = false,
  });

  final bool isZh;
  final bool showDivider;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final svc = DesktopWindowService.instance;
    if (!svc.isCustomFramelessActive) {
      return const SizedBox.shrink();
    }
    final cs = Theme.of(context).colorScheme;

    return ValueListenableBuilder<bool>(
      valueListenable: svc.maximizedNotifier,
      builder: (ctx, maximized, _) {
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (showDivider)
              Container(
                width: 1,
                height: 18,
                margin: const EdgeInsets.symmetric(horizontal: 6),
                color: cs.outlineVariant.withValues(alpha: 0.6),
              ),
            _CaptionButton(
              tooltip: isZh ? '最小化' : 'Minimize',
              icon: Icons.remove_rounded,
              compact: compact,
              onPressed: svc.minimize,
            ),
            _CaptionButton(
              tooltip: maximized
                  ? (isZh ? '还原' : 'Restore')
                  : (isZh ? '最大化' : 'Maximize'),
              icon: maximized
                  ? Icons.fullscreen_exit_rounded
                  : Icons.crop_square_rounded,
              iconSize: maximized ? 15 : 14,
              compact: compact,
              onPressed: svc.toggleMaximize,
            ),
            _CaptionButton(
              tooltip: isZh ? '关闭' : 'Close',
              icon: Icons.close_rounded,
              isClose: true,
              compact: compact,
              onPressed: svc.triggerClose,
            ),
          ],
        );
      },
    );
  }
}

class _CaptionButton extends StatefulWidget {
  const _CaptionButton({
    required this.tooltip,
    required this.icon,
    required this.onPressed,
    this.isClose = false,
    this.compact = false,
    this.iconSize = 16,
  });

  final String tooltip;
  final IconData icon;
  final VoidCallback onPressed;
  final bool isClose;
  final bool compact;
  final double iconSize;

  @override
  State<_CaptionButton> createState() => _CaptionButtonState();
}

class _CaptionButtonState extends State<_CaptionButton> {
  bool _hovered = false;
  bool _pressed = false;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    final activeAlpha = _pressed ? 0.14 : 0.08;
    final closeBg = isDark ? cs.errorContainer : cs.error;
    final closeFg = isDark ? cs.onErrorContainer : cs.onError;
    final bg = (_hovered || _pressed)
        ? (widget.isClose
            ? (_pressed ? closeBg.withValues(alpha: 0.85) : closeBg)
            : cs.onSurface.withValues(alpha: activeAlpha))
        : cs.surface.withValues(alpha: 0);
    final fg = ((_hovered || _pressed) && widget.isClose)
        ? closeFg
        : cs.onSurfaceVariant;

    return Tooltip(
      message: widget.tooltip,
      waitDuration: const Duration(milliseconds: 500),
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hovered = true),
        onExit: (_) => setState(() {
          _hovered = false;
          _pressed = false;
        }),
        child: GestureDetector(
          onTapDown: (_) => setState(() => _pressed = true),
          onTapUp: (_) => setState(() => _pressed = false),
          onTapCancel: () => setState(() => _pressed = false),
          onTap: widget.onPressed,
          child: AnimatedContainer(
            duration: kMd3ShortDuration,
            curve: kMd3StandardCurve,
            width: widget.compact ? 44 : 34,
            height: widget.compact ? 35 : 32,
            margin: widget.compact
                ? EdgeInsets.zero
                : const EdgeInsets.symmetric(horizontal: 1.5),
            decoration: BoxDecoration(
              color: bg,
              borderRadius: BorderRadius.circular(widget.compact ? 0 : 8),
            ),
            child: Icon(widget.icon, size: widget.iconSize, color: fg),
          ),
        ),
      ),
    );
  }
}
