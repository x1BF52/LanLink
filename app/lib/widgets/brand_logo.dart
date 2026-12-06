import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'md3_motion.dart';

/// Original geometric vector brand logo for LanLink:
/// A Material You rounded squircle carrying a 4-node mirrored ⅃-mesh emblem
/// (hollow top-left anchor ring + solid bottom-right status node).
/// - Standby: bottom-right node renders as a solid theme-colored anchor dot.
/// - Connected: bottom-right node smoothly turns pure emerald green (flush, no white ring)
///   and emits a smooth, organic outward radar ripple wave every ~2.0s.
class LanLinkLogo extends StatefulWidget {
  const LanLinkLogo({
    super.key,
    required this.size,
    this.isConnected = false,
    this.ringColor,
  });

  final double size;
  final bool isConnected;

  /// Kept for backward compatibility; the status node is integrated inside the emblem.
  final Color? ringColor;

  @override
  State<LanLinkLogo> createState() => _LanLinkLogoState();
}

class _LanLinkLogoState extends State<LanLinkLogo>
    with SingleTickerProviderStateMixin {
  late final AnimationController _rippleCtrl;

  @override
  void initState() {
    super.initState();
    _rippleCtrl = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 2000),
    );
    if (widget.isConnected) {
      _rippleCtrl.repeat();
    }
  }

  @override
  void didUpdateWidget(covariant LanLinkLogo oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.isConnected != oldWidget.isConnected) {
      if (widget.isConnected) {
        _rippleCtrl.forward(from: 0.0).whenComplete(() {
          if (mounted && widget.isConnected) {
            _rippleCtrl.repeat();
          }
        });
      } else {
        _rippleCtrl.stop();
        _rippleCtrl.value = 0.0;
      }
    }
  }

  @override
  void dispose() {
    _rippleCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    final disableAnims = MediaQuery.disableAnimationsOf(context);
    final activeColor =
        isDark ? const Color(0xFF22C55E) : const Color(0xFF16A34A);

    return TweenAnimationBuilder<double>(
      tween: Tween<double>(end: widget.isConnected ? 1.0 : 0.0),
      duration: kMd3MediumDuration,
      curve: Curves.easeOutCubic,
      builder: (context, connectedT, _) {
        return AnimatedBuilder(
          animation: _rippleCtrl,
          builder: (context, _) {
            return SizedBox(
              width: widget.size,
              height: widget.size,
              child: CustomPaint(
                painter: _LanLinkLogoPainter(
                  bgColor: cs.primaryContainer,
                  fgColor: cs.onPrimaryContainer,
                  activeColor: activeColor,
                  connectedT: connectedT,
                  ripplePhase: disableAnims ? 1.0 : _rippleCtrl.value,
                ),
              ),
            );
          },
        );
      },
    );
  }
}

class _LanLinkLogoPainter extends CustomPainter {
  const _LanLinkLogoPainter({
    required this.bgColor,
    required this.fgColor,
    required this.activeColor,
    required this.connectedT,
    required this.ripplePhase,
  });

  final Color bgColor;
  final Color fgColor;
  final Color activeColor;
  final double connectedT;
  final double ripplePhase;

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width;
    final h = size.height;
    final rect = Offset.zero & size;

    // 1. Crisp tonal rounded squircle base
    final rrect = RRect.fromRectAndRadius(
      rect,
      Radius.circular(w * 0.28),
    );
    canvas.drawRRect(rrect, Paint()..color = bgColor);

    // Unified v2 coordinates (normalized from 256px canonical mark: 78..176)
    // Clean breathing room between diagonal link & translucent arms so both enter
    // the exact 12:00 and 9:00 centerlines of the bottom-right node.
    final tl = Offset(w * 0.305, h * 0.305);
    final br = Offset(w * 0.688, h * 0.688);
    final tr = Offset(w * 0.688, h * 0.305);
    final bl = Offset(w * 0.305, h * 0.688);

    // 2. Secondary translucent mirrored ⅃-mesh arms + satellite nodes
    canvas.saveLayer(
      rect,
      Paint()..color = const Color.fromRGBO(255, 255, 255, 0.38),
    );
    final secStroke = Paint()
      ..color = fgColor
      ..strokeWidth = w * 0.068
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    final secFill = Paint()
      ..color = fgColor
      ..style = PaintingStyle.fill;
    canvas.drawLine(br, tr, secStroke);
    canvas.drawLine(br, bl, secStroke);
    canvas.drawCircle(tr, w * 0.070, secFill);
    canvas.drawCircle(bl, w * 0.070, secFill);
    canvas.restore();

    // 3. Primary diagonal link
    final linkPaint = Paint()
      ..color = fgColor
      ..strokeWidth = w * 0.098
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    canvas.drawLine(tl, br, linkPaint);

    // 4. Top-left hollow anchor ring node
    canvas.drawCircle(tl, w * 0.124, Paint()..color = fgColor);
    canvas.drawCircle(tl, w * 0.052, Paint()..color = bgColor);

    // 5. Smooth organic radar ripple wave (72% silky ease-out expansion + 28% calm breath)
    //    Reaches max radius 0.285w (0.688 + 0.285 = 0.973 < 1.0) so it dissolves naturally
    //    inside the squircle without slamming into a harsh clip border.
    if (connectedT > 0.05 && ripplePhase < 0.72) {
      final rawU = (ripplePhase / 0.72).clamp(0.0, 1.0);
      final u = Curves.easeOutQuart.transform(rawU);
      // Smooth sine-in + soft exponential-out envelope for liquid-smooth radar pulse
      final envelope = math.sin(math.min(rawU * 3.5, 1.0) * math.pi * 0.5) *
          math.pow(1.0 - rawU, 1.65).toDouble();
      final coreAlpha = 0.52 * connectedT * envelope;
      final haloAlpha = 0.26 * connectedT * envelope;
      if (coreAlpha > 0.008) {
        canvas.save();
        canvas.clipRRect(rrect);
        final rippleRadius = w * (0.124 + 0.168 * u);
        // Soft feathered glow halo behind the wave
        canvas.drawCircle(
          br,
          rippleRadius,
          Paint()
            ..color = activeColor.withValues(alpha: haloAlpha)
            ..style = PaintingStyle.stroke
            ..strokeWidth = w * (0.052 - 0.020 * u)
            ..maskFilter = MaskFilter.blur(BlurStyle.normal, w * 0.026),
        );
        // Thin silky inner wave crest
        canvas.drawCircle(
          br,
          rippleRadius,
          Paint()
            ..color = activeColor.withValues(alpha: coreAlpha)
            ..style = PaintingStyle.stroke
            ..strokeWidth = w * (0.032 - 0.018 * u),
        );
        canvas.restore();
      }
    }

    // 6. Bottom-right solid status node (flush on the diagonal — zero white cutout ring!):
    //    - Standby (t=0): solid theme anchor dot matching top-left outer diameter
    //    - Connected (t=1): pure crisp solid emerald green circle
    final nodeColor = Color.lerp(fgColor, activeColor, connectedT)!;
    canvas.drawCircle(
      br,
      w * 0.124,
      Paint()..color = nodeColor,
    );
  }

  @override
  bool shouldRepaint(covariant _LanLinkLogoPainter oldDelegate) {
    return oldDelegate.bgColor != bgColor ||
        oldDelegate.fgColor != fgColor ||
        oldDelegate.activeColor != activeColor ||
        oldDelegate.connectedT != connectedT ||
        oldDelegate.ripplePhase != ripplePhase;
  }
}
