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

/// FlClash 0.8.99-inspired dedicated full-width thin window caption strip:
/// separates OS window controls (drag, minimize, maximize/restore, close) cleanly above
/// both the left NavigationRail and the right content header so tab titles and sidebar icons
/// share the exact same top baseline.
class DesktopCaptionBar extends StatelessWidget {
  const DesktopCaptionBar({
    super.key,
    required this.isZh,
    this.leading,
  });

  final bool isZh;
  final Widget? leading;

  @override
  Widget build(BuildContext context) {
    final svc = DesktopWindowService.instance;
    if (!svc.isDesktopWindowActive) {
      return const SizedBox.shrink();
    }
    final cs = Theme.of(context).colorScheme;

    return Container(
      height: 36,
      decoration: BoxDecoration(
        color: cs.surfaceContainerLow,
        border: Border(
          bottom: BorderSide(
            color: cs.outlineVariant.withValues(alpha: 0.45),
          ),
        ),
      ),
      child: Row(
        children: [
          Expanded(
            child: DesktopDragArea(
              enableDoubleTapMaximize: true,
              child: Container(
                height: 36,
                padding: const EdgeInsets.only(left: 12),
                alignment: Alignment.centerLeft,
                child: leading ?? const SizedBox.shrink(),
              ),
            ),
          ),
          DesktopWindowControls(isZh: isZh, showDivider: false, compact: true),
        ],
      ),
    );
  }
}

/// Clean MD3-styled Windows caption buttons (Minimize / Maximize-Restore / Close).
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
    final cs = Theme.of(context).colorScheme;
    final activeAlpha = _pressed ? 0.14 : 0.08;
    final bg = (_hovered || _pressed)
        ? (widget.isClose
            ? (_pressed ? cs.error.withValues(alpha: 0.85) : cs.error)
            : cs.onSurface.withValues(alpha: activeAlpha))
        : cs.surface.withValues(alpha: 0);
    final fg =
        ((_hovered || _pressed) && widget.isClose) ? cs.onError : cs.onSurfaceVariant;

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
            width: widget.compact ? 44 : 38,
            height: widget.compact ? 35 : 32,
            margin: widget.compact
                ? EdgeInsets.zero
                : const EdgeInsets.symmetric(horizontal: 1),
            decoration: BoxDecoration(
              color: bg,
              borderRadius: BorderRadius.circular(widget.compact ? 0 : 10),
            ),
            child: Icon(widget.icon, size: widget.iconSize, color: fg),
          ),
        ),
      ),
    );
  }
}
