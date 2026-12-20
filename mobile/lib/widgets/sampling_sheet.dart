import 'package:material_ui/material_ui.dart';

import '../models/chat_models.dart';
import '../theme/strust_theme.dart';

/// Per-response sampling sheet mirroring Strata Web UI's `SamplingDrawer.tsx`.
class SamplingSheet extends StatefulWidget {
  final SamplingSettings initial;
  final ValueChanged<SamplingSettings> onSave;

  const SamplingSheet({
    super.key,
    required this.initial,
    required this.onSave,
  });

  @override
  State<SamplingSheet> createState() => _SamplingSheetState();
}

class _SamplingSheetState extends State<SamplingSheet> {
  late SamplingSettings _local;
  late TextEditingController _maxTokensCtrl;
  late TextEditingController _seedCtrl;
  int _tab = 0;

  @override
  void initState() {
    super.initState();
    _local = widget.initial;
    _maxTokensCtrl = TextEditingController(text: '${_local.maxTokens}');
    _seedCtrl = TextEditingController(text: '${_local.seed}');
  }

  @override
  void dispose() {
    _maxTokensCtrl.dispose();
    _seedCtrl.dispose();
    super.dispose();
  }

  void _reset() {
    setState(() {
      _local = SamplingSettings(systemPrompt: _local.systemPrompt);
      _maxTokensCtrl.text = '${_local.maxTokens}';
      _seedCtrl.text = '${_local.seed}';
    });
  }

  void _save() {
    final maxTokens = int.tryParse(_maxTokensCtrl.text.trim()) ?? _local.maxTokens;
    final seed = int.tryParse(_seedCtrl.text.trim()) ?? _local.seed;
    widget.onSave(
      _local.copyWith(
        maxTokens: maxTokens.clamp(0, 1048576),
        seed: seed.clamp(-1, 2147483647),
      ),
    );
    Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      child: Padding(
        padding: EdgeInsets.only(
          left: 20,
          right: 20,
          top: 16,
          bottom: MediaQuery.of(context).viewInsets.bottom + 16,
        ),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Text(
                    'Response settings',
                    style: Theme.of(context).textTheme.titleMedium?.copyWith(
                          fontWeight: FontWeight.w600,
                        ),
                  ),
                  const Spacer(),
                  TextButton(onPressed: _reset, child: const Text('Reset')),
                ],
              ),
              const SizedBox(height: 8),
              SegmentedButton<int>(
                segments: const [
                  ButtonSegment(value: 0, label: Text('Sampling')),
                  ButtonSegment(value: 1, label: Text('Advanced')),
                ],
                selected: {_tab},
                onSelectionChanged: (s) => setState(() => _tab = s.first),
              ),
              const SizedBox(height: 16),
              if (_tab == 0) ...[
                _SliderField(
                  label: 'Temperature',
                  valueText: _local.temperature.toStringAsFixed(2),
                  hint: 'Lower is focused; higher is more varied.',
                  value: _local.temperature.clamp(0, 2),
                  min: 0,
                  max: 2,
                  divisions: 40,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(temperature: v)),
                ),
                const SizedBox(height: 12),
                _SliderField(
                  label: 'Top-p',
                  valueText: _local.topP.toStringAsFixed(2),
                  hint: 'Limits sampling to the most likely vocabulary.',
                  value: _local.topP.clamp(0, 1),
                  min: 0,
                  max: 1,
                  divisions: 100,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(topP: v)),
                ),
                const SizedBox(height: 12),
                _SliderField(
                  label: 'Top-k',
                  valueText: '${_local.topK}',
                  hint: 'Candidate tokens. Zero removes this limit.',
                  value: _local.topK.toDouble().clamp(0, 200),
                  min: 0,
                  max: 200,
                  divisions: 200,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(topK: v.round())),
                ),
              ] else ...[
                _SliderField(
                  label: 'Repetition penalty',
                  valueText: _local.repeatPenalty.toStringAsFixed(2),
                  hint: 'Above 1.0 discourages repeated text.',
                  value: _local.repeatPenalty.clamp(0.5, 2.0),
                  min: 0.5,
                  max: 2.0,
                  divisions: 150,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(repeatPenalty: v)),
                ),
                const SizedBox(height: 12),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: _maxTokensCtrl,
                        keyboardType: TextInputType.number,
                        decoration: const InputDecoration(
                          labelText: 'Max output tokens',
                          helperText: '0 = engine default',
                        ),
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: TextField(
                        controller: _seedCtrl,
                        keyboardType: const TextInputType.numberWithOptions(signed: true),
                        decoration: const InputDecoration(
                          labelText: 'Seed',
                          helperText: '-1 = random',
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Show thinking blocks'),
                  subtitle: const Text(
                    'Display collapsible reasoning tokens when supported.',
                    style: TextStyle(fontSize: 12, color: StrustTheme.textSecondary),
                  ),
                  value: _local.showThinking,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(showThinking: v)),
                ),
              ],
              const SizedBox(height: 16),
              FilledButton(
                onPressed: _save,
                child: const Text('Apply'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _SliderField extends StatelessWidget {
  final String label;
  final String valueText;
  final String hint;
  final double value;
  final double min;
  final double max;
  final int divisions;
  final ValueChanged<double> onChanged;

  const _SliderField({
    required this.label,
    required this.valueText,
    required this.hint,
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
            Text(label, style: const TextStyle(fontWeight: FontWeight.w600)),
            const Spacer(),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
              decoration: BoxDecoration(
                color: StrustTheme.surfaceElevated,
                borderRadius: BorderRadius.circular(6),
                border: Border.all(color: StrustTheme.border),
              ),
              child: Text(
                valueText,
                style: const TextStyle(
                  fontSize: 12,
                  fontFamily: 'monospace',
                  color: StrustTheme.accent,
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
        Text(
          hint,
          style: const TextStyle(fontSize: 12, color: StrustTheme.textSecondary),
        ),
      ],
    );
  }
}
