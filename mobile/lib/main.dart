import 'package:flutter/material.dart';

import 'models/pairing.dart';
import 'services/strust_client.dart';

void main() {
  runApp(const StrustApp());
}

class StrustApp extends StatelessWidget {
  const StrustApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Strust',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        useMaterial3: true,
        brightness: Brightness.dark,
        colorSchemeSeed: const Color(0xFF4F8EF7),
      ),
      home: const HomeShell(),
    );
  }
}

class HomeShell extends StatefulWidget {
  const HomeShell({super.key});

  @override
  State<HomeShell> createState() => _HomeShellState();
}

class _HomeShellState extends State<HomeShell> {
  int _tab = 0;
  PairingConfig _config = const PairingConfig(
    url: 'http://192.168.1.10:8080',
    model: 'minicpm5-15b',
  );
  List<String> _models = const [];
  String _statusText = 'Not connected yet';
  bool _busy = false;
  final List<ChatMessage> _messages = [];

  final _qrCtrl = TextEditingController();
  final _urlCtrl = TextEditingController(text: 'http://192.168.1.10:8080');
  final _keyCtrl = TextEditingController();
  final _promptCtrl = TextEditingController();
  double _baseTokS = 88.4;
  double _gpuLimit = 85;

  @override
  void dispose() {
    _qrCtrl.dispose();
    _urlCtrl.dispose();
    _keyCtrl.dispose();
    _promptCtrl.dispose();
    super.dispose();
  }

  Future<void> _connect(PairingConfig cfg) async {
    setState(() {
      _busy = true;
      _config = cfg;
      _urlCtrl.text = cfg.url;
      _keyCtrl.text = cfg.apiKey ?? '';
      _statusText = 'Connecting to ${cfg.url}...';
    });
    try {
      final models = await StrustClient(cfg).fetchModels();
      setState(() {
        _models = models;
        if (models.isNotEmpty &&
            (cfg.model == null || !models.contains(cfg.model))) {
          _config = PairingConfig(
            url: cfg.url,
            model: models.first,
            apiKey: cfg.apiKey,
          );
        }
        _statusText = 'Connected · ${models.length} model(s)';
      });
    } catch (e) {
      setState(() => _statusText = 'Connection failed: $e');
    } finally {
      setState(() => _busy = false);
    }
  }

