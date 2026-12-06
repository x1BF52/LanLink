import 'dart:async';

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../widgets/md3_motion.dart';

/// Compute a finite AlertDialog content width that matches `preferred` on desktop
/// while filling the comfortable mobile dialog width cleanly (zero horizontal squeezing).
double responsiveDialogWidth(BuildContext context, double preferred) {
  final screenW = MediaQuery.sizeOf(context).width;
  if (screenW < 600) {
    // Matches showMd3Dialog's 14dp horizontal insetPadding + 24dp AlertDialog contentPadding.
    final available = screenW - 76.0;
    return available.clamp(200.0, preferred);
  }
  final available = screenW - 128.0;
  return available.clamp(240.0, preferred);
}

/// Tracks the currently displayed desktop floating toast so rapid messages cleanly replace each other.
OverlayEntry? _activeToastEntry;

/// Shared UI helpers to provide a refined, compact desktop toast pill (no full-width SnackBar bar)
/// and shared byte formatting across pages.
extension LanLinkUiX on BuildContext {
  void showToast(
    String message, {
    Duration duration = const Duration(milliseconds: 2400),
  }) {
    if (!mounted) return;
    final overlay = Overlay.maybeOf(this, rootOverlay: true);
    if (overlay == null) {
      ScaffoldMessenger.of(this)
        ..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(content: Text(message)));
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
        duration: duration,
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
    required this.onDismissed,
  });

  final String message;
  final Duration duration;
  final VoidCallback onDismissed;

  @override
  State<_DesktopToastPill> createState() => _DesktopToastPillState();
}

class _DesktopToastPillState extends State<_DesktopToastPill>
    with SingleTickerProviderStateMixin {
  late final AnimationController _ctrl;
  late final Animation<double> _opacity;
  late final Animation<double> _scale;
  Timer? _autoDismissTimer;
  bool _dismissing = false;

  @override
  void initState() {
    super.initState();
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
    _scale = Tween<double>(begin: 0.95, end: 1.0).animate(curved);
    _ctrl.forward();

    _autoDismissTimer = Timer(widget.duration, _dismiss);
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

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final media = MediaQuery.of(context);
    // Keep the floating toast clear of the 66px bottom NavigationBar on compact layouts (< 620px).
    final bottomOffset =
        (media.size.width < 620 ? 84.0 : 24.0) + media.viewPadding.bottom;

    return Positioned(
      left: 24,
      right: 24,
      bottom: bottomOffset,
      child: Center(
        child: Semantics(
          liveRegion: true,
          label: widget.message,
          child: FadeTransition(
            opacity: _opacity,
            child: ScaleTransition(
              scale: _scale,
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 420),
                child: Material(
                  color: cs.inverseSurface,
                  elevation: 6,
                  shadowColor: cs.shadow.withValues(alpha: 0.35),
                  borderRadius: BorderRadius.circular(14),
                  child: InkWell(
                    borderRadius: BorderRadius.circular(14),
                    onTap: _dismiss,
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 16,
                        vertical: 10,
                      ),
                      child: ExcludeSemantics(
                        child: Text(
                          widget.message,
                          textAlign: TextAlign.center,
                          maxLines: 3,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.bodyMedium?.copyWith(
                            color: cs.onInverseSurface,
                            fontWeight: FontWeight.w500,
                            height: 1.35,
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
