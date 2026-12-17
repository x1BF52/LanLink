import 'package:flutter/material.dart';

import '../theme/breakpoints.dart';

/// Official Material Design 3 motion curves & durations.
const Curve kMd3StandardCurve = Cubic(0.2, 0.0, 0.0, 1.0);
const Curve kMd3EmphasizedDecelerate = Cubic(0.05, 0.7, 0.1, 1.0);
const Duration kMd3ShortDuration = Duration(milliseconds: 180);
const Duration kMd3MediumDuration = Duration(milliseconds: 240);

/// Displays a Material Design 3 dialog with crisp scale (0.94 -> 1.0) + fade entrance.
/// Automatically widens dialog insets on compact mobile widths so dialogs align with page cards
/// instead of getting squeezed by Flutter's default 40dp horizontal dialog margins.
Future<T?> showMd3Dialog<T>({
  required BuildContext context,
  required WidgetBuilder builder,
  bool barrierDismissible = true,
}) {
  return showGeneralDialog<T>(
    context: context,
    barrierDismissible: barrierDismissible,
    barrierLabel: MaterialLocalizations.of(context).modalBarrierDismissLabel,
    transitionDuration: const Duration(milliseconds: 220),
    pageBuilder: (ctx, animation, secondaryAnimation) {
      final isCompact = AppBreakpoints.isMobileWidth(MediaQuery.sizeOf(ctx).width);
      final baseTheme = Theme.of(ctx);
      // Always keep the exact same Theme wrapper depth across the 600dp breakpoint so resizing
      // or rotating while a dialog is open never remounts `DialogControllerScope` and disposes
      // TextEditingControllers still referenced by the dialog builder closure.
      return Theme(
        data: baseTheme.copyWith(
          dialogTheme: baseTheme.dialogTheme.copyWith(
            insetPadding: isCompact
                ? AppBreakpoints.mobileDialogInsetPadding
                : AppBreakpoints.desktopDialogInsetPadding,
          ),
        ),
        child: builder(ctx),
      );
    },
    transitionBuilder: (ctx, animation, secondaryAnimation, child) {
      final curved = CurvedAnimation(
        parent: animation,
        curve: kMd3EmphasizedDecelerate,
        reverseCurve: Curves.easeInCubic,
      );
      return FadeTransition(
        opacity: curved,
        child: ScaleTransition(
          scale: Tween<double>(begin: 0.94, end: 1.0).animate(curved),
          child: child,
        ),
      );
    },
  );
}

/// Reusable MD3 destructive-action confirmation dialog with error-toned confirm CTA.
Future<bool> showMd3ConfirmDeleteDialog({
  required BuildContext context,
  required String title,
  required String message,
  required String confirmLabel,
  required String cancelLabel,
  IconData icon = Icons.delete_outline_rounded,
}) async {
  final cs = Theme.of(context).colorScheme;
  final confirmed = await showMd3Dialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: Icon(icon, color: cs.error),
      title: Text(title),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 380),
        child: Text(
          message,
          style: Theme.of(ctx).textTheme.bodyMedium?.copyWith(
                color: cs.onSurfaceVariant,
                height: 1.5,
              ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(cancelLabel),
        ),
        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: cs.error,
            foregroundColor: cs.onError,
          ),
          onPressed: () => Navigator.pop(ctx, true),
          child: Text(confirmLabel),
        ),
      ],
    ),
  );
  return confirmed == true;
}

/// Owns dialog-scoped [ChangeNotifier]s (e.g. [TextEditingController]s) and disposes them
/// inside [State.dispose] after the dialog route is unmounted.
class DialogControllerScope extends StatefulWidget {
  const DialogControllerScope({
    super.key,
    required this.notifiers,
    required this.child,
  });

  final List<ChangeNotifier> notifiers;
  final Widget child;

  @override
  State<DialogControllerScope> createState() => _DialogControllerScopeState();
}

class _DialogControllerScopeState extends State<DialogControllerScope> {
  @override
  void dispose() {
    for (final n in widget.notifiers) {
      n.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// Smoothly expands/collapses conditional banners or strips without abrupt layout jumps.
class Md3FadeSlideReveal extends StatelessWidget {
  const Md3FadeSlideReveal({
    super.key,
    required this.visible,
    required this.child,
  });

  final bool visible;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return AnimatedCrossFade(
      duration: kMd3MediumDuration,
      reverseDuration: kMd3ShortDuration,
      sizeCurve: kMd3EmphasizedDecelerate,
      firstCurve: kMd3StandardCurve,
      secondCurve: kMd3StandardCurve,
      crossFadeState:
          visible ? CrossFadeState.showFirst : CrossFadeState.showSecond,
      firstChild: child,
      secondChild: const SizedBox(width: double.infinity, height: 0),
    );
  }
}

/// Subtle one-shot fade + gentle vertical glide for newly mounted cards (e.g. a peer joining a room).
/// Existing keyed items do NOT re-animate on periodic snapshot updates.
class Md3EntranceItem extends StatelessWidget {
  const Md3EntranceItem({
    super.key,
    required this.child,
  });

  final Widget child;

  @override
  Widget build(BuildContext context) {
    return TweenAnimationBuilder<double>(
      tween: Tween<double>(begin: 0.0, end: 1.0),
      duration: kMd3MediumDuration,
      curve: kMd3EmphasizedDecelerate,
      builder: (ctx, t, c) {
        return Opacity(
          opacity: t,
          child: Transform.translate(
            offset: Offset(0, (1.0 - t) * 8.0),
            child: c,
          ),
        );
      },
      child: child,
    );
  }
}

/// Calm MD3 live status breathing dot (zero animation cost when `active` is false).
class Md3PulseDot extends StatefulWidget {
  const Md3PulseDot({
    super.key,
    required this.active,
    this.color,
    this.size = 9,
  });

  final bool active;
  final Color? color;
  final double size;

  @override
  State<Md3PulseDot> createState() => _Md3PulseDotState();
}

class _Md3PulseDotState extends State<Md3PulseDot>
    with SingleTickerProviderStateMixin {
  late final AnimationController _ctrl;

  @override
  void initState() {
    super.initState();
    _ctrl = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 2000),
    );
    if (widget.active) {
      _ctrl.repeat(reverse: true);
    }
  }

  @override
  void didUpdateWidget(covariant Md3PulseDot oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.active != oldWidget.active) {
      if (widget.active) {
        _ctrl.repeat(reverse: true);
      } else {
        _ctrl.stop();
        _ctrl.value = 0;
      }
    }
  }

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final baseColor = widget.color ?? Theme.of(context).colorScheme.primary;
    if (!widget.active) {
      return Container(
        width: widget.size,
        height: widget.size,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: baseColor.withValues(alpha: 0.45),
        ),
      );
    }

    return AnimatedBuilder(
      animation: _ctrl,
      builder: (ctx, _) {
        final t = Curves.easeInOut.transform(_ctrl.value);
        return SizedBox(
          width: widget.size + 8,
          height: widget.size + 8,
          child: Center(
            child: Container(
              width: widget.size + t * 6,
              height: widget.size + t * 6,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: baseColor.withValues(alpha: 0.24 * (1.0 - t * 0.65)),
              ),
              child: Center(
                child: Container(
                  width: widget.size,
                  height: widget.size,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: baseColor,
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
