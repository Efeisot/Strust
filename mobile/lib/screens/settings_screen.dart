import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';
import '../theme/strust_theme.dart';

class SettingsScreen extends StatefulWidget {
  final AppLanguage language;
  final ValueChanged<AppLanguage> onLanguageChanged;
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
    final s = widget.sampling;
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        _SettingsGroup(
          title: l10n.languageGroup,
          icon: Icons.translate,
          children: [
            SegmentedButton<AppLanguage>(
              segments: const [
                ButtonSegment(value: AppLanguage.tr, label: Text('Türkçe (TR)')),
                ButtonSegment(value: AppLanguage.en, label: Text('English (EN)')),
              ],
              selected: {widget.language},
              onSelectionChanged: (sel) => widget.onLanguageChanged(sel.first),
            ),
          ],
        ),
        const SizedBox(height: 14),
        _SettingsGroup(
          title: l10n.chatSystemPromptGroup,
          icon: Icons.chat_outlined,
          children: [
            TextField(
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
            const SizedBox(height: 8),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: Text(l10n.showThinking),
              subtitle: Text(
                l10n.showThinkingSubtitle,
                style: const TextStyle(
                  fontSize: 12,
                  color: StrustTheme.textSecondary,
                ),
              ),
              value: s.showThinking,
              onChanged: (v) =>
                  widget.onSamplingChanged(s.copyWith(showThinking: v)),
            ),
          ],
        ),
        const SizedBox(height: 14),
        _SettingsGroup(
          title: l10n.samplingDefaultsGroup,
          icon: Icons.tune,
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
              onChanged: (v) => widget.onSamplingChanged(s.copyWith(topP: v)),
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
        const SizedBox(height: 14),
        _SettingsGroup(
          title: l10n.telemetryGroup,
          icon: Icons.monitor_heart_outlined,
          children: [
            _CompactSlider(
              label: l10n.autoRefreshInterval,
              valueLabel: '${widget.telemetryRefreshSeconds}s',
              value: widget.telemetryRefreshSeconds.toDouble().clamp(1, 30),
              min: 1,
              max: 30,
              divisions: 29,
              onChanged: (v) => widget.onRefreshSecondsChanged(v.round()),
            ),
          ],
        ),
        const SizedBox(height: 14),
        _SettingsGroup(
          title: l10n.storageGroup,
          icon: Icons.storage_outlined,
          children: [
            ListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: Text(l10n.conversationsStored),
              trailing: Text(
                '${widget.conversationCount}',
                style: const TextStyle(
                  fontFamily: 'monospace',
                  color: StrustTheme.textSecondary,
                ),
              ),
            ),
            ListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: Text(l10n.savedServersCount),
              trailing: Text(
                '${widget.savedServerCount}',
                style: const TextStyle(
                  fontFamily: 'monospace',
                  color: StrustTheme.textSecondary,
                ),
              ),
            ),
            const SizedBox(height: 6),
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                foregroundColor: StrustTheme.danger,
                side: BorderSide(color: StrustTheme.danger.withValues(alpha: 0.5)),
              ),
              onPressed: widget.onClearAllChats,
              icon: const Icon(Icons.delete_sweep_outlined, size: 18),
              label: Text(l10n.clearAllChats),
            ),
          ],
        ),
        const SizedBox(height: 14),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  l10n.aboutTitle,
                  style: const TextStyle(fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 4),
                Text(
                  l10n.aboutDesc,
                  style: const TextStyle(
                    fontSize: 12,
                    color: StrustTheme.textSecondary,
                    height: 1.4,
                  ),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

class _SettingsGroup extends StatelessWidget {
  final String title;
  final IconData icon;
  final List<Widget> children;

  const _SettingsGroup({
    required this.title,
    required this.icon,
    required this.children,
  });

  @override
  Widget build(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Icon(icon, size: 18, color: StrustTheme.accent),
                const SizedBox(width: 8),
                Text(
                  title,
                  style: const TextStyle(
                    fontSize: 14.5,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            ...children,
          ],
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
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Text(label, style: const TextStyle(fontSize: 13)),
            const Spacer(),
            Text(
              valueLabel,
              style: const TextStyle(
                fontSize: 12,
                fontFamily: 'monospace',
                color: StrustTheme.accent,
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
