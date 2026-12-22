import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';
import '../models/pairing.dart';
import '../services/lan_discovery.dart';
import '../theme/strust_theme.dart';
import '../widgets/m3e_widgets.dart';
import 'qr_scanner_screen.dart';

class ConnectScreen extends StatefulWidget {
  final PairingConfig config;
  final List<SavedServer> savedServers;
  final String? activeServerId;
  final List<String> models;
  final List<DiscoveredHost> discoveredHosts;
  final bool isScanning;
  final String statusText;
  final bool isConnected;
  final bool isBusy;
  final int? latencyMs;
  final bool hasTelemetry;
  final VoidCallback onScanLan;
  final ValueChanged<PairingConfig> onConnect;
  final void Function(PairingConfig config, String name) onSaveServer;
  final ValueChanged<SavedServer> onSelectServer;
  final ValueChanged<String> onDeleteServer;
  final ValueChanged<String> onSelectModel;

  const ConnectScreen({
    super.key,
    required this.config,
    required this.savedServers,
    required this.activeServerId,
    required this.models,
    this.discoveredHosts = const [],
    this.isScanning = false,
    required this.statusText,
    required this.isConnected,
    required this.isBusy,
    required this.latencyMs,
    required this.hasTelemetry,
    required this.onScanLan,
    required this.onConnect,
    required this.onSaveServer,
    required this.onSelectServer,
    required this.onDeleteServer,
    required this.onSelectModel,
  });

  @override
  State<ConnectScreen> createState() => _ConnectScreenState();
}

class _ConnectScreenState extends State<ConnectScreen> {
  final _qrCtrl = TextEditingController();
  late final TextEditingController _nameCtrl;
  late final TextEditingController _urlCtrl;
  late final TextEditingController _keyCtrl;

  @override
  void initState() {
    super.initState();
    _nameCtrl = TextEditingController();
    _urlCtrl = TextEditingController(text: widget.config.url);
    _keyCtrl = TextEditingController(text: widget.config.apiKey ?? '');
  }