  void _applyQrPayload() {
    final parsed = PairingConfig.parse(_qrCtrl.text);
    if (parsed == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('Invalid QR payload. Paste the JSON or URL from `strata qr`.'),
        ),
      );
      return;
    }
    _connect(parsed);
    setState(() => _tab = 0);
  }

  Future<void> _sendMessage() async {
    final text = _promptCtrl.text.trim();
    if (text.isEmpty || _busy) return;
    _promptCtrl.clear();

    final userMsg = ChatMessage(role: 'user', content: text);
    final assistantMsg = ChatMessage(role: 'assistant', content: '');
    setState(() {
      _messages.add(userMsg);
      _messages.add(assistantMsg);
      _busy = true;
    });

    final start = DateTime.now();
    try {
      final model = _config.model ?? (_models.isNotEmpty ? _models.first : 'default');
      final stream = StrustClient(_config).streamChat(
        model: model,
        messages: _messages.sublist(0, _messages.length - 1),
      );
      await for (final chunk in stream) {
        setState(() {
          assistantMsg.reasoning += chunk['reasoning'] ?? '';
          assistantMsg.content += chunk['content'] ?? '';
        });
      }
      final secs = DateTime.now().difference(start).inMilliseconds / 1000.0;
      if (secs > 0 && assistantMsg.content.isNotEmpty) {
        final approxTokens = assistantMsg.content.length / 4.0;
        setState(() => assistantMsg.decodeTokS = approxTokens / secs);
      }
    } catch (e) {
      setState(() => assistantMsg.content = 'Error: $e');
    } finally {
      setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final pages = [_buildChatTab(), _buildConnectTab(), _buildSpeedTab()];
    return Scaffold(
      appBar: AppBar(
        title: const Text('Strust'),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: Chip(
              label: Text(
                _config.model ?? 'no model',
                style: const TextStyle(fontSize: 12),
              ),
            ),
          ),
        ],
      ),
      body: pages[_tab],
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tab,
        onDestinationSelected: (i) => setState(() => _tab = i),
        destinations: const [
          NavigationDestination(icon: Icon(Icons.chat_bubble_outline), label: 'Chat'),
          NavigationDestination(icon: Icon(Icons.qr_code_2), label: 'Connect'),
          NavigationDestination(icon: Icon(Icons.speed), label: 'Speed'),
        ],
      ),
    );
  }

  Widget _buildChatTab() {
    return Column(
      children: [
        Expanded(
          child: _messages.isEmpty
              ? const Center(
                  child: Text(
                    'Pair with `strata qr` on the Connect tab and start chatting.',
                    textAlign: TextAlign.center,
                  ),
                )
              : ListView.builder(
                  padding: const EdgeInsets.all(12),
                  itemCount: _messages.length,
                  itemBuilder: (context, i) {
                    final m = _messages[i];
                    final isUser = m.role == 'user';
                    return Align(
                      alignment:
                          isUser ? Alignment.centerRight : Alignment.centerLeft,
                      child: Card(
                        margin: const EdgeInsets.symmetric(vertical: 6),
                        child: Padding(
                          padding: const EdgeInsets.all(12),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              if (m.reasoning.isNotEmpty)
                                ExpansionTile(
                                  dense: true,
                                  tilePadding: EdgeInsets.zero,
                                  title: const Text('Thinking', style: TextStyle(fontSize: 12)),
                                  children: [
                                    Text(m.reasoning, style: const TextStyle(fontSize: 12)),
                                  ],
                                ),
                              SelectableText(m.content.isEmpty ? '...' : m.content),
                              if (m.decodeTokS != null)
                                Padding(
                                  padding: const EdgeInsets.only(top: 4),
                                  child: Text(
                                    '~${m.decodeTokS!.toStringAsFixed(1)} tok/s',
                                    style: Theme.of(context).textTheme.bodySmall,
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
                    );
                  },
                ),
        ),
        SafeArea(
          child: Padding(
            padding: const EdgeInsets.all(8),
            child: Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _promptCtrl,
                    decoration: const InputDecoration(
                      hintText: 'Message Strust...',
                      border: OutlineInputBorder(),
                      isDense: true,
                    ),
                    onSubmitted: (_) => _sendMessage(),
                  ),
                ),
                const SizedBox(width: 8),
                IconButton.filled(
                  onPressed: _busy ? null : _sendMessage,
                  icon: const Icon(Icons.send),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildConnectTab() {
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        Text('Pair with QR payload', style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        TextField(
          controller: _qrCtrl,
          maxLines: 3,
          decoration: const InputDecoration(
            hintText: 'Paste JSON payload or URL from `strata qr`',
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 8),
        FilledButton.icon(
          onPressed: _busy ? null : _applyQrPayload,
          icon: const Icon(Icons.qr_code_scanner),
          label: const Text('Pair & Connect'),
        ),
        const Divider(height: 32),
        Text('Manual Server Settings', style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        TextField(
          controller: _urlCtrl,
          decoration: const InputDecoration(
            labelText: 'Server URL',
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 8),
        TextField(
          controller: _keyCtrl,
          obscureText: true,
          decoration: const InputDecoration(
            labelText: 'API Key (optional)',
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 8),
        OutlinedButton(
          onPressed: _busy
              ? null
              : () => _connect(
                    PairingConfig(
                      url: PairingConfig.normalizeUrl(_urlCtrl.text),
                      model: _config.model,
                      apiKey: _keyCtrl.text.trim().isEmpty ? null : _keyCtrl.text.trim(),
                    ),
                  ),
          child: const Text('Test Connection'),
        ),
        const SizedBox(height: 12),
        Text(_statusText, style: Theme.of(context).textTheme.bodySmall),
        if (_models.isNotEmpty) ...[
          const SizedBox(height: 12),
          DropdownButtonFormField<String>(
            initialValue: _models.contains(_config.model) ? _config.model : _models.first,
            items: _models
                .map((m) => DropdownMenuItem(value: m, child: Text(m)))
                .toList(),
            onChanged: (v) {
              if (v == null) return;
              setState(() {
                _config = PairingConfig(
                  url: _config.url,
                  model: v,
                  apiKey: _config.apiKey,
                );
              });
            },
            decoration: const InputDecoration(
              labelText: 'Active Model',
              border: OutlineInputBorder(),
            ),
          ),
        ],
      ],
    );
  }

  Widget _buildSpeedTab() {
    final rows = estimateMultiUserSpeed(
      baseTokS: _baseTokS,
      gpuUsageLimitPercent: _gpuLimit.round(),
    );
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        Text(
          'Multi-user speed estimate',
          style: Theme.of(context).textTheme.titleMedium,
        ),
        const SizedBox(height: 8),
        Text('1-user baseline: ${_baseTokS.toStringAsFixed(1)} tok/s'),
        Slider(
          value: _baseTokS,
          min: 10,
          max: 250,
          divisions: 48,
          onChanged: (v) => setState(() => _baseTokS = v),
        ),
        Text('GPU usage limit: ${_gpuLimit.round()}%'),
        Slider(
          value: _gpuLimit,
          min: 25,
          max: 100,
          divisions: 15,
          onChanged: (v) => setState(() => _gpuLimit = v),
        ),
        const SizedBox(height: 12),
        Card(
          child: DataTable(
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
                      DataCell(Text('${r.perUserTokS.toStringAsFixed(1)} t/s')),
                      DataCell(Text('${r.totalTokS.toStringAsFixed(1)} t/s')),
                      DataCell(Text('${r.batchGain.toStringAsFixed(2)}x')),
                    ],
                  ),
                )
                .toList(),
          ),
        ),
      ],
    );
  }
}
