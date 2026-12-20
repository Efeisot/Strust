import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'l10n/app_strings.dart';
import 'models/chat_models.dart';
import 'models/pairing.dart';
import 'models/telemetry.dart';
import 'screens/chat_screen.dart';
import 'screens/connect_screen.dart';
import 'screens/monitor_screen.dart';
import 'screens/settings_screen.dart';
import 'services/lan_discovery.dart';
import 'services/local_store.dart';
import 'services/strust_client.dart';
import 'theme/strust_theme.dart';

void main() {
  runApp(const StrustApp());
}

class StrustApp extends StatelessWidget {
  final LocalStore? store;
  final AppLanguage initialLanguage;
  final bool autoScanOnStart;

  const StrustApp({
    super.key,
    this.store,
    this.initialLanguage = AppLanguage.en,
    this.autoScanOnStart = true,
  });

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Strust',
      debugShowCheckedModeBanner: false,
      theme: StrustTheme.dark(),
      home: HomeShell(
        store: store,
        initialLanguage: initialLanguage,
        autoScanOnStart: autoScanOnStart,
      ),
    );
  }
}

class HomeShell extends StatefulWidget {
  final LocalStore? store;
  final AppLanguage initialLanguage;
  final bool autoScanOnStart;

  const HomeShell({
    super.key,
    this.store,
    this.initialLanguage = AppLanguage.en,
    this.autoScanOnStart = true,
  });

  @override
  State<HomeShell> createState() => _HomeShellState();
}

class _HomeShellState extends State<HomeShell> {
  late final LocalStore _store;
  final _discovery = LanDiscovery();
  int _tab = 0;
  late AppLanguage _language;

  PairingConfig _config = const PairingConfig(
    url: 'http://192.168.1.10:8080',
    model: 'minicpm5-15b',
  );
  List<SavedServer> _servers = [];
  String? _activeServerId;
  List<String> _models = const [];
  List<DiscoveredHost> _discoveredHosts = const [];
  bool _isScanning = false;
  String? _customStatus;
  bool _isConnected = false;
  bool _isConnecting = false;
  int? _latencyMs;
  bool _hasTelemetry = false;

  List<Conversation> _conversations = [Conversation()];
  String? _activeConversationId;
  SamplingSettings _sampling = const SamplingSettings();

  bool _isStreaming = false;
  ChatCancelToken? _cancelToken;

  TelemetrySnapshot? _telemetry;
  List<ActivityEvent> _activity = const [];
  String? _telemetryError;
  bool _autoRefresh = false;
  int _telemetryRefreshSeconds = 3;
  Timer? _pollTimer;

  AppStrings get _l10n => AppStrings(_language);

  Conversation get _activeConversation {
    final found = _conversations
        .where((c) => c.id == _activeConversationId)
        .firstOrNull;
    if (found != null) return found;
    if (_conversations.isEmpty) {
      final conv = Conversation(model: _config.model);
      _conversations = [conv];
      _activeConversationId = conv.id;
      return conv;
    }
    _activeConversationId = _conversations.first.id;
    return _conversations.first;
  }

