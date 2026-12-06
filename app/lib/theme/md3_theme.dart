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

/// Unified Windows CJK + Latin + digits typography stack:
/// `Microsoft YaHei UI` on Windows 10/11 shares a single optical baseline, cap-height, and stroke
/// weight across Chinese, English, and digits (preventing Segoe UI / YaHei baseline bounce),
/// while `Cascadia Mono` / `Consolas` + `Microsoft YaHei UI` keeps monospace logs crisp (no SimSun).
const String kLanLinkFontFamily = 'Microsoft YaHei UI';
const List<String> kLanLinkFontFallback = [
  'Segoe UI',
  'Microsoft YaHei',
  'PingFang SC',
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

/// FlClash 0.8.x-inspired Material Design 3 theme:
/// Full readable desktop typography, crisp tonal surfaces, transparent AppBar tint, and clean outlines.
ThemeData buildLanLinkTheme({
  required Color seedColor,
  required Brightness brightness,
}) {
  final colorScheme = ColorScheme.fromSeed(
    seedColor: seedColor,
    brightness: brightness,
  );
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
    // Override MD3's asymmetric 16/24 icon-button padding (which pulls CJK icon+label visually left)
    // with a subtle 2px optical compensation (16/18) and 8px vertical padding so compact buttons stay 36px.
    filledButtonTheme: FilledButtonThemeData(
      style: ButtonStyle(
        padding: WidgetStateProperty.all(
          const EdgeInsets.fromLTRB(16, 8, 18, 8),
        ),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: ButtonStyle(
        padding: WidgetStateProperty.all(
          const EdgeInsets.fromLTRB(16, 8, 18, 8),
        ),
      ),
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
