import 'package:flutter/material.dart';
import 'package:window_manager/window_manager.dart';

import '../services/desktop_window_service.dart';
import 'md3_motion.dart';

/// Wraps any header / drag region so users can drag the frameless Windows window
/// and double-click to maximize/restore. Safe no-op in widget tests or non-Windows platforms.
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
    if (!svc.isDesktopWindowActive) {
      return child;
    }
    return GestureDetector(
      behavior: HitTestBehavior.translucent,
      onDoubleTap: enableDoubleTapMaximize ? svc.toggleMaximize : null,
      child: DragToMoveArea(child: child),
    );
  }
}

/// Clean MD3-styled Windows caption buttons (Minimize / Maximize-Restore / Close)
/// that blend seamlessly into the top bar without a separate native title bar strip.
class DesktopWindowControls extends StatelessWidget {
  const DesktopWindowControls({super.key});

  @override
  Widget build(BuildContext context) {
    final svc = DesktopWindowService.instance;
    if (!svc.isDesktopWindowActive) {
      return const SizedBox.shrink();
    }
    final cs = Theme.of(context).colorScheme;

    return ValueListenableBuilder<bool>(
      valueListenable: svc.maximizedNotifier,
      builder: (ctx, maximized, _) {
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Container(
              width: 1,
              height: 18,
              margin: const EdgeInsets.symmetric(horizontal: 6),
              color: cs.outlineVariant.withValues(alpha: 0.6),
            ),
            _CaptionButton(
              tooltip: '最小化',
              icon: Icons.remove_rounded,
              onPressed: svc.minimize,
            ),
            _CaptionButton(
              tooltip: maximized ? '还原' : '最大化',
              icon: maximized
                  ? Icons.filter_none_rounded
                  : Icons.crop_square_rounded,
              iconSize: maximized ? 14 : 15,
              onPressed: svc.toggleMaximize,
            ),
            _CaptionButton(
              tooltip: '关闭',
              icon: Icons.close_rounded,
              isClose: true,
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
    this.iconSize = 17,
  });

  final String tooltip;
  final IconData icon;
  final VoidCallback onPressed;
  final bool isClose;
  final double iconSize;

  @override
  State<_CaptionButton> createState() => _CaptionButtonState();
}

class _CaptionButtonState extends State<_CaptionButton> {
  bool _hovered = false;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final bg = _hovered
        ? (widget.isClose
            ? cs.error
            : cs.onSurface.withValues(alpha: 0.08))
        : cs.surface.withValues(alpha: 0);
    final fg = (_hovered && widget.isClose) ? cs.onError : cs.onSurfaceVariant;

    return Tooltip(
      message: widget.tooltip,
      waitDuration: const Duration(milliseconds: 500),
      child: MouseRegion(
        onEnter: (_) => setState(() => _hovered = true),
        onExit: (_) => setState(() => _hovered = false),
        child: GestureDetector(
          onTap: widget.onPressed,
          child: AnimatedContainer(
            duration: kMd3ShortDuration,
            curve: kMd3StandardCurve,
            width: 38,
            height: 32,
            margin: const EdgeInsets.symmetric(horizontal: 1),
            decoration: BoxDecoration(
              color: bg,
              borderRadius: BorderRadius.circular(8),
            ),
            child: Icon(widget.icon, size: widget.iconSize, color: fg),
          ),
        ),
      ),
    );
  }
}
