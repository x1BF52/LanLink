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

/// Builds a strictly compliant Material Design 3 ThemeData from a seed color.
/// Depth is communicated through tonal surface containers rather than drop shadows.
ThemeData buildLanLinkTheme({
  required Color seedColor,
  required Brightness brightness,
}) {
  final colorScheme = ColorScheme.fromSeed(
    seedColor: seedColor,
    brightness: brightness,
  );

  return ThemeData(
    useMaterial3: true,
    colorScheme: colorScheme,
    scaffoldBackgroundColor: colorScheme.surface,
    appBarTheme: AppBarTheme(
      centerTitle: false,
      scrolledUnderElevation: 0,
      backgroundColor: colorScheme.surface,
      foregroundColor: colorScheme.onSurface,
    ),
    cardTheme: CardThemeData(
      elevation: 0,
      color: colorScheme.surfaceContainerLow,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(16),
      ),
      margin: EdgeInsets.zero,
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: colorScheme.surfaceContainerHighest,
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(color: colorScheme.outlineVariant),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(color: colorScheme.outlineVariant),
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(color: colorScheme.primary, width: 2),
      ),
      contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
    ),
    navigationRailTheme: NavigationRailThemeData(
      backgroundColor: colorScheme.surfaceContainerLow,
      indicatorColor: colorScheme.secondaryContainer,
      selectedIconTheme: IconThemeData(color: colorScheme.onSecondaryContainer),
      unselectedIconTheme: IconThemeData(color: colorScheme.onSurfaceVariant),
      selectedLabelTextStyle: TextStyle(
        color: colorScheme.onSurface,
        fontWeight: FontWeight.w600,
      ),
      unselectedLabelTextStyle: TextStyle(
        color: colorScheme.onSurfaceVariant,
      ),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: colorScheme.surfaceContainer,
      indicatorColor: colorScheme.secondaryContainer,
    ),
    dividerTheme: DividerThemeData(
      color: colorScheme.outlineVariant,
      thickness: 1,
      space: 1,
    ),
    snackBarTheme: SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
    ),
    dialogTheme: DialogThemeData(
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
    ),
  );
}
