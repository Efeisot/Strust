import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';
import '../theme/strust_theme.dart';
import '../widgets/m3e_widgets.dart';

class SettingsScreen extends StatefulWidget {
  final AppLanguage language;
  final ValueChanged<AppLanguage> onLanguageChanged;
  final AppThemeMode themeMode;
  final ValueChanged<AppThemeMode> onThemeModeChanged;
  final StrustColorPalette colorPalette;
  final ValueChanged<StrustColorPalette> onColorPaletteChanged;
  final bool allowImageUploads;
  final ValueChanged<bool> onAllowImageUploadsChanged;
  final SamplingSettings sampling;
  final int telemetryRefreshSeconds;
  final int conversationCount;
  final int savedServerCount;
  final ValueChanged<SamplingSettings> onSamplingChanged;
  final ValueChanged<int> onRefreshSecondsChanged;
  final VoidCallback onClearAllChats;

  const SettingsScreen({
    super.key,
    required this.language,
    required this.onLanguageChanged,
    required this.themeMode,
    required this.onThemeModeChanged,
    required this.colorPalette,
    required this.onColorPaletteChanged,
    required this.allowImageUploads,
    required this.onAllowImageUploadsChanged,
    required this.sampling,
    required this.telemetryRefreshSeconds,
    required this.conversationCount,
    required this.savedServerCount,
    required this.onSamplingChanged,
    required this.onRefreshSecondsChanged,
    required this.onClearAllChats,
  });

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  late final TextEditingController _systemPromptCtrl;

  @override
  void initState() {
    super.initState();
    _systemPromptCtrl =
        TextEditingController(text: widget.sampling.systemPrompt);
  }

