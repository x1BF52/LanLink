import 'dart:io' show Platform;

import 'package:flutter/material.dart';

/// Curated Material Design 3 seed color presets for personal dynamic theming.
class SeedColorPreset {
  const SeedColorPreset({
    required this.hex,
    required this.nameZh,
    required this.nameEn,
    required this.color,
  });

  final String hex;
  final String nameZh;
  final String nameEn;
  final Color color;
}

const List<SeedColorPreset> kSeedColorPresets = [
  SeedColorPreset(
    hex: '#1A73E8',
    nameZh: '海洋蓝',
    nameEn: 'Ocean Blue',
    color: Color(0xFF1A73E8),
  ),
  SeedColorPreset(
    hex: '#006E5F',
    nameZh: '翡翠青',
    nameEn: 'Emerald Teal',
    color: Color(0xFF006E5F),
  ),
  SeedColorPreset(
    hex: '#6750A4',
    nameZh: '极光紫',
    nameEn: 'Violet',
    color: Color(0xFF6750A4),
  ),
  SeedColorPreset(
    hex: '#B85D00',
    nameZh: '琥珀橙',
    nameEn: 'Warm Amber',
    color: Color(0xFFB85D00),
  ),
  SeedColorPreset(
    hex: '#B3261E',
    nameZh: '绯红',
    nameEn: 'Crimson',
    color: Color(0xFFB3261E),
  ),
  SeedColorPreset(
    hex: '#386A20',
    nameZh: '森林绿',
    nameEn: 'Forest Green',
    color: Color(0xFF386A20),
  ),
];

/// Optical bottom padding lift for Windows `Microsoft YaHei UI` whose intrinsic metrics
/// sit slightly below the geometric em-box midpoint on single-line buttons and chips.
double get kWindowsCjkButtonBottomLift => Platform.isWindows ? 1.0 : 0.0;

/// Unified button padding helper so CJK & Latin labels stay optically centered both
/// horizontally and vertically across Windows (Microsoft YaHei UI), Android, and Linux.
/// - Text-only buttons (`hasIcon: false`) use strictly symmetric horizontal padding.
/// - Leading-icon buttons (`hasIcon: true`) trim 2px on the icon side for optical balance.
EdgeInsets lanLinkButtonPadding({
  double horizontal = 16,
  bool hasIcon = false,
  double vertical = 0,
}) {
  final left = hasIcon ? (horizontal - 2).clamp(8.0, horizontal) : horizontal;
  return EdgeInsets.fromLTRB(
    left,
    vertical,
    horizontal,
    vertical + kWindowsCjkButtonBottomLift,
  );
}

/// Tabular numeral feature so live latency, traffic, and timers never jitter.
const List<FontFeature> kTabularFigures = [FontFeature.tabularFigures()];

Color parseSeedColor(String hex) {
  final cleaned = hex.replaceAll('#', '').trim();
  if (cleaned.length == 6) {
    final value = int.tryParse('FF$cleaned', radix: 16);
    if (value != null) {
      return Color(value);
    }
  }
  return kSeedColorPresets.first.color;
}

ThemeMode parseThemeMode(String mode) {
  switch (mode) {
    case 'light':
      return ThemeMode.light;
    case 'dark':
      return ThemeMode.dark;
    default:
      return ThemeMode.system;
  }
}

/// Unified CJK + Latin + digits typography stack:
/// - Windows 10/11: `Microsoft YaHei UI` shares a single optical baseline across CJK/Latin/digits.
/// - Android/Linux: gracefully falls back to native Roboto + Noto Sans CJK SC + sans-serif.
const String kLanLinkFontFamily = 'Microsoft YaHei UI';
const List<String> kLanLinkFontFallback = [
  'Segoe UI',
  'Microsoft YaHei',
  'PingFang SC',
  'Roboto',
  'Noto Sans CJK SC',
  'sans-serif',
];

const String kLanLinkMonoFontFamily = 'Cascadia Mono';
const List<String> kLanLinkMonoFontFallback = [
  'Consolas',
  'Microsoft YaHei UI',
  'Microsoft YaHei',
  'monospace',
];