  @override
  void initState() {
    super.initState();
    _store = widget.store ?? FileLocalStore();
    _language = widget.initialLanguage;
    _activeConversationId = _conversations.first.id;
    _loadState();
    if (widget.autoScanOnStart) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _scanLan());
    }
  }

  @override
  void dispose() {
    _pollTimer?.cancel();
    _cancelToken?.cancel();
    super.dispose();
  }

  Future<void> _loadState() async {
    final loaded = await _store.load();
    if (!mounted) return;
    setState(() {
      _language = parseAppLanguage(loaded.language);
      if (loaded.servers.isNotEmpty) {
        _servers = List.of(loaded.servers);
        _activeServerId = loaded.activeServerId ?? _servers.first.id;
        final active =
            _servers.where((s) => s.id == _activeServerId).firstOrNull ??
                _servers.first;
        _config = PairingConfig(
          url: active.url,
          model: active.model,
          apiKey: active.apiKey,
        );
      }
      if (loaded.conversations.isNotEmpty) {
        _conversations = List.of(loaded.conversations);
        _activeConversationId =
            loaded.activeConversationId ?? _conversations.first.id;
      }
      _sampling = loaded.sampling;
      _telemetryRefreshSeconds = loaded.telemetryRefreshSeconds;
    });
  }

  Future<void> _persistState() async {
    await _store.save(
      PersistedAppState(
        servers: _servers,
        activeServerId: _activeServerId,
        conversations: _conversations,
        activeConversationId: _activeConversationId,
        sampling: _sampling,
        telemetryRefreshSeconds: _telemetryRefreshSeconds,
        language: _l10n.code,
      ),
    );
  }

  void _setLanguage(AppLanguage lang) {
    setState(() => _language = lang);
    _persistState();
  }

  void _toggleLanguage() {
    _setLanguage(_language == AppLanguage.en ? AppLanguage.tr : AppLanguage.en);
  }

  Future<void> _scanLan() async {
    if (_isScanning) return;
    setState(() => _isScanning = true);
    try {
      final hosts = await _discovery.scan();
      if (!mounted) return;
      setState(() => _discoveredHosts = hosts);
    } finally {
      if (mounted) setState(() => _isScanning = false);
    }
  }

  void _restartPolling() {
    _pollTimer?.cancel();
    if (!_autoRefresh || !_isConnected) return;
    _pollTimer = Timer.periodic(
      Duration(seconds: _telemetryRefreshSeconds),
      (_) => _refreshTelemetry(),
    );
  }

  Future<void> _refreshTelemetry() async {
    if (!_isConnected) return;
    final client = StrustClient(_config);
    try {
      final snap = await client.fetchTelemetry();
      final events = await client.fetchActivity();
      if (!mounted) return;
      setState(() {
        _telemetry = snap;
        _activity = events;
        _telemetryError = null;
        _hasTelemetry = true;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _telemetryError = '$e';
      });
    }
  }

  Future<void> _connect(PairingConfig cfg) async {
    setState(() {
      _isConnecting = true;
      _config = cfg;
      _customStatus = _l10n.connectingTo(cfg.url);
    });
    try {
      final probe = await StrustClient(cfg).probeConnection();
      if (!mounted) return;
      final selectedModel =
          (cfg.model != null && probe.models.contains(cfg.model))
              ? cfg.model
              : (probe.models.isNotEmpty ? probe.models.first : cfg.model);
      setState(() {
        _models = probe.models;
        _config = PairingConfig(
          url: cfg.url,
          model: selectedModel,
          apiKey: cfg.apiKey,
        );
        _isConnected = true;
        _latencyMs = probe.latencyMs;
        _hasTelemetry = probe.hasTelemetry;
        _customStatus = _l10n.connectedModels(probe.models.length);
      });
      if (probe.hasTelemetry) {
        _refreshTelemetry();
      }
      _restartPolling();
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _isConnected = false;
        _latencyMs = null;
        _hasTelemetry = false;
        _customStatus = _l10n.connectionFailed('$e');
      });
    } finally {
      if (mounted) {
        setState(() => _isConnecting = false);
      }
    }
  }

  void _saveServer(PairingConfig cfg, String name) {
    final existingIdx = _servers.indexWhere((s) => s.url == cfg.url);
    setState(() {
      if (existingIdx >= 0) {
        final updated = _servers[existingIdx].copyWith(
          name: name,
          model: cfg.model,
          apiKey: cfg.apiKey,
          clearApiKey: cfg.apiKey == null,
          lastUsed: DateTime.now(),
        );
        _servers[existingIdx] = updated;
        _activeServerId = updated.id;
      } else {
        final server = SavedServer(
          id: DateTime.now().microsecondsSinceEpoch.toString(),
          name: name,
          url: cfg.url,
          model: cfg.model,
          apiKey: cfg.apiKey,
          lastUsed: DateTime.now(),
        );
        _servers = [server, ..._servers];
        _activeServerId = server.id;
      }
    });
    _persistState();
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(_l10n.savedServerMsg(name))),
    );
  }

  void _selectServer(SavedServer server) {
    setState(() => _activeServerId = server.id);
    _persistState();
    _connect(
      PairingConfig(
        url: server.url,
        model: server.model,
        apiKey: server.apiKey,
      ),
    );
  }

  void _deleteServer(String id) {
    setState(() {
      _servers = _servers.where((s) => s.id != id).toList();
      if (_activeServerId == id) {
        _activeServerId = _servers.isNotEmpty ? _servers.first.id : null;
      }
    });
    _persistState();
  }

  void _selectModel(String model) {
    setState(() {
      _config = PairingConfig(
        url: _config.url,
        model: model,
        apiKey: _config.apiKey,
      );
      _activeConversation.model = model;
    });
    _persistState();
  }

  void _newConversation() {
    final conv = Conversation(model: _config.model);
    setState(() {
      _conversations = [conv, ..._conversations];
      _activeConversationId = conv.id;
    });
    _persistState();
  }

  void _selectConversation(String id) {
    setState(() => _activeConversationId = id);
    _persistState();
  }

  void _deleteConversation(String id) {
    setState(() {
      _conversations = _conversations.where((c) => c.id != id).toList();
      if (_conversations.isEmpty) {
        _conversations = [Conversation(model: _config.model)];
      }
      if (_activeConversationId == id) {
        _activeConversationId = _conversations.first.id;
      }
    });
    _persistState();
  }

  void _clearAllChats() {
    setState(() {
      final fresh = Conversation(model: _config.model);
      _conversations = [fresh];
      _activeConversationId = fresh.id;
    });
    _persistState();
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(_l10n.conversationsCleared)),
    );
  }

  Future<void> _sendMessage(String text) async {
    if (_isStreaming) return;
    final conv = _activeConversation;
    final userMsg = ChatMessage(role: 'user', content: text);
    setState(() {
      conv.messages.add(userMsg);
      conv.autoTitleFromFirstMessage();
      conv.updatedAt = DateTime.now();
    });
    await _streamAssistantReply(conv);
  }

  Future<void> _regenerateLast() async {
    if (_isStreaming) return;
    final conv = _activeConversation;
    if (conv.messages.isEmpty) return;
    if (conv.messages.last.role == 'assistant') {
      setState(() => conv.messages.removeLast());
    }
    await _streamAssistantReply(conv);
  }

  void _deleteMessage(int index) {
    final conv = _activeConversation;
    if (index < 0 || index >= conv.messages.length) return;
    setState(() {
      conv.messages.removeAt(index);
      conv.updatedAt = DateTime.now();
    });
    _persistState();
  }

  Future<void> _streamAssistantReply(Conversation conv) async {
    final assistantMsg = ChatMessage(role: 'assistant', content: '');
    final token = ChatCancelToken();
    setState(() {
      conv.messages.add(assistantMsg);
      _isStreaming = true;
      _cancelToken = token;
    });

    final start = DateTime.now();
    DateTime? firstTokenAt;
    int? serverCompletionTokens;

    try {
      final model =
          _config.model ?? (_models.isNotEmpty ? _models.first : 'default');
      final history = conv.messages.sublist(0, conv.messages.length - 1);
      final stream = StrustClient(_config).streamChat(
        model: model,
        messages: history,
        sampling: _sampling,
        cancelToken: token,
      );
      await for (final delta in stream) {
        if (!mounted || token.isCancelled) break;
        if (firstTokenAt == null &&
            (delta.content.isNotEmpty || delta.reasoning.isNotEmpty)) {
          firstTokenAt = DateTime.now();
          assistantMsg.ttftMs =
              firstTokenAt.difference(start).inMilliseconds.toDouble();
        }
        if (delta.completionTokens != null) {
          serverCompletionTokens = delta.completionTokens;
        }
        if (delta.content.isNotEmpty || delta.reasoning.isNotEmpty) {
          setState(() {
            assistantMsg.reasoning += delta.reasoning;
            assistantMsg.content += delta.content;
          });
        }
      }
      final secs = DateTime.now().difference(start).inMilliseconds / 1000.0;
      if (secs > 0 && assistantMsg.content.isNotEmpty) {
        final tokens = serverCompletionTokens?.toDouble() ??
            (assistantMsg.content.length / 4.0);
        if (mounted) {
          setState(() {
            assistantMsg.completionTokens = serverCompletionTokens;
            assistantMsg.decodeTokS = tokens / secs;
          });
        }
      }
    } catch (e) {
      if (!token.isCancelled && mounted) {
        setState(() => assistantMsg.content = '${_l10n.errorPrefix}: $e');
      }
    } finally {
      if (mounted) {
        setState(() {
          _isStreaming = false;
          _cancelToken = null;
          conv.updatedAt = DateTime.now();
        });
      }
      _persistState();
    }
  }

  void _stopStreaming() {
    _cancelToken?.cancel();
    setState(() {
      _isStreaming = false;
      _cancelToken = null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final l10n = _l10n;
    final statusText = _customStatus ?? l10n.notConnectedYet;

    final pages = [
      ChatScreen(
        conversation: _activeConversation,
        conversations: _conversations,
        models: _models,
        activeModel: _config.model,
        contextLimit: _telemetry?.contextLength ?? 4096,
        sampling: _sampling,
        isStreaming: _isStreaming,
        isConnected: _isConnected,
        onSend: _sendMessage,
        onStop: _stopStreaming,
        onRegenerate: _regenerateLast,
        onDeleteMessage: _deleteMessage,
        onNewConversation: _newConversation,
        onSelectConversation: _selectConversation,
        onDeleteConversation: _deleteConversation,
        onSelectModel: _selectModel,
        onSamplingChanged: (next) {
          setState(() => _sampling = next);
          _persistState();
        },
        onOpenConnect: () => setState(() => _tab = 1),
      ),
      ConnectScreen(
        config: _config,
        savedServers: _servers,
        activeServerId: _activeServerId,
        models: _models,
        discoveredHosts: _discoveredHosts,
        isScanning: _isScanning,
        statusText: statusText,
        isConnected: _isConnected,
        isBusy: _isConnecting,
        latencyMs: _latencyMs,
        hasTelemetry: _hasTelemetry,
        onScanLan: _scanLan,
        onConnect: _connect,
        onSaveServer: _saveServer,
        onSelectServer: _selectServer,
        onDeleteServer: _deleteServer,
        onSelectModel: _selectModel,
      ),
      MonitorScreen(
        isConnected: _isConnected,
        telemetry: _telemetry,
        activity: _activity,
        telemetryError: _telemetryError,
        autoRefresh: _autoRefresh,
        refreshSeconds: _telemetryRefreshSeconds,
        onRefreshNow: _refreshTelemetry,
        onAutoRefreshChanged: (v) {
          setState(() => _autoRefresh = v);
          _restartPolling();
        },
      ),
      SettingsScreen(
        language: _language,
        onLanguageChanged: _setLanguage,
        sampling: _sampling,
        telemetryRefreshSeconds: _telemetryRefreshSeconds,
        conversationCount: _conversations.length,
        savedServerCount: _servers.length,
        onSamplingChanged: (next) {
          setState(() => _sampling = next);
          _persistState();
        },
        onRefreshSecondsChanged: (secs) {
          setState(() => _telemetryRefreshSeconds = secs);
          _restartPolling();
          _persistState();
        },
        onClearAllChats: _clearAllChats,
      ),
    ];

    return AppStringsScope(
      strings: l10n,
      child: Scaffold(
        appBar: AppBar(
          title: Row(
            children: [
              Container(
                width: 8,
                height: 8,
                margin: const EdgeInsets.only(right: 8),
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color:
                      _isConnected ? StrustTheme.success : StrustTheme.textMuted,
                ),
              ),
              const Text(
                'Strust',
                style: TextStyle(fontWeight: FontWeight.w700, fontSize: 18),
              ),
            ],
          ),
          actions: [
            TextButton(
              style: TextButton.styleFrom(
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 8),
                minimumSize: Size.zero,
              ),
              onPressed: _toggleLanguage,
              child: Text(
                l10n.isTr ? 'TR' : 'EN',
                style: const TextStyle(
                  fontSize: 11.5,
                  fontWeight: FontWeight.w700,
                  fontFamily: 'monospace',
                  color: StrustTheme.accent,
                ),
              ),
            ),
            if (_latencyMs != null)
              Padding(
                padding: const EdgeInsets.only(right: 6),
                child: Text(
                  '${_latencyMs}ms',
                  style: const TextStyle(
                    fontSize: 11,
                    fontFamily: 'monospace',
                    color: StrustTheme.success,
                  ),
                ),
              ),
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: Chip(
                visualDensity: VisualDensity.compact,
                label: Text(
                  _config.model ?? l10n.noModel,
                  style: const TextStyle(fontSize: 11.5),
                ),
              ),
            ),
          ],
        ),
        body: IndexedStack(index: _tab, children: pages),
        bottomNavigationBar: NavigationBar(
          selectedIndex: _tab,
          onDestinationSelected: (i) {
            setState(() => _tab = i);
            if (i == 2 && _isConnected && _telemetry == null) {
              _refreshTelemetry();
            }
          },
          destinations: [
            NavigationDestination(
              icon: const Icon(Icons.chat_bubble_outline),
              selectedIcon: const Icon(Icons.chat_bubble),
              label: l10n.tabChat,
            ),
            NavigationDestination(
              icon: const Icon(Icons.qr_code_2),
              label: l10n.tabConnect,
            ),
            NavigationDestination(
              icon: const Icon(Icons.speed),
              label: l10n.tabMonitor,
            ),
            NavigationDestination(
              icon: const Icon(Icons.settings_outlined),
              selectedIcon: const Icon(Icons.settings),
              label: l10n.tabSettings,
            ),
          ],
        ),
      ),
    );
  }
}
