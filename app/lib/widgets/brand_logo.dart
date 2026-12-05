import 'package:flutter/material.dart';

/// Original geometric vector brand logo for LanLink:
/// A Material You rounded squircle carrying a diagonal dual-node mesh emblem (subtle "L" + link),
/// automatically adapting to all 6 seed color themes at any resolution with zero SVG package overhead.
class LanLinkLogo extends StatelessWidget {
  const LanLinkLogo({
    super.key,
    required this.size,
    this.isConnected = false,
    this.ringColor,
  });

  final double size;
  final bool isConnected;
  final Color? ringColor;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    final dotSize = size >= 32 ? 8.0 : 6.5;
    final dotColor =
        isDark ? const Color(0xFF4ADE80) : const Color(0xFF16A34A);

    return Stack(
      clipBehavior: Clip.none,
      children: [
        SizedBox(
          width: size,
          height: size,
          child: CustomPaint(
            painter: _LanLinkLogoPainter(
              bgColor: cs.primaryContainer,
              fgColor: cs.onPrimaryContainer,
            ),
          ),
        ),
        if (isConnected)
          Positioned(
            right: -1,
            bottom: -1,
            child: Container(
              width: dotSize + 3,
              height: dotSize + 3,
              decoration: BoxDecoration(
                color: ringColor ?? cs.surfaceContainerLow,
                shape: BoxShape.circle,
              ),
              child: Center(
                child: Container(
                  width: dotSize,
                  height: dotSize,
                  decoration: BoxDecoration(
                    color: dotColor,
                    shape: BoxShape.circle,
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

class _LanLinkLogoPainter extends CustomPainter {
  const _LanLinkLogoPainter({
    required this.bgColor,
    required this.fgColor,
  });

  final Color bgColor;
  final Color fgColor;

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

    final n1 = Offset(w * 0.69, h * 0.69);
    final n2 = Offset(w * 0.31, h * 0.31);
    final satTop = Offset(w * 0.69, h * 0.31);
    final satLeft = Offset(w * 0.31, h * 0.69);

    // 2. Secondary translucent mirrored ⅃-mesh arms + satellite nodes (single saveLayer avoids overlap seam)
    canvas.saveLayer(
      rect,
      Paint()..color = const Color.fromRGBO(255, 255, 255, 0.38),
    );
    final secStroke = Paint()
      ..color = fgColor
      ..strokeWidth = w * 0.088
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    final secFill = Paint()
      ..color = fgColor
      ..style = PaintingStyle.fill;
    canvas.drawLine(n1, satTop, secStroke);
    canvas.drawLine(n1, satLeft, secStroke);
    canvas.drawCircle(satTop, w * 0.078, secFill);
    canvas.drawCircle(satLeft, w * 0.078, secFill);
    canvas.restore();

    // 3. Primary diagonal link + two bold ring nodes
    final linkPaint = Paint()
      ..color = fgColor
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    final nodeFill = Paint()
      ..color = fgColor
      ..style = PaintingStyle.fill;
    canvas.drawLine(n1, n2, linkPaint);
    canvas.drawCircle(n1, w * 0.138, nodeFill);
    canvas.drawCircle(n2, w * 0.138, nodeFill);

    // 4. Clean inner ring cutouts tinted with container background
    final holePaint = Paint()
      ..color = bgColor
      ..style = PaintingStyle.fill;
    canvas.drawCircle(n1, w * 0.058, holePaint);
    canvas.drawCircle(n2, w * 0.058, holePaint);
  }

  @override
  bool shouldRepaint(covariant _LanLinkLogoPainter oldDelegate) {
    return oldDelegate.bgColor != bgColor || oldDelegate.fgColor != fgColor;
  }
}
