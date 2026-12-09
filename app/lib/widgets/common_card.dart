import 'package:flutter/material.dart';

/// MD3 card with tonal surface, crisp thin outline, and subtle desktop hover feedback.
class CommonCard extends StatefulWidget {
  const CommonCard({
    super.key,
    required this.child,
    this.onTap,
    this.padding = const EdgeInsets.symmetric(horizontal: 18, vertical: 16),
    this.selected = false,
    this.color,
    this.borderColor,
    this.radius = 16,
    this.enableHover = true,
  });

  final Widget child;
  final VoidCallback? onTap;
  final EdgeInsetsGeometry padding;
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
    final cs = Theme.of(context).colorScheme;
    final interactive = widget.onTap != null;
    final showHover = widget.enableHover && interactive && _hovered;

    final baseBg = widget.color ??
        (widget.selected
            ? cs.secondaryContainer.withValues(alpha: 0.42)
            : cs.surfaceContainerLowest);
    final bg = (showHover && !widget.selected)
        ? Color.alphaBlend(cs.primary.withValues(alpha: 0.045), baseBg)
        : baseBg;

    final outline = widget.borderColor ??
        (widget.selected
            ? cs.primary.withValues(alpha: showHover ? 0.92 : 0.72)
            : showHover
                ? cs.primary.withValues(alpha: 0.48)
                : cs.outlineVariant.withValues(alpha: 0.55));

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
                  child: Padding(padding: widget.padding, child: widget.child),
                )
              : Padding(padding: widget.padding, child: widget.child),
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
      padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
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
              textHeightBehavior: const TextHeightBehavior(
                applyHeightToFirstAscent: false,
                applyHeightToLastDescent: false,
                leadingDistribution: TextLeadingDistribution.even,
              ),
              strutStyle: const StrutStyle(
                fontSize: 12,
                height: 1.15,
                leadingDistribution: TextLeadingDistribution.even,
                forceStrutHeight: true,
              ),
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

/// Standard card header with responsive wrapping so multi-button trailing toolbars
/// never cause RenderFlex overflow on narrow (400px) or 125%-scaled viewports.
class CardHeader extends StatelessWidget {
  const CardHeader({
    super.key,
    required this.icon,
    required this.title,
    this.trailing,
    this.iconColor,
  });

  final IconData icon;
  final String title;
  final Widget? trailing;
  final Color? iconColor;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final titleRow = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(icon, size: 21, color: iconColor ?? cs.primary),
        const SizedBox(width: 8),
        Flexible(
          child: Text(
            title,
            style: tt.titleMedium?.copyWith(
              fontSize: 17,
              fontWeight: FontWeight.w700,
              color: cs.onSurface,
            ),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ],
    );
    if (trailing == null) return titleRow;
    return SizedBox(
      width: double.infinity,
      child: Wrap(
        spacing: 10,
        runSpacing: 8,
        alignment: WrapAlignment.spaceBetween,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          titleRow,
          trailing!,
        ],
      ),
    );
  }
}
