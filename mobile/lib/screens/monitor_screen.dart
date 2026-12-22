import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/pairing.dart';
import '../models/telemetry.dart';
import '../theme/strust_theme.dart';
import '../widgets/m3e_widgets.dart';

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
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    final successColor = StrustTheme.success(scheme);
    final isDark = scheme.brightness == Brightness.dark;
    final secondaryTileBg =
        isDark ? scheme.surfaceContainerHigh : scheme.surfaceContainer;
    final snap = widget.telemetry;
    final rows = estimateMultiUserSpeed(
      baseTokS: snap?.decodeTokS != null && snap!.decodeTokS! > 1
          ? snap.decodeTokS!
          : _baseTokS,
      gpuUsageLimitPercent: _gpuLimit.round(),
    );
    final bottomInset = MediaQuery.paddingOf(context).bottom + 24;

    return ListView(
      padding: EdgeInsets.only(bottom: bottomInset),
      children: [
        M3ePageHeader(
          title: l10n.liveTelemetry,
          trailing: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              FilterChip(
                label: Text(l10n.autoChip(widget.refreshSeconds)),
                selected: widget.autoRefresh,
                onSelected: widget.onAutoRefreshChanged,
                visualDensity: VisualDensity.compact,
              ),
              const SizedBox(width: 4),
              IconButton.filledTonal(
                tooltip: l10n.refreshNow,
                icon: const Icon(Icons.refresh, size: 20),
                onPressed: widget.onRefreshNow,
              ),
            ],
          ),
        ),

        if (!widget.isConnected)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
            child: Material(
              color: secondaryTileBg,
              borderRadius: BorderRadius.circular(24),
              child: Padding(
                padding: const EdgeInsets.all(18),
                child: Text(
                  l10n.monitorConnectHint,
                  style: TextStyle(
                    color: scheme.onSurfaceVariant,
                    fontSize: 13.5,
                    height: 1.4,
                  ),
                ),
              ),
            ),
          )
        else if (widget.telemetryError != null && snap == null)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
            child: Material(
              color: scheme.errorContainer,
              borderRadius: BorderRadius.circular(24),
              child: Padding(
                padding: const EdgeInsets.all(18),
                child: Text(
                  l10n.telemetryUnavailable(widget.telemetryError!),
                  style: TextStyle(
                    color: scheme.onErrorContainer,
                    fontSize: 13.5,
                  ),
                ),
              ),
            ),
          )
        else if (snap != null) ...[
          // Expressive Hero Tonal Tiles for Decode & Prefill tok/s
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 6, 16, 0),
            child: Row(
              children: [
                Expanded(
                  child: _HeroMetricTile(
                    label: l10n.decodeLabel,
                    value: snap.decodeTokS != null
                        ? '${snap.decodeTokS!.toStringAsFixed(1)} t/s'
                        : '—',
                    icon: Icons.speed,
                    bg: scheme.primaryContainer,
                    fg: scheme.onPrimaryContainer,
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: _HeroMetricTile(
                    label: l10n.prefillLabel,
                    value: snap.prefillTokS != null
                        ? '${snap.prefillTokS!.toStringAsFixed(0)} t/s'
                        : '—',
                    icon: Icons.flash_on,
                    bg: scheme.tertiaryContainer,
                    fg: scheme.onTertiaryContainer,
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 10),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: Row(
              children: [
                Expanded(
                  child: _CompactMetricTile(
                    label: l10n.slotsLabel,
                    value: snap.slotsTotal != null
                        ? '${snap.slotsOccupied ?? 0} / ${snap.slotsTotal}'
                        : '—',
                    icon: Icons.view_module_outlined,
                    bg: scheme.secondaryContainer,
                    fg: scheme.onSecondaryContainer,
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: _CompactMetricTile(
                    label: l10n.ramLabel,
                    value: snap.ramUsedGiB != null && snap.ramTotalGiB != null
                        ? '${snap.ramUsedGiB!.toStringAsFixed(1)} / ${snap.ramTotalGiB!.toStringAsFixed(0)} G'
                        : '—',
                    icon: Icons.memory,
                    bg: secondaryTileBg,
                    fg: scheme.onSurface,
                  ),
                ),
              ],
            ),
          ),

          if (snap.gpuName != null ||
              snap.vramBudgetMiB != null ||
              snap.expertsTotal != null ||
              snap.topologyMode != null ||
              snap.gpuCount != null) ...[
            M3eSectionHeader(title: l10n.gpuCardTitle),
            M3eGroupedList(
              items: [
                if (snap.gpuName != null || snap.gpuArch != null)
                  M3eGroupedTile(
                    leading: Icon(Icons.developer_board, color: scheme.primary),
                    title: Text(snap.gpuName ?? l10n.gpuCardTitle),
                    subtitle: Text(
                      [
                        if (snap.vramUsedMiB != null &&
                            snap.vramBudgetMiB != null &&
                            snap.vramBudgetMiB! > 0)
                          'VRAM: ${snap.vramUsedMiB} / ${snap.vramBudgetMiB} MiB',
                        if (snap.expertsOnGpu != null &&
                            snap.expertsTotal != null &&
                            snap.expertsTotal! > 0)
                          l10n.expertsSummary(
                            snap.expertsOnGpu!,
                            snap.expertsTotal!,
                          ),
                        if (snap.gpuUsageLimit != null)
                          l10n.gpuUsageLimit(snap.gpuUsageLimit!),
                      ].join(' · '),
                      style: const TextStyle(
                        fontSize: 12,
                        fontFamily: 'monospace',
                      ),
                    ),
                    trailing: snap.gpuArch != null && snap.gpuArch!.isNotEmpty
                        ? Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10,
                              vertical: 4,
                            ),
                            decoration: BoxDecoration(
                              color: scheme.secondaryContainer,
                              borderRadius: BorderRadius.circular(14),
                            ),
                            child: Text(
                              snap.gpuArch!,
                              style: TextStyle(
                                fontSize: 11,
                                fontFamily: 'monospace',
                                fontWeight: FontWeight.w700,
                                color: scheme.onSecondaryContainer,
                              ),
                            ),
                          )
                        : null,
                  ),
                if (snap.topologyMode != null || snap.gpuCount != null)
                  M3eGroupedTile(
                    leading: const Icon(Icons.hub_outlined),
                    title: Text(
                      [
                        if (snap.modelName != null) snap.modelName!,
                        if (snap.topologyMode != null) snap.topologyMode!,
                        if (snap.gpuCount != null) '${snap.gpuCount} GPU',
                      ].join(' · '),
                      style: const TextStyle(
                        fontSize: 13,
                        fontFamily: 'monospace',
                      ),
                    ),
                  ),
              ],
            ),
          ],

          if (snap.slots.isNotEmpty) ...[
            M3eSectionHeader(title: l10n.activeSlots),
            M3eGroupedList(
              items: [
                for (final s in snap.slots.take(8))
                  M3eGroupedTile(
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 16,
                      vertical: 11,
                    ),
                    leading: Text(
                      '#${s.slot}',
                      style: TextStyle(
                        fontFamily: 'monospace',
                        fontWeight: FontWeight.w700,
                        color: scheme.onSurfaceVariant,
                      ),
                    ),
                    title: Row(
                      children: [
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 9,
                            vertical: 3,
                          ),
                          decoration: BoxDecoration(
                            color: s.state == 'idle'
                                ? scheme.surfaceContainerHighest
                                : scheme.secondaryContainer,
                            borderRadius: BorderRadius.circular(12),
                          ),
                          child: Text(
                            s.state,
                            style: TextStyle(
                              fontSize: 11.5,
                              fontWeight: FontWeight.w600,
                              color: s.state == 'idle'
                                  ? scheme.onSurfaceVariant
                                  : scheme.onSecondaryContainer,
                            ),
                          ),
                        ),
                      ],
                    ),
                    trailing: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        if (s.generated != null)
                          Text(
                            '${s.generated} tok',
                            style: TextStyle(
                              fontSize: 12,
                              fontFamily: 'monospace',
                              color: scheme.onSurfaceVariant,
                            ),
                          ),
                        if (s.tokS != null) ...[
                          const SizedBox(width: 10),
                          Text(
                            '${s.tokS!.toStringAsFixed(1)} t/s',
                            style: TextStyle(
                              fontSize: 12,
                              fontFamily: 'monospace',
                              fontWeight: FontWeight.w700,
                              color: successColor,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
              ],
            ),
          ],
        ],

        // Recent activity
        if (widget.activity.isNotEmpty) ...[
          M3eSectionHeader(title: l10n.recentActivity),
          M3eGroupedList(
            items: [
              for (final ev in widget.activity.take(8))
                M3eGroupedTile(
                  leading: const Icon(Icons.history, size: 18),
                  title: Text(ev.event, style: const TextStyle(fontSize: 13.5)),
                  subtitle: Text(
                    '${ev.requestId} · ${ev.at}',
                    style: const TextStyle(
                      fontSize: 11,
                      fontFamily: 'monospace',
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                  trailing: ev.outcome != null
                      ? Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 8,
                            vertical: 3,
                          ),
                          decoration: BoxDecoration(
                            color: scheme.secondaryContainer,
                            borderRadius: BorderRadius.circular(10),
                          ),
                          child: Text(
                            ev.outcome!,
                            style: TextStyle(
                              fontSize: 11,
                              fontWeight: FontWeight.w600,
                              color: scheme.onSecondaryContainer,
                            ),
                          ),
                        )
                      : null,
                ),
            ],
          ),
        ],

        // Multi-user speed estimator
        M3eSectionHeader(title: l10n.speedEstimatorTitle),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    l10n.baselineSpeed(_baseTokS),
                    style: const TextStyle(
                      fontSize: 13.5,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                  Slider(
                    value: _baseTokS,
                    min: 10,
                    max: 250,
                    divisions: 48,
                    onChanged: (v) => setState(() => _baseTokS = v),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    l10n.gpuUsageLimit(_gpuLimit.round()),
                    style: const TextStyle(
                      fontSize: 13.5,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                  Slider(
                    value: _gpuLimit,
                    min: 25,
                    max: 100,
                    divisions: 15,
                    onChanged: (v) => setState(() => _gpuLimit = v),
                  ),
                  const SizedBox(height: 4),
                  SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: DataTable(
                      columnSpacing: 22,
                      horizontalMargin: 8,
                      columns: [
                        DataColumn(label: Text(l10n.colUsers)),
                        DataColumn(label: Text(l10n.colPerUser)),
                        DataColumn(label: Text(l10n.colTotal)),
                        DataColumn(label: Text(l10n.colGain)),
                      ],
                      rows: rows
                          .map(
                            (r) => DataRow(
                              cells: [
                                DataCell(Text('${r.users}')),
                                DataCell(
                                  Text(
                                    '${r.perUserTokS.toStringAsFixed(1)} t/s',
                                  ),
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
          ],
        ),
      ],
    );
  }
}

class _HeroMetricTile extends StatelessWidget {
  final String label;
  final String value;
  final IconData icon;
  final Color bg;
  final Color fg;

  const _HeroMetricTile({
    required this.label,
    required this.value,
    required this.icon,
    required this.bg,
    required this.fg,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(28),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(18, 16, 18, 18),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(icon, size: 17, color: fg.withValues(alpha: 0.85)),
                const SizedBox(width: 6),
                Flexible(
                  child: Text(
                    label,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 12.5,
                      fontWeight: FontWeight.w600,
                      color: fg.withValues(alpha: 0.85),
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            FittedBox(
              fit: BoxFit.scaleDown,
              alignment: Alignment.centerLeft,
              child: Text(
                value,
                style: TextStyle(
                  fontSize: 28,
                  fontWeight: FontWeight.w800,
                  letterSpacing: -0.6,
                  fontFeatures: const [FontFeature.tabularFigures()],
                  color: fg,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _CompactMetricTile extends StatelessWidget {
  final String label;
  final String value;
  final IconData icon;
  final Color bg;
  final Color fg;

  const _CompactMetricTile({
    required this.label,
    required this.value,
    required this.icon,
    required this.bg,
    required this.fg,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(24),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(icon, size: 15, color: fg.withValues(alpha: 0.8)),
                const SizedBox(width: 6),
                Text(
                  label,
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w600,
                    color: fg.withValues(alpha: 0.8),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              value,
              style: TextStyle(
                fontSize: 17,
                fontWeight: FontWeight.w700,
                fontFeatures: const [FontFeature.tabularFigures()],
                color: fg,
              ),
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ),
      ),
    );
  }
}