  @override
  void didUpdateWidget(covariant ConnectScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.config.url != widget.config.url) {
      _urlCtrl.text = widget.config.url;
    }
    if (oldWidget.config.apiKey != widget.config.apiKey) {
      _keyCtrl.text = widget.config.apiKey ?? '';
    }
  }

  @override
  void dispose() {
    _qrCtrl.dispose();
    _nameCtrl.dispose();
    _urlCtrl.dispose();
    _keyCtrl.dispose();
    super.dispose();
  }

  void _applyQr([String? overrideRaw]) {
    final raw = overrideRaw ?? _qrCtrl.text;
    final parsed = PairingConfig.parse(raw);
    if (parsed == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(context.l10n.invalidQrPayload)),
      );
      return;
    }
    _qrCtrl.text = raw;
    _urlCtrl.text = parsed.url;
    _keyCtrl.text = parsed.apiKey ?? '';
    widget.onConnect(parsed);
  }

  Future<void> _openQrScanner() async {
    final scanned = await Navigator.of(context).push<String>(
      MaterialPageRoute(builder: (_) => const QrScannerScreen()),
    );
    if (!mounted || scanned == null || scanned.trim().isEmpty) return;
    _applyQr(scanned);
  }

  PairingConfig _buildManualConfig() {
    return PairingConfig(
      url: PairingConfig.normalizeUrl(_urlCtrl.text),
      model: widget.config.model,
      apiKey: _keyCtrl.text.trim().isEmpty ? null : _keyCtrl.text.trim(),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    final successColor = StrustTheme.success(scheme);
    final warningColor = StrustTheme.warning(scheme);
    final bottomInset = MediaQuery.paddingOf(context).bottom + 24;

    return ListView(
      padding: EdgeInsets.only(bottom: bottomInset),
      children: [
        M3ePageHeader(title: l10n.connectPageTitle),

        // Expressive status hero container
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
          child: Material(
            color: widget.isConnected
                ? scheme.primaryContainer
                : scheme.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(28),
            clipBehavior: Clip.antiAlias,
            child: Padding(
              padding: const EdgeInsets.all(18),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Container(
                        width: 11,
                        height: 11,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          color: widget.isConnected
                              ? successColor
                              : scheme.onSurfaceVariant,
                        ),
                      ),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              widget.statusText,
                              style: TextStyle(
                                fontWeight: FontWeight.w700,
                                fontSize: 15,
                                color: widget.isConnected
                                    ? scheme.onPrimaryContainer
                                    : scheme.onSurface,
                              ),
                            ),
                            const SizedBox(height: 2),
                            Text(
                              widget.config.url,
                              style: TextStyle(
                                fontSize: 12.5,
                                fontFamily: 'monospace',
                                color: widget.isConnected
                                    ? scheme.onPrimaryContainer
                                        .withValues(alpha: 0.8)
                                    : scheme.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ),
                      if (widget.latencyMs != null)
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 5,
                          ),
                          decoration: BoxDecoration(
                            color: scheme.surface.withValues(alpha: 0.45),
                            borderRadius: BorderRadius.circular(20),
                          ),
                          child: Text(
                            '${widget.latencyMs} ms',
                            style: TextStyle(
                              fontSize: 11.5,
                              fontFamily: 'monospace',
                              fontWeight: FontWeight.w700,
                              color: widget.isConnected
                                  ? scheme.onPrimaryContainer
                                  : successColor,
                            ),
                          ),
                        ),
                    ],
                  ),
                  if (widget.isConnected) ...[
                    const SizedBox(height: 12),
                    Wrap(
                      spacing: 8,
                      runSpacing: 6,
                      children: [
                        _StatusPill(
                          icon: Icons.layers_outlined,
                          label: l10n.modelsCountChip(widget.models.length),
                          bg: scheme.surface.withValues(alpha: 0.45),
                          fg: scheme.onPrimaryContainer,
                        ),
                        _StatusPill(
                          icon: widget.hasTelemetry
                              ? Icons.monitor_heart_outlined
                              : Icons.info_outline,
                          label: widget.hasTelemetry
                              ? l10n.telemetryActive
                              : l10n.openAiOnly,
                          bg: scheme.surface.withValues(alpha: 0.45),
                          fg: scheme.onPrimaryContainer,
                        ),
                      ],
                    ),
                  ],
                ],
              ),
            ),
          ),
        ),

        // Nearby LAN host discovery
        M3eSectionHeader(
          title: l10n.nearbyHostsTitle,
          trailing: FilledButton.tonalIcon(
            style: FilledButton.styleFrom(
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            ),
            onPressed: widget.isScanning ? null : widget.onScanLan,
            icon: widget.isScanning
                ? const SizedBox(
                    width: 14,
                    height: 14,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : const Icon(Icons.search, size: 16),
            label: Text(
              widget.isScanning ? l10n.scanningNetwork : l10n.scanNetwork,
              style: const TextStyle(fontSize: 12),
            ),
          ),
        ),
        M3eGroupedList(
          items: [
            if (widget.discoveredHosts.isEmpty)
              Padding(
                padding: const EdgeInsets.all(16),
                child: Text(
                  l10n.noHostsFound,
                  style: TextStyle(
                    fontSize: 13,
                    color: scheme.onSurfaceVariant,
                    height: 1.4,
                  ),
                ),
              )
            else
              for (final host in widget.discoveredHosts)
                M3eGroupedTile(
                  leading: Icon(
                    host.source == 'udp' ? Icons.wifi_tethering : Icons.lan,
                    color: successColor,
                  ),
                  title: Row(
                    children: [
                      Flexible(
                        child: Text(
                          host.displayName,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      if (host.backend.isNotEmpty) ...[
                        const SizedBox(width: 8),
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 7,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: scheme.secondaryContainer,
                            borderRadius: BorderRadius.circular(10),
                          ),
                          child: Text(
                            host.backend,
                            style: TextStyle(
                              fontSize: 10.5,
                              fontFamily: 'monospace',
                              fontWeight: FontWeight.w600,
                              color: scheme.onSecondaryContainer,
                            ),
                          ),
                        ),
                      ],
                      if (host.authRequired) ...[
                        const SizedBox(width: 6),
                        Icon(
                          Icons.lock_outline,
                          size: 14,
                          color: warningColor,
                        ),
                      ],
                    ],
                  ),
                  subtitle: Text(
                    [
                      host.url,
                      if (host.model.isNotEmpty) host.model,
                      '${host.latencyMs}ms',
                    ].join(' · '),
                    style: TextStyle(
                      fontSize: 11.5,
                      fontFamily: 'monospace',
                      color: scheme.onSurfaceVariant,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                  trailing: FilledButton.tonal(
                    style: FilledButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                      padding: const EdgeInsets.symmetric(horizontal: 12),
                    ),
                    onPressed: widget.isBusy
                        ? null
                        : () {
                            _urlCtrl.text = host.url;
                            widget.onConnect(
                              PairingConfig(
                                url: host.url,
                                model: host.model.isNotEmpty
                                    ? host.model
                                    : widget.config.model,
                                apiKey: _keyCtrl.text.trim().isEmpty
                                    ? null
                                    : _keyCtrl.text.trim(),
                              ),
                            );
                          },
                    child: Text(
                      l10n.connectAction,
                      style: const TextStyle(fontSize: 12),
                    ),
                  ),
                ),
          ],
        ),

        // QR pairing section
        M3eSectionHeader(title: l10n.pairWithQrTitle),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    l10n.pairWithQrHint,
                    style: TextStyle(
                      fontSize: 13,
                      color: scheme.onSurfaceVariant,
                      height: 1.4,
                    ),
                  ),
                  const SizedBox(height: 12),
                  FilledButton.icon(
                    onPressed: widget.isBusy ? null : _openQrScanner,
                    icon: const Icon(Icons.camera_alt_outlined),
                    label: Text(l10n.scanQrCamera),
                  ),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  TextField(
                    controller: _qrCtrl,
                    maxLines: 3,
                    decoration: InputDecoration(
                      hintText: l10n.pasteHint,
                    ),
                  ),
                  const SizedBox(height: 12),
                  FilledButton.tonalIcon(
                    onPressed: widget.isBusy ? null : () => _applyQr(),
                    icon: const Icon(Icons.qr_code_2),
                    label: Text(l10n.pairAndConnect),
                  ),
                ],
              ),
            ),
          ],
        ),

        // Manual connection section
        M3eSectionHeader(title: l10n.manualServerTitle),
        M3eGroupedList(
          items: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  TextField(
                    controller: _nameCtrl,
                    decoration: InputDecoration(
                      labelText: l10n.labelOptional,
                      hintText: 'Home RX 9060 XT',
                    ),
                  ),
                  const SizedBox(height: 10),
                  TextField(
                    controller: _urlCtrl,
                    decoration: InputDecoration(
                      labelText: l10n.serverUrlLabel,
                      hintText: 'http://192.168.1.10:8080',
                    ),
                  ),
                  const SizedBox(height: 10),
                  TextField(
                    controller: _keyCtrl,
                    obscureText: true,
                    decoration: InputDecoration(
                      labelText: l10n.apiKeyOptional,
                    ),
                  ),
                  const SizedBox(height: 14),
                  Row(
                    children: [
                      Expanded(
                        child: FilledButton.icon(
                          onPressed: widget.isBusy
                              ? null
                              : () => widget.onConnect(_buildManualConfig()),
                          icon: const Icon(Icons.wifi_tethering),
                          label: Text(l10n.testAndConnect),
                        ),
                      ),
                      const SizedBox(width: 8),
                      FilledButton.tonalIcon(
                        onPressed: widget.isBusy
                            ? null
                            : () {
                                final cfg = _buildManualConfig();
                                if (cfg.url.isEmpty) return;
                                final label = _nameCtrl.text.trim().isEmpty
                                    ? (Uri.tryParse(cfg.url)?.host ?? cfg.url)
                                    : _nameCtrl.text.trim();
                                widget.onSaveServer(cfg, label);
                                _nameCtrl.clear();
                              },
                        icon: const Icon(Icons.bookmark_add_outlined),
                        label: Text(l10n.save),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),

        // Served models section
        if (widget.models.isNotEmpty) ...[
          M3eSectionHeader(title: l10n.servedModels),
          M3eGroupedList(
            items: [
              for (final m in widget.models)
                M3eGroupedTile(
                  selected: m == widget.config.model,
                  leading: Icon(
                    m == widget.config.model
                        ? Icons.radio_button_checked
                        : Icons.radio_button_off,
                    color: m == widget.config.model
                        ? scheme.onSecondaryContainer
                        : scheme.onSurfaceVariant,
                  ),
                  title: Text(
                    m,
                    style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 13,
                    ),
                  ),
                  onTap: () => widget.onSelectModel(m),
                ),
            ],
          ),
        ],

        // Saved servers section
        if (widget.savedServers.isNotEmpty) ...[
          M3eSectionHeader(title: l10n.savedServers),
          M3eGroupedList(
            items: [
              for (final s in widget.savedServers)
                M3eGroupedTile(
                  selected: s.id == widget.activeServerId,
                  leading: Icon(
                    s.id == widget.activeServerId
                        ? Icons.cloud_done
                        : Icons.cloud_outlined,
                  ),
                  title: Text(s.name),
                  subtitle: Text(
                    s.url,
                    style: const TextStyle(
                      fontSize: 11.5,
                      fontFamily: 'monospace',
                    ),
                  ),
                  trailing: IconButton(
                    icon: const Icon(Icons.delete_outline, size: 19),
                    onPressed: () => widget.onDeleteServer(s.id),
                  ),
                  onTap: () => widget.onSelectServer(s),
                ),
            ],
          ),
        ],
      ],
    );
  }
}

class _StatusPill extends StatelessWidget {
  final IconData icon;
  final String label;
  final Color bg;
  final Color fg;

  const _StatusPill({
    required this.icon,
    required this.label,
    required this.bg,
    required this.fg,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(20),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 14, color: fg),
          const SizedBox(width: 6),
          Text(
            label,
            style: TextStyle(
              fontSize: 12,
              fontWeight: FontWeight.w600,
              color: fg,
            ),
          ),
        ],
      ),
    );
  }
}
