import 'dart:io' show Platform;

import 'package:flutter/material.dart';

import '../theme/breakpoints.dart';

/// MD3 card with tonal surface, crisp thin outline, and subtle desktop hover feedback.
class CommonCard extends StatefulWidget {
  const CommonCard({
    super.key,
    required this.child,
    this.onTap,
    this.padding,
    this.selected = false,
    this.color,
    this.borderColor,
    this.radius = 16,
    this.enableHover = true,
  });

  final Widget child;
  final VoidCallback? onTap;
  final EdgeInsetsGeometry? padding;
  final bool selected;
  final Color? color;
  final Color? borderColor;
  final double radius;
  final bool enableHover;

  @override
  State<CommonCard> createState() => _CommonCardState();
}

class _CommonCardState extends State<CommonCard> {
  bool _hovered = false;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final isDark = theme.brightness == Brightness.dark;
    final interactive = widget.onTap != null;
    final showHover = widget.enableHover && interactive && _hovered;
    final effectivePadding = widget.padding ??
        (AppBreakpoints.isMobileWidth(MediaQuery.sizeOf(context).width)
            ? const EdgeInsets.symmetric(horizontal: 14, vertical: 14)
            : const EdgeInsets.symmetric(horizontal: 18, vertical: 16));

    final baseBg = widget.color ??
        (widget.selected
            ? cs.secondaryContainer.withValues(alpha: isDark ? 0.30 : 0.42)
            : cs.surfaceContainerLowest);
    final bg = (showHover && !widget.selected)
        ? Color.alphaBlend(
            cs.primary.withValues(alpha: isDark ? 0.055 : 0.045),
            baseBg,
          )
        : baseBg;

    final outline = widget.borderColor ??
        (widget.selected
            ? cs.primary.withValues(
                alpha: isDark
                    ? (showHover ? 0.50 : 0.34)
                    : (showHover ? 0.65 : 0.45),
              )
            : showHover
                ? cs.primary.withValues(alpha: isDark ? 0.34 : 0.42)
                : cs.outlineVariant.withValues(alpha: isDark ? 0.80 : 0.55));

    return MouseRegion(
      cursor: interactive ? SystemMouseCursors.click : MouseCursor.defer,
      onEnter: (widget.enableHover && interactive)
          ? (_) => setState(() => _hovered = true)
          : null,
      onExit: (widget.enableHover && interactive)
          ? (_) => setState(() => _hovered = false)
          : null,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 260),
        curve: Curves.easeOutCubic,
        decoration: BoxDecoration(
          color: bg,
          borderRadius: BorderRadius.circular(widget.radius),
          border: Border.all(
            color: outline,
            width: 1.0,
          ),
        ),
        child: Material(
          color: bg.withValues(alpha: 0),
          borderRadius: BorderRadius.circular(widget.radius),
          clipBehavior: Clip.antiAlias,
          child: interactive
              ? InkWell(
                  onTap: widget.onTap,
                  borderRadius: BorderRadius.circular(widget.radius),
                  child: Padding(padding: effectivePadding, child: widget.child),
                )
              : Padding(padding: effectivePadding, child: widget.child),
        ),
      ),
    );
  }
}

/// Crisp MD3 tonal pill badge with readable typography.
class TonalBadge extends StatelessWidget {
  const TonalBadge({
    super.key,
    required this.label,
    this.icon,
    this.backgroundColor,
    this.foregroundColor,
  });

  final String label;
  final IconData? icon;
  final Color? backgroundColor;
  final Color? foregroundColor;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final bg = backgroundColor ?? cs.surfaceContainerHighest;
    final fg = foregroundColor ?? cs.onSurfaceVariant;

    return Container(
      padding: EdgeInsets.fromLTRB(
        9,
        3.5,
        9,
        Platform.isWindows ? 4.5 : 3.5,
      ),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(999),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          if (icon != null) ...[
            Icon(icon, size: 13.5, color: fg),
            const SizedBox(width: 4),
          ],
          Flexible(
            child: Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.labelMedium?.copyWith(
                    color: fg,
                    fontSize: 12,
                    height: 1.15,
                    leadingDistribution: TextLeadingDistribution.even,
                    fontWeight: FontWeight.w600,
                  ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Standard card header with optional integrated subtitle so the title + description sit
/// cleanly together without a large top "forehead" gap when paired with 38–40px trailing actions.
class CardHeader extends StatelessWidget {
  const CardHeader({
    super.key,
    required this.icon,
    required this.title,
    this.subtitle,
    this.subtitleColor,
    this.subtitleWeight,
    this.trailing,
    this.iconColor,
  });

  final IconData icon;
  final String title;
  final String? subtitle;
  final Color? subtitleColor;
  final FontWeight? subtitleWeight;
  final Widget? trailing;
  final Color? iconColor;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final titleRow = Row(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.center,
      children: [
        Icon(icon, size: 20, color: iconColor ?? cs.primary),
        const SizedBox(width: 8),
        Flexible(
          child: Text(
            title,
            style: tt.titleMedium?.copyWith(
              fontSize: 16.5,
              height: 1.2,
              fontWeight: FontWeight.w700,
              color: cs.onSurface,
              leadingDistribution: TextLeadingDistribution.even,
            ),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ],
    );
    final leftBlock = (subtitle != null && subtitle!.isNotEmpty)
        ? Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              titleRow,
              const SizedBox(height: 4),
              Text(
                subtitle!,
                style: tt.bodySmall?.copyWith(
                  fontSize: 12.5,
                  height: 1.38,
                  color: subtitleColor ?? cs.onSurfaceVariant,
                  fontWeight: subtitleWeight ?? FontWeight.w400,
                ),
              ),
            ],
          )
        : titleRow;
    if (trailing == null) return leftBlock;
    if (subtitle != null && subtitle!.isNotEmpty) {
      return LayoutBuilder(
        builder: (ctx, box) {
          if (AppBreakpoints.isCompactToolbar(box.maxWidth)) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                leftBlock,
                const SizedBox(height: 10),
                trailing!,
              ],
            );
          }
          return Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(child: leftBlock),
              const SizedBox(width: 12),
              trailing!,
            ],
          );
        },
      );
    }
    return SizedBox(
      width: double.infinity,
      child: Wrap(
        spacing: 10,
        runSpacing: 8,
        alignment: WrapAlignment.spaceBetween,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          leftBlock,
          trailing!,
        ],
      ),
    );
  }
}
