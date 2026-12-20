import 'package:material_ui/material_ui.dart';

import '../models/chat_models.dart';
import '../theme/strust_theme.dart';

class SettingsScreen extends StatefulWidget {
  final SamplingSettings sampling;
  final int telemetryRefreshSeconds;
  final int conversationCount;
  final int savedServerCount;
  final ValueChanged<SamplingSettings> onSamplingChanged;
  final ValueChanged<int> onRefreshSecondsChanged;
  final VoidCallback onClearAllChats;

  const SettingsScreen({
    super.key,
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
    final s = widget.sampling;
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        _SettingsGroup(
          title: 'Chat & System Prompt',
          icon: Icons.chat_outlined,
          children: [
            TextField(
              controller: _systemPromptCtrl,
              minLines: 2,
              maxLines: 5,
              decoration: const InputDecoration(
                labelText: 'Default system prompt',
                hintText: 'You are a concise, helpful assistant.',
              ),
              onChanged: (v) =>
                  widget.onSamplingChanged(s.copyWith(systemPrompt: v)),
            ),
            const SizedBox(height: 8),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('Show thinking blocks'),
              subtitle: const Text(
                'Expandable reasoning section on assistant messages.',
                style: TextStyle(fontSize: 12, color: StrustTheme.textSecondary),
              ),
              value: s.showThinking,
              onChanged: (v) =>
                  widget.onSamplingChanged(s.copyWith(showThinking: v)),
            ),
          ],
        ),
        const SizedBox(height: 14),
        _SettingsGroup(
          title: 'Sampling Defaults',
          icon: Icons.tune,
          children: [
            _CompactSlider(
              label: 'Temperature',
              valueLabel: s.temperature.toStringAsFixed(2),
              value: s.temperature.clamp(0, 2),
              min: 0,
              max: 2,
              divisions: 40,
              onChanged: (v) =>
                  widget.onSamplingChanged(s.copyWith(temperature: v)),
            ),
            _CompactSlider(
              label: 'Top-p',
              valueLabel: s.topP.toStringAsFixed(2),
              value: s.topP.clamp(0, 1),
              min: 0,
              max: 1,
              divisions: 100,
              onChanged: (v) => widget.onSamplingChanged(s.copyWith(topP: v)),
            ),
            _CompactSlider(
              label: 'Top-k',
              valueLabel: '${s.topK}',
              value: s.topK.toDouble().clamp(0, 200),
              min: 0,
              max: 200,
              divisions: 200,
              onChanged: (v) =>
                  widget.onSamplingChanged(s.copyWith(topK: v.round())),
            ),
            _CompactSlider(
              label: 'Repetition penalty',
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
                child: const Text('Reset sampling defaults'),
              ),
            ),
          ],
        ),
        const SizedBox(height: 14),
        _SettingsGroup(
          title: 'Telemetry',
          icon: Icons.monitor_heart_outlined,
          children: [
            _CompactSlider(
              label: 'Auto-refresh interval',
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
          title: 'Storage & Data',
          icon: Icons.storage_outlined,
          children: [
            ListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: const Text('Conversations stored locally'),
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
              title: const Text('Saved servers'),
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
              label: const Text('Clear all conversations'),
            ),
          ],
        ),
        const SizedBox(height: 14),
        const Card(
          child: Padding(
            padding: EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Strust Mobile',
                  style: TextStyle(fontWeight: FontWeight.w600),
                ),
                SizedBox(height: 4),
                Text(
                  'Rust-first Strata companion client · OpenAI-compatible SSE chat, QR pairing, live /v1/telemetry monitor, and multi-user speed estimator.',
                  style: TextStyle(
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
