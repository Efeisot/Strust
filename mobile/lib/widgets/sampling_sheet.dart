import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';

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
    final maxTokens =
        int.tryParse(_maxTokensCtrl.text.trim()) ?? _local.maxTokens;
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
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    return SafeArea(
      child: Padding(
        padding: EdgeInsets.only(
          left: 20,
          right: 20,
          top: 8,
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
                    l10n.responseSettings,
                    style: Theme.of(context).textTheme.titleMedium?.copyWith(
                          fontWeight: FontWeight.w600,
                        ),
                  ),
                  const Spacer(),
                  TextButton(onPressed: _reset, child: Text(l10n.reset)),
                ],
              ),
              const SizedBox(height: 8),
              SegmentedButton<int>(
                segments: [
                  ButtonSegment(value: 0, label: Text(l10n.tabSampling)),
                  ButtonSegment(value: 1, label: Text(l10n.tabAdvanced)),
                ],
                selected: {_tab},
                onSelectionChanged: (s) => setState(() => _tab = s.first),
              ),
              const SizedBox(height: 16),
              if (_tab == 0) ...[
                _SliderField(
                  label: l10n.temperature,
                  valueText: _local.temperature.toStringAsFixed(2),
                  hint: l10n.tempHint,
                  value: _local.temperature.clamp(0, 2),
                  min: 0,
                  max: 2,
                  divisions: 40,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(temperature: v)),
                ),
                const SizedBox(height: 12),
                _SliderField(
                  label: l10n.topP,
                  valueText: _local.topP.toStringAsFixed(2),
                  hint: l10n.topPHint,
                  value: _local.topP.clamp(0, 1),
                  min: 0,
                  max: 1,
                  divisions: 100,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(topP: v)),
                ),
                const SizedBox(height: 12),
                _SliderField(
                  label: l10n.topK,
                  valueText: '${_local.topK}',
                  hint: l10n.topKHint,
                  value: _local.topK.toDouble().clamp(0, 200),
                  min: 0,
                  max: 200,
                  divisions: 200,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(topK: v.round())),
                ),
              ] else ...[
                _SliderField(
                  label: l10n.repeatPenalty,
                  valueText: _local.repeatPenalty.toStringAsFixed(2),
                  hint: l10n.repeatPenaltyHint,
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
                        decoration: InputDecoration(
                          labelText: l10n.maxOutputTokens,
                          helperText: l10n.engineDefault,
                        ),
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: TextField(
                        controller: _seedCtrl,
                        keyboardType: const TextInputType.numberWithOptions(
                          signed: true,
                        ),
                        decoration: InputDecoration(
                          labelText: l10n.seed,
                          helperText: l10n.randomSeed,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  title: Text(l10n.showThinking),
                  subtitle: Text(
                    l10n.showThinkingHint,
                    style: TextStyle(
                      fontSize: 12,
                      color: scheme.onSurfaceVariant,
                    ),
                  ),
                  value: _local.showThinking,
                  onChanged: (v) =>
                      setState(() => _local = _local.copyWith(showThinking: v)),
                ),
              ],
              const SizedBox(height: 16),
              FilledButton(
                onPressed: _save,
                child: Text(l10n.apply),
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
    final scheme = Theme.of(context).colorScheme;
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
                color: scheme.secondaryContainer,
                borderRadius: BorderRadius.circular(8),
              ),
              child: Text(
                valueText,
                style: TextStyle(
                  fontSize: 12,
                  fontFamily: 'monospace',
                  fontWeight: FontWeight.w600,
                  color: scheme.onSecondaryContainer,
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
          style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant),
        ),
      ],
    );
  }
}