TextTheme _harmonizeTextTheme(TextTheme base) {
  TextStyle? tune(TextStyle? style) => style?.copyWith(
        fontFamily: kLanLinkFontFamily,
        fontFamilyFallback: kLanLinkFontFallback,
        leadingDistribution: TextLeadingDistribution.even,
      );
  return base.copyWith(
    displayLarge: tune(base.displayLarge),
    displayMedium: tune(base.displayMedium),
    displaySmall: tune(base.displaySmall),
    headlineLarge: tune(base.headlineLarge),
    headlineMedium: tune(base.headlineMedium),
    headlineSmall: tune(base.headlineSmall),
    titleLarge: tune(base.titleLarge),
    titleMedium: tune(base.titleMedium),
    titleSmall: tune(base.titleSmall),
    bodyLarge: tune(base.bodyLarge),
    bodyMedium: tune(base.bodyMedium),
    bodySmall: tune(base.bodySmall),
    labelLarge: tune(base.labelLarge),
    labelMedium: tune(base.labelMedium),
    labelSmall: tune(base.labelSmall),
  );
}

Color _softenDarkTone(Color c, {double satScale = 0.78, double? maxLightness}) {
  final hsl = HSLColor.fromColor(c);
  final nextSat = (hsl.saturation * satScale).clamp(0.0, 1.0);
  final nextLight = maxLightness != null
      ? hsl.lightness.clamp(0.0, maxLightness)
      : hsl.lightness;
  return hsl.withSaturation(nextSat).withLightness(nextLight).toColor();
}

/// Eye-comfort sRGB-calibrated dark-mode refinement:
/// Default MD3 `ColorScheme.fromSeed(brightness: dark)` generates blazing Tone-30 blood-red
/// `errorContainer` (`#93000A`), high-luminance Tone-80 pastel `primary` bricks, and overly
/// bright borders on dark canvases. Using a neutral charcoal ramp (~6% seed tint, zero
/// steel-blue cast) with whisper-subtle hairline outlines avoids glare on calibrated sRGB
/// displays across all 6 theme colors.
ColorScheme _harmonizeDarkScheme(ColorScheme raw) {
  final calmSurface =
      Color.lerp(const Color(0xFF121316), raw.surface, 0.06) ??
          const Color(0xFF121316);
  final calmPrimary = _softenDarkTone(raw.primary, satScale: 0.62, maxLightness: 0.64);
  final calmPrimaryContainer =
      _softenDarkTone(raw.primaryContainer, satScale: 0.58, maxLightness: 0.25);
  final calmSecondaryContainer =
      _softenDarkTone(raw.secondaryContainer, satScale: 0.52, maxLightness: 0.24);
  final calmTertiaryContainer =
      _softenDarkTone(raw.tertiaryContainer, satScale: 0.55, maxLightness: 0.24);
  return raw.copyWith(
    surface: calmSurface,
    surfaceContainerLowest:
        Color.lerp(const Color(0xFF0E0F12), raw.surfaceContainerLowest, 0.06),
    surfaceContainerLow:
        Color.lerp(const Color(0xFF17191D), raw.surfaceContainerLow, 0.06),
    surfaceContainer:
        Color.lerp(const Color(0xFF1D1F25), raw.surfaceContainer, 0.06),
    surfaceContainerHigh:
        Color.lerp(const Color(0xFF24272F), raw.surfaceContainerHigh, 0.06),
    surfaceContainerHighest:
        Color.lerp(const Color(0xFF2C2F38), raw.surfaceContainerHighest, 0.06),
    onSurface: const Color(0xFFD8DBE2),
    onSurfaceVariant: const Color(0xFF9399A6),
    primary: calmPrimary,
    onPrimary: const Color(0xFF0E131B),
    primaryContainer: calmPrimaryContainer,
    onPrimaryContainer:
        Color.lerp(raw.onPrimaryContainer, const Color(0xFFE0E5EE), 0.38),
    secondaryContainer: calmSecondaryContainer,
    onSecondaryContainer:
        Color.lerp(raw.onSecondaryContainer, const Color(0xFFD9DEE8), 0.38),
    tertiaryContainer: calmTertiaryContainer,
    onTertiaryContainer:
        Color.lerp(raw.onTertiaryContainer, const Color(0xFFDDE1EA), 0.38),
    error: const Color(0xFFD6807A),
    onError: const Color(0xFF2B1012),
    errorContainer: const Color(0xFF351D20),
    onErrorContainer: const Color(0xFFECC0BC),
    outline: const Color(0xFF3A3E49),
    outlineVariant: const Color(0xFF262931),
  );
}

