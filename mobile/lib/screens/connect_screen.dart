import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';
import '../models/pairing.dart';
import '../services/lan_discovery.dart';
import '../theme/strust_theme.dart';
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
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        // Connection status card
        Card(
          child: Padding(
            padding: const EdgeInsets.all(14),
            child: Row(
              children: [
                Container(
                  width: 10,
                  height: 10,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: widget.isConnected
                        ? StrustTheme.success
                        : StrustTheme.textMuted,
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        widget.statusText,
                        style: const TextStyle(
                          fontWeight: FontWeight.w600,
                          fontSize: 13.5,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        widget.config.url,
                        style: const TextStyle(
                          fontSize: 12,
                          fontFamily: 'monospace',
                          color: StrustTheme.textSecondary,
                        ),
                      ),
                    ],
                  ),
                ),
                if (widget.latencyMs != null)
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8,
                      vertical: 4,
                    ),
                    decoration: BoxDecoration(
                      color: StrustTheme.surfaceElevated,
                      borderRadius: BorderRadius.circular(8),
                      border: Border.all(color: StrustTheme.border),
                    ),
                    child: Text(
                      '${widget.latencyMs} ms',
                      style: const TextStyle(
                        fontSize: 11,
                        fontFamily: 'monospace',
                        color: StrustTheme.success,
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),

        if (widget.isConnected) ...[
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            children: [
              Chip(
                avatar: const Icon(Icons.layers_outlined, size: 15),
                label: Text(l10n.modelsCountChip(widget.models.length)),
              ),
              Chip(
                avatar: Icon(
                  widget.hasTelemetry
                      ? Icons.monitor_heart_outlined
                      : Icons.info_outline,
                  size: 15,
                  color: widget.hasTelemetry
                      ? StrustTheme.success
                      : StrustTheme.warning,
                ),
                label: Text(
                  widget.hasTelemetry ? l10n.telemetryActive : l10n.openAiOnly,
                ),
              ),
            ],
          ),
        ],

        const SizedBox(height: 16),

        // Nearby LAN host discovery card
        _SectionCard(
          title: l10n.nearbyHostsTitle,
          icon: Icons.radar,
          trailing: FilledButton.tonalIcon(
            style: FilledButton.styleFrom(
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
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
          children: [
            if (widget.discoveredHosts.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 4),
                child: Text(
                  l10n.noHostsFound,
                  style: const TextStyle(
                    fontSize: 12.5,
                    color: StrustTheme.textSecondary,
                    height: 1.4,
                  ),
                ),
              )
            else
              for (final host in widget.discoveredHosts)
                Container(
                  margin: const EdgeInsets.only(bottom: 8),
                  decoration: BoxDecoration(
                    color: StrustTheme.surfaceElevated,
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(color: StrustTheme.border),
                  ),
                  child: ListTile(
                    dense: true,
                    leading: Icon(
                      host.source == 'udp' ? Icons.wifi_tethering : Icons.lan,
                      color: StrustTheme.success,
                      size: 20,
                    ),
                    title: Row(
                      children: [
                        Flexible(
                          child: Text(
                            host.displayName,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(
                              fontWeight: FontWeight.w600,
                              fontSize: 13.5,
                            ),
                          ),
                        ),
                        if (host.backend.isNotEmpty) ...[
                          const SizedBox(width: 6),
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6,
                              vertical: 1,
                            ),
                            decoration: BoxDecoration(
                              color: StrustTheme.accentSoft,
                              borderRadius: BorderRadius.circular(6),
                            ),
                            child: Text(
                              host.backend,
                              style: const TextStyle(
                                fontSize: 10,
                                fontFamily: 'monospace',
                                color: StrustTheme.accent,
                              ),
                            ),
                          ),
                        ],
                        if (host.authRequired) ...[
                          const SizedBox(width: 6),
                          Icon(
                            Icons.lock_outline,
                            size: 13,
                            color: StrustTheme.warning,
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
                      style: const TextStyle(
                        fontSize: 11,
                        fontFamily: 'monospace',
                        color: StrustTheme.textSecondary,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: FilledButton.tonal(
                      style: FilledButton.styleFrom(
                        visualDensity: VisualDensity.compact,
                        padding: const EdgeInsets.symmetric(horizontal: 10),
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
                ),
          ],
        ),

        const SizedBox(height: 14),

        // QR pairing section (Camera + Paste)
        _SectionCard(
          title: l10n.pairWithQrTitle,
          icon: Icons.qr_code_scanner,
          children: [
            Text(
              l10n.pairWithQrHint,
              style: const TextStyle(
                fontSize: 12.5,
                color: StrustTheme.textSecondary,
              ),
            ),
            const SizedBox(height: 10),
            FilledButton.icon(
              onPressed: widget.isBusy ? null : _openQrScanner,
              icon: const Icon(Icons.camera_alt_outlined),
              label: Text(l10n.scanQrCamera),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: _qrCtrl,
              maxLines: 3,
              decoration: InputDecoration(
                hintText: l10n.pasteHint,
              ),
            ),
            const SizedBox(height: 10),
            OutlinedButton.icon(
              onPressed: widget.isBusy ? null : () => _applyQr(),
              icon: const Icon(Icons.qr_code_2),
              label: Text(l10n.pairAndConnect),
            ),
          ],
        ),

        const SizedBox(height: 14),

        // Manual connection section
        _SectionCard(
          title: l10n.manualServerTitle,
          icon: Icons.dns_outlined,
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
            const SizedBox(height: 12),
            Row(
              children: [
                Expanded(
                  child: FilledButton.tonalIcon(
                    onPressed: widget.isBusy
                        ? null
                        : () => widget.onConnect(_buildManualConfig()),
                    icon: const Icon(Icons.wifi_tethering),
                    label: Text(l10n.testAndConnect),
                  ),
                ),
                const SizedBox(width: 8),
                OutlinedButton.icon(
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

        // Served models section
        if (widget.models.isNotEmpty) ...[
          const SizedBox(height: 14),
          _SectionCard(
            title: l10n.servedModels,
            icon: Icons.memory,
            children: [
              for (final m in widget.models)
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  leading: Icon(
                    m == widget.config.model
                        ? Icons.radio_button_checked
                        : Icons.radio_button_off,
                    color: m == widget.config.model
                        ? StrustTheme.accent
                        : StrustTheme.textSecondary,
                    size: 18,
                  ),
                  title: Text(
                    m,
                    style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 12.5,
                    ),
                  ),
                  onTap: () => widget.onSelectModel(m),
                ),
            ],
          ),
        ],

        // Saved servers section
        if (widget.savedServers.isNotEmpty) ...[
          const SizedBox(height: 14),
          _SectionCard(
            title: l10n.savedServers,
            icon: Icons.bookmarks_outlined,
            children: [
              for (final s in widget.savedServers)
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  leading: Icon(
                    s.id == widget.activeServerId
                        ? Icons.cloud_done
                        : Icons.cloud_outlined,
                    color: s.id == widget.activeServerId
                        ? StrustTheme.accent
                        : StrustTheme.textSecondary,
                    size: 19,
                  ),
                  title: Text(s.name),
                  subtitle: Text(
                    s.url,
                    style: const TextStyle(
                      fontSize: 11.5,
                      fontFamily: 'monospace',
                      color: StrustTheme.textMuted,
                    ),
                  ),
                  trailing: IconButton(
                    icon: const Icon(Icons.delete_outline, size: 18),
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

class _SectionCard extends StatelessWidget {
  final String title;
  final IconData icon;
  final Widget? trailing;
  final List<Widget> children;

  const _SectionCard({
    required this.title,
    required this.icon,
    this.trailing,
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
                Expanded(
                  child: Text(
                    title,
                    style: const TextStyle(
                      fontSize: 14.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                ?trailing,
              ],
            ),
            const SizedBox(height: 12),
            ...children,
          ],
        ),
      ),
    );
  }
}
