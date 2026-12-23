import 'package:material_ui/material_ui.dart';

/// Selectable Material 3 Expressive color palettes for Strust.
enum StrustColorPalette {
  dynamic,
  copper,
  ocean,
  emerald,
  amethyst,
  crimson,
  slate;

  /// Seed color used to generate the Material 3 tonal [ColorScheme].
  /// For [dynamic], this acts as the fallback seed when system dynamic color
  /// is unavailable (Obsidian Copper).
  Color get seedColor {
    switch (this) {
      case StrustColorPalette.dynamic:
      case StrustColorPalette.copper:
        return const Color(0xFFD97745);
      case StrustColorPalette.ocean:
        return const Color(0xFF3B82F6);
      case StrustColorPalette.emerald:
        return const Color(0xFF10B981);
      case StrustColorPalette.amethyst:
        return const Color(0xFF8B5CF6);
      case StrustColorPalette.crimson:
        return const Color(0xFFE11D48);
      case StrustColorPalette.slate:
        return const Color(0xFF64748B);
    }
  }
}

/// Parses a persisted palette code, defaulting to [StrustColorPalette.copper]
/// for backwards compatibility with older saved state.
StrustColorPalette parseStrustColorPalette(String? value) {
  switch (value) {
    case 'dynamic':
      return StrustColorPalette.dynamic;
    case 'copper':
      return StrustColorPalette.copper;
    case 'ocean':
      return StrustColorPalette.ocean;
    case 'emerald':
      return StrustColorPalette.emerald;
    case 'amethyst':
      return StrustColorPalette.amethyst;
    case 'crimson':
      return StrustColorPalette.crimson;
    case 'slate':
      return StrustColorPalette.slate;
    default:
      return StrustColorPalette.copper;
  }
}

String strustColorPaletteCode(StrustColorPalette palette) => palette.name;

/// Material 3 Expressive (Android 16/17 AOSP) theme builder for Strust.
class StrustTheme {
  StrustTheme._();

  static const Color seedColor = Color(0xFFD97745);

  static ColorScheme lightScheme([
    ColorScheme? dynamicScheme,
    StrustColorPalette palette = StrustColorPalette.copper,
  ]) {
    if (palette == StrustColorPalette.dynamic && dynamicScheme != null) {
      return dynamicScheme;
    }
    return ColorScheme.fromSeed(
      seedColor: palette.seedColor,
      brightness: Brightness.light,
      dynamicSchemeVariant: palette == StrustColorPalette.slate
          ? DynamicSchemeVariant.neutral
          : DynamicSchemeVariant.tonalSpot,
    );
  }

  static ColorScheme darkScheme([
    ColorScheme? dynamicScheme,
    StrustColorPalette palette = StrustColorPalette.copper,
  ]) {
    if (palette == StrustColorPalette.dynamic && dynamicScheme != null) {
      return dynamicScheme;
    }
    return ColorScheme.fromSeed(
      seedColor: palette.seedColor,
      brightness: Brightness.dark,
      dynamicSchemeVariant: palette == StrustColorPalette.slate
          ? DynamicSchemeVariant.neutral
          : DynamicSchemeVariant.tonalSpot,
    );
  }

  static Color success(ColorScheme scheme) =>
      scheme.brightness == Brightness.dark
          ? const Color(0xFF34D399)
          : const Color(0xFF0E7A55);

  static Color warning(ColorScheme scheme) =>
      scheme.brightness == Brightness.dark
          ? const Color(0xFFFBBF24)
          : const Color(0xFFB45309);

  static Color danger(ColorScheme scheme) => scheme.error;

  static ThemeData light([
    ColorScheme? dynamicScheme,
    StrustColorPalette palette = StrustColorPalette.copper,
  ]) =>
      _buildTheme(lightScheme(dynamicScheme, palette));

  static ThemeData dark([
    ColorScheme? dynamicScheme,
    StrustColorPalette palette = StrustColorPalette.copper,
  ]) =>
      _buildTheme(darkScheme(dynamicScheme, palette));