/// LanLink Material Design 3 theme.
ThemeData buildLanLinkTheme({
  required Color seedColor,
  required Brightness brightness,
}) {
  final rawScheme = ColorScheme.fromSeed(
    seedColor: seedColor,
    brightness: brightness,
  );
  final isDark = brightness == Brightness.dark;
  final cjkLift = kWindowsCjkButtonBottomLift;
  final colorScheme = isDark ? _harmonizeDarkScheme(rawScheme) : rawScheme;
  final chipFgColor = WidgetStateColor.resolveWith((states) {
    if (states.contains(WidgetState.disabled)) {
      return colorScheme.onSurface.withValues(alpha: 0.38);
    }
    if (states.contains(WidgetState.selected)) {
      return colorScheme.onPrimaryContainer;
    }
    return colorScheme.onSurface;
  });
  final baseTheme = ThemeData(
    useMaterial3: true,
    colorScheme: colorScheme,
    fontFamily: kLanLinkFontFamily,
    fontFamilyFallback: kLanLinkFontFallback,
  );

  return baseTheme.copyWith(
    textTheme: _harmonizeTextTheme(baseTheme.textTheme),
    scaffoldBackgroundColor: colorScheme.surface,
    appBarTheme: AppBarTheme(
      centerTitle: false,
      scrolledUnderElevation: 0,
      elevation: 0,
      surfaceTintColor: colorScheme.surface.withValues(alpha: 0),
      toolbarHeight: 56,
      backgroundColor: colorScheme.surface,
      foregroundColor: colorScheme.onSurface,
      titleTextStyle: TextStyle(
        fontFamily: kLanLinkFontFamily,
        fontFamilyFallback: kLanLinkFontFallback,
        fontSize: 19,
        fontWeight: FontWeight.w600,
        color: colorScheme.onSurface,
        letterSpacing: -0.2,
      ),
    ),
    cardTheme: CardThemeData(
      elevation: 0,
      color: isDark
          ? colorScheme.surfaceContainerLow
          : colorScheme.surfaceContainerLowest,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(16),
        side: BorderSide(
          color: colorScheme.outlineVariant.withValues(
            alpha: isDark ? 0.78 : 0.55,
          ),
        ),
      ),
      margin: EdgeInsets.zero,
    ),
    listTileTheme: ListTileThemeData(
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
      ),
    ),
    // Optical CJK centering (strictly symmetric horizontal padding for plain buttons + uniform Windows baseline lift).
    filledButtonTheme: FilledButtonThemeData(
      style: ButtonStyle(
        alignment: Alignment.center,
        padding: WidgetStateProperty.all(
          EdgeInsets.fromLTRB(16, 0, 16, cjkLift),
        ),
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w600,
            height: 1.2,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: ButtonStyle(
        alignment: Alignment.center,
        side: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.disabled)) {
            return BorderSide(
              color: colorScheme.onSurface.withValues(alpha: 0.12),
              width: 1,
            );
          }
          return BorderSide(
            color: isDark
                ? colorScheme.outline.withValues(alpha: 0.75)
                : colorScheme.outline.withValues(alpha: 0.55),
            width: 1,
          );
        }),
        padding: WidgetStateProperty.all(
          EdgeInsets.fromLTRB(16, 0, 16, cjkLift),
        ),
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w600,
            height: 1.2,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: ButtonStyle(
        alignment: Alignment.center,
        padding: WidgetStateProperty.all(
          EdgeInsets.fromLTRB(12, 0, 12, cjkLift),
        ),
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w600,
            height: 1.2,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    // Unified 38px height, 10px rounded corners, calm hairline borders, and optically centered CJK text.
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: ButtonStyle(
        visualDensity: VisualDensity.standard,
        minimumSize: WidgetStateProperty.all(const Size(0, 38)),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        alignment: Alignment.center,
        backgroundColor: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.disabled)) {
            return colorScheme.onSurface.withValues(alpha: 0.06);
          }
          if (states.contains(WidgetState.selected)) {
            return colorScheme.primaryContainer;
          }
          return isDark
              ? colorScheme.surfaceContainerLow
              : colorScheme.surfaceContainerLowest;
        }),
        foregroundColor: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.disabled)) {
            return colorScheme.onSurface.withValues(alpha: 0.38);
          }
          if (states.contains(WidgetState.selected)) {
            return colorScheme.onPrimaryContainer;
          }
          return colorScheme.onSurfaceVariant;
        }),
        side: WidgetStateProperty.resolveWith((states) {
          return BorderSide(
            color: colorScheme.outlineVariant.withValues(
              alpha: isDark ? 0.80 : 0.72,
            ),
            width: 1,
          );
        }),
        shape: WidgetStateProperty.all(
          RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
        ),
        padding: WidgetStateProperty.all(
          EdgeInsets.fromLTRB(14, 0, 14, cjkLift),
        ),
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w500,
            height: 1.2,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    // IMPORTANT: Flutter's RawChip does NOT call `WidgetStateTextStyle.resolve()`, only
    // `WidgetStateProperty.resolveAs<Color?>(effectiveLabelStyle.color, states)`.
    // Using a concrete TextStyle with a `WidgetStateColor` guarantees crisp, non-white
    // typography on ChoiceChip / FilterChip / ActionChip / InputChip in both Light & Dark mode.
    chipTheme: ChipThemeData(
      color: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.disabled)) {
          return colorScheme.onSurface.withValues(alpha: 0.08);
        }
        if (states.contains(WidgetState.selected)) {
          return colorScheme.primaryContainer;
        }
        return isDark
            ? colorScheme.surfaceContainer
            : colorScheme.surfaceContainerLow;
      }),
      side: WidgetStateBorderSide.resolveWith((states) {
        if (states.contains(WidgetState.disabled)) {
          return BorderSide(
            color: colorScheme.outlineVariant.withValues(alpha: 0.45),
          );
        }
        if (states.contains(WidgetState.selected)) {
          return BorderSide(
            color: colorScheme.primary.withValues(alpha: isDark ? 0.30 : 0.32),
          );
        }
        return BorderSide(
          color: colorScheme.outlineVariant.withValues(
            alpha: isDark ? 0.85 : 0.65,
          ),
        );
      }),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(9)),
      labelPadding: EdgeInsets.only(bottom: cjkLift > 0 ? 1.0 : 0.0),
      checkmarkColor: colorScheme.onPrimaryContainer,
      deleteIconColor: colorScheme.onSurfaceVariant,
      iconTheme: IconThemeData(
        size: 16,
        color: colorScheme.onSurfaceVariant,
      ),
      labelStyle: TextStyle(
        fontFamily: kLanLinkFontFamily,
        fontFamilyFallback: kLanLinkFontFallback,
        fontSize: 12.5,
        fontWeight: FontWeight.w500,
        height: 1.15,
        leadingDistribution: TextLeadingDistribution.even,
        color: chipFgColor,
      ),
      secondaryLabelStyle: TextStyle(
        fontFamily: kLanLinkFontFamily,
        fontFamilyFallback: kLanLinkFontFallback,
        fontSize: 12.5,
        fontWeight: FontWeight.w600,
        height: 1.15,
        leadingDistribution: TextLeadingDistribution.even,
        color: colorScheme.onPrimaryContainer,
      ),
    ),
    // Tame M3's oversized hover halo & soften dark-mode selected Switch glare.
    switchTheme: SwitchThemeData(
      splashRadius: 15,
      thumbColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.disabled)) {
          return colorScheme.onSurface.withValues(alpha: 0.32);
        }
        if (states.contains(WidgetState.selected)) {
          return isDark ? const Color(0xFFEDF2FA) : colorScheme.onPrimary;
        }
        return isDark ? const Color(0xFF9BA4B5) : colorScheme.outline;
      }),
      trackColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.disabled)) {
          return colorScheme.onSurface.withValues(alpha: 0.12);
        }
        if (states.contains(WidgetState.selected)) {
          return isDark
              ? colorScheme.primary.withValues(alpha: 0.78)
              : colorScheme.primary;
        }
        return isDark
            ? colorScheme.surfaceContainerHigh
            : colorScheme.surfaceContainerHighest;
      }),
      trackOutlineColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.selected)) {
          return Colors.transparent;
        }
        return colorScheme.outlineVariant.withValues(
          alpha: isDark ? 0.75 : 0.85,
        );
      }),
      overlayColor: WidgetStateProperty.resolveWith((states) {
        final base = states.contains(WidgetState.selected)
            ? colorScheme.primary
            : colorScheme.onSurface;
        if (states.contains(WidgetState.pressed)) {
          return base.withValues(alpha: 0.12);
        }
        if (states.contains(WidgetState.hovered)) {
          return base.withValues(alpha: 0.08);
        }
        if (states.contains(WidgetState.focused)) {
          return base.withValues(alpha: 0.10);
        }
        return Colors.transparent;
      }),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: colorScheme.surfaceContainerLow,
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(color: colorScheme.outlineVariant),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(
          color: colorScheme.outlineVariant.withValues(alpha: 0.7),
        ),
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(color: colorScheme.primary, width: 1.8),
      ),
      contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 14),
      prefixIconConstraints: const BoxConstraints(minWidth: 44, minHeight: 44),
      suffixIconConstraints: const BoxConstraints(minWidth: 44, minHeight: 44),
      labelStyle: const TextStyle(
        leadingDistribution: TextLeadingDistribution.even,
      ),
      hintStyle: const TextStyle(
        leadingDistribution: TextLeadingDistribution.even,
      ),
      floatingLabelStyle: const TextStyle(
        leadingDistribution: TextLeadingDistribution.even,
      ),
    ),
    navigationRailTheme: NavigationRailThemeData(
      backgroundColor: colorScheme.surfaceContainerLow,
      indicatorColor: colorScheme.secondaryContainer,
      minWidth: 74,
      selectedIconTheme: IconThemeData(
        color: colorScheme.onSecondaryContainer,
        size: 22,
      ),
      unselectedIconTheme: IconThemeData(
        color: colorScheme.onSurfaceVariant,
        size: 22,
      ),
      selectedLabelTextStyle: TextStyle(
        fontFamily: kLanLinkFontFamily,
        fontFamilyFallback: kLanLinkFontFallback,
        fontSize: 12,
        color: colorScheme.onSurface,
        fontWeight: FontWeight.w600,
      ),
      unselectedLabelTextStyle: TextStyle(
        fontFamily: kLanLinkFontFamily,
        fontFamilyFallback: kLanLinkFontFallback,
        fontSize: 12,
        color: colorScheme.onSurfaceVariant,
        fontWeight: FontWeight.w500,
      ),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: colorScheme.surfaceContainer,
      indicatorColor: colorScheme.secondaryContainer,
      height: 66,
    ),
    floatingActionButtonTheme: FloatingActionButtonThemeData(
      elevation: 2,
      highlightElevation: 4,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(18)),
    ),
    dividerTheme: DividerThemeData(
      color: colorScheme.outlineVariant.withValues(alpha: 0.45),
      thickness: 1,
      space: 1,
    ),
    scrollbarTheme: ScrollbarThemeData(
      thumbVisibility: const WidgetStatePropertyAll(false),
      trackVisibility: const WidgetStatePropertyAll(false),
      interactive: true,
      radius: const Radius.circular(999),
      crossAxisMargin: 3,
      mainAxisMargin: 6,
      thickness: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.hovered) ||
            states.contains(WidgetState.dragged)) {
          return 6.0;
        }
        return 4.0;
      }),
      thumbColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.dragged)) {
          return colorScheme.onSurfaceVariant.withValues(alpha: 0.56);
        }
        if (states.contains(WidgetState.hovered)) {
          return colorScheme.onSurfaceVariant.withValues(alpha: 0.42);
        }
        return colorScheme.onSurfaceVariant.withValues(alpha: 0.24);
      }),
    ),
    snackBarTheme: SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: colorScheme.surfaceContainerHigh,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
      actionsPadding: const EdgeInsets.fromLTRB(24, 8, 24, 20),
    ),
  );
}
