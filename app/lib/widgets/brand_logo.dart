import 'package:flutter/material.dart';

import 'md3_motion.dart';

/// Original geometric vector brand logo for LanLink (Option A — Integrated Live Node):
/// A Material You rounded squircle carrying a symmetrical 4-node mirrored ⅃-mesh emblem.
/// - Disconnected / standby: bottom-right node renders as a balanced hollow standby socket
///   matching the top-left ring's outer diameter (100% symmetrical, zero missing corner).
/// - Connected: the bottom-right node smoothly powers on in-place into a glowing emerald node
///   with a subtle energy gradient along the diagonal link — zero overlapping corner sticker.
class LanLinkLogo extends StatelessWidget {
  const LanLinkLogo({
    super.key,
    required this.size,
    this.isConnected = false,
    this.ringColor,
  });

  final double size;
  final bool isConnected;

  /// Kept for backward compatibility; the status node is now integrated inside the emblem.
  final Color? ringColor;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    final activeColor =
        isDark ? const Color(0xFF34D399) : const Color(0xFF16A34A);

    return TweenAnimationBuilder<double>(
      tween: Tween<double>(end: isConnected ? 1.0 : 0.0),
      duration: kMd3MediumDuration,
      curve: Curves.easeOutCubic,
      builder: (context, t, _) {
        return SizedBox(
          width: size,
          height: size,
          child: CustomPaint(
            painter: _LanLinkLogoPainter(
              bgColor: cs.primaryContainer,
              fgColor: cs.onPrimaryContainer,
              activeColor: activeColor,
              connectedT: t,
              isDark: isDark,
            ),
          ),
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
    required this.isDark,
  });

  final Color bgColor;
  final Color fgColor;
  final Color activeColor;
  final double connectedT;
  final bool isDark;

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

    final tl = Offset(w * 0.31, h * 0.31);
    final br = Offset(w * 0.69, h * 0.69);
    final tr = Offset(w * 0.69, h * 0.31);
    final bl = Offset(w * 0.31, h * 0.69);

    // 2. Secondary translucent mirrored ⅃-mesh arms + satellite nodes
    //    (single saveLayer prevents overlapping alpha seams at junctions)
    final secAlpha = 0.36 + 0.08 * connectedT;
    canvas.saveLayer(
      rect,
      Paint()..color = Color.fromRGBO(255, 255, 255, secAlpha),
    );
    final secStroke = Paint()
      ..color = fgColor
      ..strokeWidth = w * 0.088
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    final secFill = Paint()
      ..color = fgColor
      ..style = PaintingStyle.fill;
    canvas.drawLine(br, tr, secStroke);
    canvas.drawLine(br, bl, secStroke);
    canvas.drawCircle(tr, w * 0.078, secFill);
    canvas.drawCircle(bl, w * 0.078, secFill);
    canvas.restore();

    // 3. Primary diagonal link (gently warms toward the bottom-right node when connected)
    final linkPaint = Paint()
      ..strokeWidth = w * 0.122
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    if (connectedT > 0.01) {
      final tailColor = Color.lerp(fgColor, activeColor, 0.42 * connectedT)!;
      linkPaint.shader = LinearGradient(
        begin: Alignment.topLeft,
        end: Alignment.bottomRight,
        colors: [fgColor, fgColor, tailColor],
        stops: const [0.0, 0.55, 1.0],
      ).createShader(Rect.fromPoints(tl, br));
    } else {
      linkPaint.color = fgColor;
    }
    canvas.drawLine(tl, br, linkPaint);

    // 4. Top-left primary anchor ring node
    canvas.drawCircle(tl, w * 0.136, Paint()..color = fgColor);
    canvas.drawCircle(tl, w * 0.056, Paint()..color = bgColor);

    // 5. Bottom-right integrated status node:
    //    - Standby (t=0): clean hollow socket ring matching top-left outer diameter (0.136w)
    //    - Active (t=1): smoothly powers on in-place with a calm, subtle emerald glow
    if (connectedT > 0.01) {
      final glowRadius = w * (0.138 + 0.042 * connectedT);
      canvas.drawCircle(
        br,
        glowRadius,
        Paint()..color = activeColor.withValues(alpha: 0.16 * connectedT),
      );
    }

    // Mask line terminations cleanly behind the bottom-right node
    final maskRadius = w * (0.134 + 0.012 * connectedT);
    canvas.drawCircle(br, maskRadius, Paint()..color = bgColor);

    if (connectedT < 0.99) {
      // Hollow standby socket ring (outer radius = 0.104 + 0.032 = 0.136w)
      final ringAlpha = (1.0 - connectedT) * 0.80;
      canvas.drawCircle(
        br,
        w * 0.104,
        Paint()
          ..color = fgColor.withValues(alpha: ringAlpha)
          ..strokeWidth = w * 0.064
          ..style = PaintingStyle.stroke,
      );
    }

    if (connectedT > 0.01) {
      // Powered-on calm emerald node
      final nodeColor = Color.lerp(fgColor, activeColor, connectedT)!;
      canvas.drawCircle(
        br,
        w * (0.116 + 0.014 * connectedT),
        Paint()..color = nodeColor.withValues(alpha: connectedT),
      );
      // Restrained soft inner sheen (subtle LED finish, not overly bright)
      final innerTint = isDark ? const Color(0xFFD1FAE5) : Colors.white;
      canvas.drawCircle(
        br,
        w * (0.032 * connectedT),
        Paint()..color = innerTint.withValues(alpha: 0.45 * connectedT),
      );
    }
  }

  @override
  bool shouldRepaint(covariant _LanLinkLogoPainter oldDelegate) {
    return oldDelegate.bgColor != bgColor ||
        oldDelegate.fgColor != fgColor ||
        oldDelegate.activeColor != activeColor ||
        oldDelegate.connectedT != connectedT ||
        oldDelegate.isDark != isDark;
  }
}