  @override
  void didUpdateWidget(covariant SettingsScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.sampling.systemPrompt != widget.sampling.systemPrompt &&
        _systemPromptCtrl.text != widget.sampling.systemPrompt) {
      _systemPromptCtrl.text = widget.sampling.systemPrompt;
    }
  }

  @override
  void dispose() {
    _systemPromptCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    final s = widget.sampling;
    final bottomInset = MediaQuery.paddingOf(context).bottom + 24;

    return ListView(
      padding: EdgeInsets.only(bottom: bottomInset),
      children: [
        M3ePageHeader(title: l10n.settingsPageTitle),

        // Appearance & Theme
        M3eSectionHeader(title: l10n.appearanceGroup),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    l10n.themeModeLabel,
                    style: const TextStyle(
                      fontSize: 14,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                  const SizedBox(height: 10),
                  SegmentedButton<AppThemeMode>(
                    segments: [
                      ButtonSegment(
                        value: AppThemeMode.system,
                        icon: const Icon(Icons.brightness_auto, size: 16),
                        label: Text(l10n.themeSystem),
                      ),
                      ButtonSegment(
                        value: AppThemeMode.dark,
                        icon: const Icon(Icons.dark_mode_outlined, size: 16),
                        label: Text(l10n.themeDark),
                      ),
                      ButtonSegment(
                        value: AppThemeMode.light,
                        icon: const Icon(Icons.light_mode_outlined, size: 16),
                        label: Text(l10n.themeLight),
                      ),
                    ],
                    selected: {widget.themeMode},
                    onSelectionChanged: (sel) =>
                        widget.onThemeModeChanged(sel.first),
                  ),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    l10n.colorThemeLabel,
                    style: const TextStyle(
                      fontSize: 14,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                  const SizedBox(height: 10),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      for (final palette in StrustColorPalette.values)
                        _PaletteSwatchChip(
                          palette: palette,
                          label: l10n.paletteLabel(palette.name),
                          selected: widget.colorPalette == palette,
                          onTap: () => widget.onColorPaletteChanged(palette),
                        ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),

        // Language
        M3eSectionHeader(title: l10n.languageGroup),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: SegmentedButton<AppLanguage>(
                segments: const [
                  ButtonSegment(
                    value: AppLanguage.tr,
                    label: Text('Türkçe (TR)'),
                  ),
                  ButtonSegment(
                    value: AppLanguage.en,
                    label: Text('English (EN)'),
                  ),
                ],
                selected: {widget.language},
                onSelectionChanged: (sel) =>
                    widget.onLanguageChanged(sel.first),
              ),
            ),
          ],
        ),

        // Chat & System Prompt
        M3eSectionHeader(title: l10n.chatSystemPromptGroup),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: TextField(
                controller: _systemPromptCtrl,
                minLines: 2,
                maxLines: 5,
                decoration: InputDecoration(
                  labelText: l10n.defaultSystemPrompt,
                  hintText: l10n.defaultSystemPromptHint,
                ),
                onChanged: (v) =>
                    widget.onSamplingChanged(s.copyWith(systemPrompt: v)),
              ),
            ),
            M3eGroupedTile(
              title: Text(l10n.showThinking),
              subtitle: Text(l10n.showThinkingSubtitle),
              trailing: Switch(
                value: s.showThinking,
                onChanged: (v) =>
                    widget.onSamplingChanged(s.copyWith(showThinking: v)),
              ),
              onTap: () => widget.onSamplingChanged(
                s.copyWith(showThinking: !s.showThinking),
              ),
            ),
            M3eGroupedTile(
              title: Text(l10n.allowImageUploads),
              subtitle: Text(l10n.allowImageUploadsSubtitle),
              trailing: Switch(
                value: widget.allowImageUploads,
                onChanged: widget.onAllowImageUploadsChanged,
              ),
              onTap: () =>
                  widget.onAllowImageUploadsChanged(!widget.allowImageUploads),
            ),
          ],
        ),

        // Sampling Defaults
        M3eSectionHeader(title: l10n.samplingDefaultsGroup),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 14, 16, 8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _CompactSlider(
                    label: l10n.temperature,
                    valueLabel: s.temperature.toStringAsFixed(2),
                    value: s.temperature.clamp(0, 2),
                    min: 0,
                    max: 2,
                    divisions: 40,
                    onChanged: (v) =>
                        widget.onSamplingChanged(s.copyWith(temperature: v)),
                  ),
                  _CompactSlider(
                    label: l10n.topP,
                    valueLabel: s.topP.toStringAsFixed(2),
                    value: s.topP.clamp(0, 1),
                    min: 0,
                    max: 1,
                    divisions: 100,
                    onChanged: (v) =>
                        widget.onSamplingChanged(s.copyWith(topP: v)),
                  ),
                  _CompactSlider(
                    label: l10n.topK,
                    valueLabel: '${s.topK}',
                    value: s.topK.toDouble().clamp(0, 200),
                    min: 0,
                    max: 200,
                    divisions: 200,
                    onChanged: (v) =>
                        widget.onSamplingChanged(s.copyWith(topK: v.round())),
                  ),
                  _CompactSlider(
                    label: l10n.repeatPenalty,
                    valueLabel: s.repeatPenalty.toStringAsFixed(2),
                    value: s.repeatPenalty.clamp(0.5, 2.0),
                    min: 0.5,
                    max: 2.0,
                    divisions: 150,
                    onChanged: (v) =>
                        widget.onSamplingChanged(s.copyWith(repeatPenalty: v)),
                  ),
                  Align(
                    alignment: Alignment.centerRight,
                    child: TextButton(
                      onPressed: () => widget.onSamplingChanged(
                        SamplingSettings(systemPrompt: s.systemPrompt),
                      ),
                      child: Text(l10n.resetSamplingDefaults),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),

        // Telemetry
        M3eSectionHeader(title: l10n.telemetryGroup),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 14, 16, 8),
              child: _CompactSlider(
                label: l10n.autoRefreshInterval,
                valueLabel: '${widget.telemetryRefreshSeconds}s',
                value: widget.telemetryRefreshSeconds.toDouble().clamp(1, 30),
                min: 1,
                max: 30,
                divisions: 29,
                onChanged: (v) => widget.onRefreshSecondsChanged(v.round()),
              ),
            ),
          ],
        ),

        // Storage & Data
        M3eSectionHeader(title: l10n.storageGroup),
        M3eGroupedList(
          items: [
            M3eGroupedTile(
              title: Text(l10n.conversationsStored),
              trailing: Text(
                '${widget.conversationCount}',
                style: TextStyle(
                  fontFamily: 'monospace',
                  fontWeight: FontWeight.w700,
                  color: scheme.onSurfaceVariant,
                ),
              ),
            ),
            M3eGroupedTile(
              title: Text(l10n.savedServersCount),
              trailing: Text(
                '${widget.savedServerCount}',
                style: TextStyle(
                  fontFamily: 'monospace',
                  fontWeight: FontWeight.w700,
                  color: scheme.onSurfaceVariant,
                ),
              ),
            ),
            M3eGroupedTile(
              leading: Icon(
                Icons.delete_sweep_outlined,
                color: StrustTheme.danger(scheme),
              ),
              title: Text(
                l10n.clearAllChats,
                style: TextStyle(
                  color: StrustTheme.danger(scheme),
                  fontWeight: FontWeight.w600,
                ),
              ),
              onTap: widget.onClearAllChats,
            ),
          ],
        ),

        // About
        const SizedBox(height: 16),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: Material(
            color: scheme.surfaceContainerLow,
            borderRadius: BorderRadius.circular(24),
            child: Padding(
              padding: const EdgeInsets.all(18),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    l10n.aboutTitle,
                    style: const TextStyle(
                      fontWeight: FontWeight.w700,
                      fontSize: 15,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    l10n.aboutDesc,
                    style: TextStyle(
                      fontSize: 12.5,
                      color: scheme.onSurfaceVariant,
                      height: 1.45,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _PaletteSwatchChip extends StatelessWidget {
  final StrustColorPalette palette;
  final String label;
  final bool selected;
  final VoidCallback onTap;

  const _PaletteSwatchChip({
    required this.palette,
    required this.label,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDynamic = palette == StrustColorPalette.dynamic;
    final checkColor = isDynamic
        ? Colors.white
        : (palette.seedColor.computeLuminance() > 0.55
            ? Colors.black
            : Colors.white);

    return Semantics(
      button: true,
      selected: selected,
      label: label,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOutCubic,
        decoration: ShapeDecoration(
          color: selected
              ? scheme.secondaryContainer
              : scheme.surfaceContainerHighest.withValues(alpha: 0.6),
          shape: StadiumBorder(
            side: BorderSide(
              color: selected
                  ? scheme.primary
                  : scheme.outlineVariant.withValues(alpha: 0.4),
              width: selected ? 1.5 : 1,
            ),
          ),
        ),
        child: Material(
          color: Colors.transparent,
          shape: const StadiumBorder(),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            key: ValueKey('palette_${palette.name}'),
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(6, 6, 12, 6),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Container(
                    width: 22,
                    height: 22,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: isDynamic ? null : palette.seedColor,
                      gradient: isDynamic
                          ? const SweepGradient(
                              colors: [
                                Color(0xFF3B82F6),
                                Color(0xFF10B981),
                                Color(0xFFD97745),
                                Color(0xFFE11D48),
                                Color(0xFF8B5CF6),
                                Color(0xFF3B82F6),
                              ],
                            )
                          : null,
                      border: Border.all(
                        color: selected
                            ? scheme.onPrimaryContainer.withValues(alpha: 0.25)
                            : Colors.black.withValues(alpha: 0.14),
                        width: 1,
                      ),
                    ),
                    child: selected
                        ? Icon(
                            Icons.check_rounded,
                            size: 14,
                            color: checkColor,
                          )
                        : (isDynamic
                            ? const Icon(
                                Icons.auto_awesome_rounded,
                                size: 12,
                                color: Colors.white,
                              )
                            : null),
                  ),
                  const SizedBox(width: 8),
                  Text(
                    label,
                    style: TextStyle(
                      fontSize: 13,
                      fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                      color: selected
                          ? scheme.onSecondaryContainer
                          : scheme.onSurface,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _CompactSlider extends StatelessWidget {
  final String label;
  final String valueLabel;
  final double value;
  final double min;
  final double max;
  final int divisions;
  final ValueChanged<double> onChanged;

  const _CompactSlider({
    required this.label,
    required this.valueLabel,
    required this.value,
    required this.min,
    required this.max,
    required this.divisions,
    required this.onChanged,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Text(
              label,
              style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w500),
            ),
            const Spacer(),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 3),
              decoration: BoxDecoration(
                color: scheme.secondaryContainer,
                borderRadius: BorderRadius.circular(12),
              ),
              child: Text(
                valueLabel,
                style: TextStyle(
                  fontSize: 12,
                  fontFamily: 'monospace',
                  color: scheme.onSecondaryContainer,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ),
          ],
        ),
        Slider(
          value: value,
          min: min,
          max: max,
          divisions: divisions,
          onChanged: onChanged,
        ),
      ],
    );
  }
}