  static ThemeData _buildTheme(ColorScheme scheme) {
    final isDark = scheme.brightness == Brightness.dark;
    final tonalCard =
        isDark ? scheme.surfaceContainerHigh : scheme.surfaceContainer;

    return ThemeData(
      useMaterial3: true,
      brightness: scheme.brightness,
      colorScheme: scheme,
      scaffoldBackgroundColor: scheme.surface,
      appBarTheme: AppBarTheme(
        backgroundColor: scheme.surface,
        foregroundColor: scheme.onSurface,
        elevation: 0,
        scrolledUnderElevation: 0,
        surfaceTintColor: Colors.transparent,
        centerTitle: false,
      ),
      cardTheme: CardThemeData(
        color: tonalCard,
        elevation: 0,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(24),
          side: BorderSide.none,
        ),
        margin: EdgeInsets.zero,
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: scheme.surfaceContainerHighest.withValues(alpha: 0.72),
        isDense: true,
        contentPadding:
            const EdgeInsets.symmetric(horizontal: 16, vertical: 13),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(18),
          borderSide: BorderSide.none,
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(18),
          borderSide: BorderSide.none,
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(18),
          borderSide: BorderSide(color: scheme.primary, width: 2),
        ),
      ),
      sliderTheme: SliderThemeData(
        trackHeight: 14,
        trackGap: 6,
        trackShape: const GappedSliderTrackShape(),
        thumbShape: const HandleThumbShape(),
        thumbSize: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.dragged)) {
            return const Size(4, 38);
          }
          return const Size(4, 34);
        }),
        activeTrackColor: scheme.primary,
        inactiveTrackColor: scheme.secondaryContainer,
        thumbColor: scheme.primary,
        overlayColor: scheme.primary.withValues(alpha: 0.12),
        showValueIndicator: ShowValueIndicator.onDrag,
      ),
      switchTheme: SwitchThemeData(
        thumbIcon: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.selected)) {
            return Icon(
              Icons.check,
              size: 16,
              color: scheme.onPrimaryContainer,
            );
          }
          return Icon(
            Icons.close,
            size: 14,
            color: scheme.surfaceContainerHighest,
          );
        }),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          shape: const StadiumBorder(),
          padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 13),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          shape: const StadiumBorder(),
          padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 13),
          side: BorderSide.none,
          backgroundColor: scheme.surfaceContainerHighest,
        ),
      ),
      segmentedButtonTheme: SegmentedButtonThemeData(
        style: ButtonStyle(
          shape: const WidgetStatePropertyAll(StadiumBorder()),
          side: const WidgetStatePropertyAll(BorderSide.none),
          backgroundColor: WidgetStateProperty.resolveWith((states) {
            if (states.contains(WidgetState.selected)) {
              return scheme.secondaryContainer;
            }
            return scheme.surfaceContainerHighest;
          }),
          foregroundColor: WidgetStateProperty.resolveWith((states) {
            if (states.contains(WidgetState.selected)) {
              return scheme.onSecondaryContainer;
            }
            return scheme.onSurfaceVariant;
          }),
        ),
      ),
      drawerTheme: DrawerThemeData(
        backgroundColor: scheme.surfaceContainerLow,
        surfaceTintColor: Colors.transparent,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.horizontal(right: Radius.circular(28)),
        ),
      ),
      dividerTheme: DividerThemeData(
        color: scheme.outlineVariant.withValues(alpha: 0.35),
        thickness: 1,
      ),
      bottomSheetTheme: BottomSheetThemeData(
        backgroundColor: scheme.surfaceContainerLow,
        surfaceTintColor: Colors.transparent,
        showDragHandle: true,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(28)),
        ),
      ),
      dialogTheme: DialogThemeData(
        backgroundColor: scheme.surfaceContainerHigh,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(28),
        ),
      ),
      snackBarTheme: SnackBarThemeData(
        backgroundColor: scheme.inverseSurface,
        contentTextStyle: TextStyle(color: scheme.onInverseSurface),
        behavior: SnackBarBehavior.floating,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(18),
        ),
      ),
      chipTheme: ChipThemeData(
        backgroundColor: tonalCard,
        side: BorderSide.none,
        shape: const StadiumBorder(),
      ),
    );
  }
}
