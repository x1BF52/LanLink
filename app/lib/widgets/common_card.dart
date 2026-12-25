import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import 'md3_motion.dart';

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
        duration: kMd3ShortDuration,
        curve: kMd3EmphasizedDecelerate,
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
        3.5 + kWindowsCjkButtonBottomLift,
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

/// Standard card header with optional integrated subtitle and trailing actions.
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

/// Unified, restrained copyable IP chip (v0.9.3 tactile craft):
/// Calm `surfaceContainerLowest` surface with crisp primary hairline outline at rest,
/// flashing to `primaryContainer` with an animated checkmark on tap.
class CopyIpChip extends StatefulWidget {
  const CopyIpChip({
    super.key,
    required this.value,
    this.label,
    this.tooltip,
    this.compact = false,
    this.onCopied,
  });

  final String value;
  final String? label;
  final String? tooltip;
  final bool compact;
  final VoidCallback? onCopied;

  @override
  State<CopyIpChip> createState() => _CopyIpChipState();
}

class _CopyIpChipState extends State<CopyIpChip> {
  bool _copied = false;
  Timer? _resetTimer;

  @override
  void dispose() {
    _resetTimer?.cancel();
    super.dispose();
  }

  Future<void> _handleTap() async {
    await Clipboard.setData(ClipboardData(text: widget.value));
    if (!mounted) return;
    widget.onCopied?.call();
    _resetTimer?.cancel();
    setState(() => _copied = true);
    _resetTimer = Timer(const Duration(milliseconds: 1400), () {
      if (mounted) {
        setState(() => _copied = false);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final radius = widget.compact ? 999.0 : 10.0;
    final hasLabel = widget.label != null && widget.label!.isNotEmpty;

    final chip = Material(
      color: _copied
          ? cs.primaryContainer.withValues(alpha: isDark ? 0.55 : 0.72)
          : cs.surfaceContainerLowest,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(radius),
        side: BorderSide(
          color: _copied
              ? cs.primary.withValues(alpha: isDark ? 0.55 : 0.72)
              : cs.primary.withValues(alpha: isDark ? 0.30 : 0.42),
        ),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: _handleTap,
        child: Padding(
          padding: widget.compact
              ? EdgeInsets.fromLTRB(
                  10,
                  4,
                  9,
                  4 + kWindowsCjkButtonBottomLift,
                )
              : EdgeInsets.fromLTRB(
                  11,
                  6.5,
                  10,
                  6.5 + kWindowsCjkButtonBottomLift,
                ),
          child: FittedBox(
            fit: BoxFit.scaleDown,
            alignment: Alignment.centerLeft,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (hasLabel) ...[
                  Text(
                    '${widget.label} ',
                    style: tt.labelSmall?.copyWith(
                      color: cs.onSurfaceVariant,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ],
                Text(
                  widget.value,
                  maxLines: 1,
                  softWrap: false,
                  style: (widget.compact ? tt.labelMedium : tt.titleSmall)
                      ?.copyWith(
                    fontSize: widget.compact ? 13 : 14,
                    height: 1.15,
                    color: cs.primary,
                    fontWeight: FontWeight.w700,
                    fontFeatures: kTabularFigures,
                  ),
                ),
                SizedBox(width: widget.compact ? 5 : 6),
                AnimatedSwitcher(
                  duration: kMd3ShortDuration,
                  transitionBuilder: (child, anim) => ScaleTransition(
                    scale: anim,
                    child: FadeTransition(opacity: anim, child: child),
                  ),
                  child: Icon(
                    _copied ? Icons.check_rounded : Icons.copy_rounded,
                    key: ValueKey(_copied),
                    size: widget.compact ? 13.5 : 15,
                    color: cs.primary,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );

    if (widget.tooltip != null && widget.tooltip!.isNotEmpty) {
      return Tooltip(message: widget.tooltip!, child: chip);
    }
    return chip;
  }
}
