import 'package:material_ui/material_ui.dart';

import '../models/pairing.dart';
import '../models/telemetry.dart';
import '../theme/strust_theme.dart';

class MonitorScreen extends StatefulWidget {
  final bool isConnected;
  final TelemetrySnapshot? telemetry;
  final List<ActivityEvent> activity;
  final String? telemetryError;
  final bool autoRefresh;
  final int refreshSeconds;
  final VoidCallback onRefreshNow;
  final ValueChanged<bool> onAutoRefreshChanged;

  const MonitorScreen({
    super.key,
    required this.isConnected,
    required this.telemetry,
    required this.activity,
    required this.telemetryError,
    required this.autoRefresh,
    required this.refreshSeconds,
    required this.onRefreshNow,
    required this.onAutoRefreshChanged,
  });

  @override
  State<MonitorScreen> createState() => _MonitorScreenState();
}

class _MonitorScreenState extends State<MonitorScreen> {
  double _baseTokS = 88.4;
  double _gpuLimit = 85;

  @override
  Widget build(BuildContext context) {
    final snap = widget.telemetry;
    final rows = estimateMultiUserSpeed(
      baseTokS: snap?.decodeTokS != null && snap!.decodeTokS! > 1
          ? snap.decodeTokS!
          : _baseTokS,
      gpuUsageLimitPercent: _gpuLimit.round(),
    );

    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        // Live telemetry header
        Row(
          children: [
            Text(
              'Live Telemetry',
              style: Theme.of(context).textTheme.titleMedium?.copyWith(
                    fontWeight: FontWeight.w600,
                  ),
            ),
            const Spacer(),
            FilterChip(
              label: Text('Auto (${widget.refreshSeconds}s)'),
              selected: widget.autoRefresh,
              onSelected: widget.onAutoRefreshChanged,
              visualDensity: VisualDensity.compact,
            ),
            IconButton(
              tooltip: 'Refresh now',
              icon: const Icon(Icons.refresh, size: 20),
              onPressed: widget.onRefreshNow,
            ),
          ],
        ),
        const SizedBox(height: 8),

        if (!widget.isConnected)
          const Card(
            child: Padding(
              padding: EdgeInsets.all(14),
              child: Text(
                'Connect to a server on the Connect tab to poll `/v1/telemetry` and `/v1/activity`.',
                style: TextStyle(color: StrustTheme.textSecondary, fontSize: 13),
              ),
            ),
          )
        else if (widget.telemetryError != null && snap == null)
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Text(
                'Telemetry unavailable: ${widget.telemetryError}',
                style: const TextStyle(color: StrustTheme.warning, fontSize: 13),
              ),
            ),
          )
        else if (snap != null) ...[
          GridView.count(
            shrinkWrap: true,
            physics: const NeverScrollableScrollPhysics(),
            crossAxisCount: 2,
            mainAxisSpacing: 10,
            crossAxisSpacing: 10,
            childAspectRatio: 1.85,
            children: [
              _MetricTile(
                label: 'Decode',
                value: snap.decodeTokS != null
                    ? '${snap.decodeTokS!.toStringAsFixed(1)} t/s'
                    : '—',
                icon: Icons.speed,
                color: StrustTheme.accent,
              ),
              _MetricTile(
                label: 'Prefill',
                value: snap.prefillTokS != null
                    ? '${snap.prefillTokS!.toStringAsFixed(0)} t/s'
                    : '—',
                icon: Icons.flash_on,
                color: StrustTheme.success,
              ),
              _MetricTile(
                label: 'Slots',
                value: snap.slotsTotal != null
                    ? '${snap.slotsOccupied ?? 0} / ${snap.slotsTotal}'
                    : '—',
                icon: Icons.view_module_outlined,
                color: StrustTheme.warning,
              ),
              _MetricTile(
                label: 'RAM',
                value: snap.ramUsedGiB != null && snap.ramTotalGiB != null
                    ? '${snap.ramUsedGiB!.toStringAsFixed(1)} / ${snap.ramTotalGiB!.toStringAsFixed(0)} G'
                    : '—',
                icon: Icons.memory,
                color: const Color(0xFFA78BFA),
              ),
            ],
          ),
          if (snap.topologyMode != null || snap.gpuCount != null) ...[
            const SizedBox(height: 10),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Row(
                  children: [
                    const Icon(
                      Icons.hub_outlined,
                      size: 18,
                      color: StrustTheme.textSecondary,
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(
                        [
                          if (snap.modelName != null) snap.modelName!,
                          if (snap.topologyMode != null) snap.topologyMode!,
                          if (snap.gpuCount != null) '${snap.gpuCount} GPU',
                        ].join(' · '),
                        style: const TextStyle(
                          fontSize: 12.5,
                          fontFamily: 'monospace',
                          color: StrustTheme.textSecondary,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ],
          if (snap.slots.isNotEmpty) ...[
            const SizedBox(height: 12),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Text(
                      'Active Slots',
                      style: TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                    ),
                    const SizedBox(height: 8),
                    for (final s in snap.slots.take(8))
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 3),
                        child: Row(
                          children: [
                            Text(
                              '#${s.slot}',
                              style: const TextStyle(
                                fontFamily: 'monospace',
                                fontSize: 12,
                                color: StrustTheme.textMuted,
                              ),
                            ),
                            const SizedBox(width: 8),
                            Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 6,
                                vertical: 2,
                              ),
                              decoration: BoxDecoration(
                                color: s.state == 'idle'
                                    ? StrustTheme.surfaceElevated
                                    : StrustTheme.accentSoft,
                                borderRadius: BorderRadius.circular(6),
                              ),
                              child: Text(
                                s.state,
                                style: TextStyle(
                                  fontSize: 11,
                                  color: s.state == 'idle'
                                      ? StrustTheme.textMuted
                                      : StrustTheme.accent,
                                ),
                              ),
                            ),
                            const Spacer(),
                            if (s.generated != null)
                              Text(
                                '${s.generated} tok',
                                style: const TextStyle(
                                  fontSize: 11.5,
                                  fontFamily: 'monospace',
                                  color: StrustTheme.textSecondary,
                                ),
                              ),
                            if (s.tokS != null) ...[
                              const SizedBox(width: 8),
                              Text(
                                '${s.tokS!.toStringAsFixed(1)} t/s',
                                style: const TextStyle(
                                  fontSize: 11.5,
                                  fontFamily: 'monospace',
                                  color: StrustTheme.success,
                                ),
                              ),
                            ],
                          ],
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ],
        ],

        // Recent activity
        if (widget.activity.isNotEmpty) ...[
          const SizedBox(height: 16),
          Text(
            'Recent Activity',
            style: Theme.of(context).textTheme.titleMedium?.copyWith(
                  fontWeight: FontWeight.w600,
                ),
          ),
          const SizedBox(height: 8),
          Card(
            child: Column(
              children: [
                for (var i = 0; i < widget.activity.take(8).length; i++) ...[
                  if (i > 0) const Divider(height: 1),
                  ListTile(
                    dense: true,
                    leading: const Icon(
                      Icons.history,
                      size: 16,
                      color: StrustTheme.textMuted,
                    ),
                    title: Text(
                      widget.activity[i].event,
                      style: const TextStyle(fontSize: 12.5),
                    ),
                    subtitle: Text(
                      '${widget.activity[i].requestId} · ${widget.activity[i].at}',
                      style: const TextStyle(
                        fontSize: 11,
                        fontFamily: 'monospace',
                        color: StrustTheme.textMuted,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: widget.activity[i].outcome != null
                        ? Text(
                            widget.activity[i].outcome!,
                            style: const TextStyle(
                              fontSize: 11,
                              color: StrustTheme.textSecondary,
                            ),
                          )
                        : null,
                  ),
                ],
              ],
            ),
          ),
        ],

        const SizedBox(height: 20),

        // Multi-user speed estimator (matching `strata estimate`)
        Text(
          'Multi-user speed estimate',
          style: Theme.of(context).textTheme.titleMedium?.copyWith(
                fontWeight: FontWeight.w600,
              ),
        ),
        const SizedBox(height: 8),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  '1-user baseline: ${_baseTokS.toStringAsFixed(1)} tok/s',
                  style: const TextStyle(fontSize: 13),
                ),
                Slider(
                  value: _baseTokS,
                  min: 10,
                  max: 250,
                  divisions: 48,
                  onChanged: (v) => setState(() => _baseTokS = v),
                ),
                Text(
                  'GPU usage limit: ${_gpuLimit.round()}%',
                  style: const TextStyle(fontSize: 13),
                ),
                Slider(
                  value: _gpuLimit,
                  min: 25,
                  max: 100,
                  divisions: 15,
                  onChanged: (v) => setState(() => _gpuLimit = v),
                ),
                SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: DataTable(
                    columnSpacing: 22,
                    horizontalMargin: 8,
                    columns: const [
                      DataColumn(label: Text('Users')),
                      DataColumn(label: Text('Per User')),
                      DataColumn(label: Text('Total')),
                      DataColumn(label: Text('Gain')),
                    ],
                    rows: rows
                        .map(
                          (r) => DataRow(
                            cells: [
                              DataCell(Text('${r.users}')),
                              DataCell(
                                Text('${r.perUserTokS.toStringAsFixed(1)} t/s'),
                              ),
                              DataCell(
                                Text('${r.totalTokS.toStringAsFixed(1)} t/s'),
                              ),
                              DataCell(
                                Text('${r.batchGain.toStringAsFixed(2)}x'),
                              ),
                            ],
                          ),
                        )
                        .toList(),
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

class _MetricTile extends StatelessWidget {
  final String label;
  final String value;
  final IconData icon;
  final Color color;

  const _MetricTile({
    required this.label,
    required this.value,
    required this.icon,
    required this.color,
  });

  @override
  Widget build(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Row(
              children: [
                Icon(icon, size: 15, color: color),
                const SizedBox(width: 6),
                Text(
                  label,
                  style: const TextStyle(
                    fontSize: 12,
                    color: StrustTheme.textSecondary,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              value,
              style: const TextStyle(
                fontSize: 16,
                fontWeight: FontWeight.w700,
                fontFamily: 'monospace',
              ),
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ),
      ),
    );
  }
}
