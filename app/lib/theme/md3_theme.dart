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
    nameZh: '经典蓝',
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
    nameEn: 'Material Violet',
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
    nameZh: '绯红岩',
    nameEn: 'Crimson',
    color: Color(0xFFB3261E),
  ),
  SeedColorPreset(
    hex: '#386A20',
    nameZh: '森系绿',
    nameEn: 'Forest Green',
    color: Color(0xFF386A20),
  ),
];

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

/// Eye-comfort dark-mode refinement:
/// Default MD3 `ColorScheme.fromSeed(brightness: dark)` generates blazing Tone-30 blood-red
/// `errorContainer` (`#93000A`) and high-luminance Tone-80 pastel `primary` blocks that feel
/// harsh on dark canvases. Softening chroma & lifting deep surfaces makes dark mode calm and refined.
ColorScheme _harmonizeDarkScheme(ColorScheme raw) {
  final calmSurface = Color.lerp(raw.surface, const Color(0xFF1A1D24), 0.35)!;
  final calmPrimary = _softenDarkTone(raw.primary, satScale: 0.78, maxLightness: 0.70);
  final calmPrimaryContainer =
      _softenDarkTone(raw.primaryContainer, satScale: 0.72, maxLightness: 0.30);
  final calmSecondaryContainer =
      _softenDarkTone(raw.secondaryContainer, satScale: 0.70, maxLightness: 0.28);
  final calmTertiaryContainer =
      _softenDarkTone(raw.tertiaryContainer, satScale: 0.70, maxLightness: 0.28);
  return raw.copyWith(
    surface: calmSurface,
    surfaceContainerLowest: Color.lerp(calmSurface, const Color(0xFF1E222B), 0.55),
    surfaceContainerLow: Color.lerp(calmSurface, const Color(0xFF21252F), 0.65),
    surfaceContainer: Color.lerp(calmSurface, const Color(0xFF252A35), 0.65),
    surfaceContainerHigh: Color.lerp(calmSurface, const Color(0xFF2B303C), 0.65),
    surfaceContainerHighest: Color.lerp(calmSurface, const Color(0xFF323846), 0.65),
    onSurface: const Color(0xFFDDE1EA),
    onSurfaceVariant: const Color(0xFFA6AEBE),
    primary: calmPrimary,
    primaryContainer: calmPrimaryContainer,
    onPrimaryContainer: Color.lerp(raw.onPrimaryContainer, const Color(0xFFDCE4F2), 0.25),
    secondaryContainer: calmSecondaryContainer,
    tertiaryContainer: calmTertiaryContainer,
    error: const Color(0xFFE08B85),
    onError: const Color(0xFF3E1416),
    errorContainer: const Color(0xFF3D2024),
    onErrorContainer: const Color(0xFFF2C2BE),
    outlineVariant: raw.outlineVariant.withValues(alpha: 0.72),
  );
}

/// FlClash 0.8.x-inspired Material Design 3 theme:
/// Full readable desktop typography, crisp tonal surfaces, transparent AppBar tint, and clean outlines.
ThemeData buildLanLinkTheme({
  required Color seedColor,
  required Brightness brightness,
}) {
  final rawScheme = ColorScheme.fromSeed(
    seedColor: seedColor,
    brightness: brightness,
  );
  final colorScheme =
      brightness == Brightness.dark ? _harmonizeDarkScheme(rawScheme) : rawScheme;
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
      toolbarHeight: 54,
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
      color: colorScheme.surfaceContainerLowest,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(16),
        side: BorderSide(
          color: colorScheme.outlineVariant.withValues(alpha: 0.55),
        ),
      ),
      margin: EdgeInsets.zero,
    ),
    listTileTheme: ListTileThemeData(
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
      ),
    ),
    // Symmetric horizontal padding + optical CJK centering across all buttons.
    filledButtonTheme: FilledButtonThemeData(
      style: ButtonStyle(
        alignment: Alignment.center,
        padding: WidgetStateProperty.all(
          const EdgeInsets.symmetric(horizontal: 16, vertical: 0),
        ),
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w600,
            height: 1.15,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: ButtonStyle(
        alignment: Alignment.center,
        padding: WidgetStateProperty.all(
          const EdgeInsets.symmetric(horizontal: 16, vertical: 0),
        ),
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w600,
            height: 1.15,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: ButtonStyle(
        alignment: Alignment.center,
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w600,
            height: 1.15,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    // Unified 38px height (40 + (-0.5 * 4) = 38px natively without clipping),
    // 10px rounded corners (eliminating StadiumBorder end-segment optical crowding),
    // and optically centered CJK typography for all SegmentedButtons.
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: ButtonStyle(
        visualDensity: const VisualDensity(vertical: -0.5),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        alignment: Alignment.center,
        shape: WidgetStateProperty.all(
          RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
        ),
        padding: WidgetStateProperty.all(
          const EdgeInsets.symmetric(horizontal: 14, vertical: 0),
        ),
        textStyle: WidgetStateProperty.all(
          const TextStyle(
            fontFamily: kLanLinkFontFamily,
            fontFamilyFallback: kLanLinkFontFallback,
            fontSize: 13.5,
            fontWeight: FontWeight.w500,
            height: 1.15,
            leadingDistribution: TextLeadingDistribution.even,
          ),
        ),
      ),
    ),
    // Preserve theme-aware foreground colors on ChoiceChip/FilterChip/ActionChip while
    // applying unified CJK typography.
    chipTheme: ChipThemeData(
      labelStyle: WidgetStateTextStyle.resolveWith((states) {
        final Color fg;
        if (states.contains(WidgetState.disabled)) {
          fg = colorScheme.onSurface.withValues(alpha: 0.38);
        } else if (states.contains(WidgetState.selected)) {
          fg = colorScheme.onSecondaryContainer;
        } else {
          fg = colorScheme.onSurfaceVariant;
        }
        return TextStyle(
          fontFamily: kLanLinkFontFamily,
          fontFamilyFallback: kLanLinkFontFallback,
          fontSize: 12.5,
          fontWeight: FontWeight.w500,
          height: 1.15,
          leadingDistribution: TextLeadingDistribution.even,
          color: fg,
        );
      }),
    ),
    // Tame M3's oversized 20px-radius hover halo around the 16px unselected Switch thumb.
    switchTheme: SwitchThemeData(
      splashRadius: 15,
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
