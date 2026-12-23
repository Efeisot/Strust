import 'dart:async';

import 'package:dynamic_color/dynamic_color.dart';
import 'package:flutter/services.dart';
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
import 'widgets/chat_history_drawer.dart';
import 'widgets/m3e_widgets.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
  runApp(const StrustApp());
}

ThemeMode _toMaterialThemeMode(AppThemeMode mode) {
  switch (mode) {
    case AppThemeMode.dark:
      return ThemeMode.dark;
    case AppThemeMode.light:
      return ThemeMode.light;
    case AppThemeMode.system:
      return ThemeMode.system;
  }
}

class StrustApp extends StatefulWidget {
  final LocalStore? store;
  final AppLanguage initialLanguage;
  final AppThemeMode initialThemeMode;
  final StrustColorPalette initialColorPalette;
  final bool autoScanOnStart;

  const StrustApp({
    super.key,
    this.store,
    this.initialLanguage = AppLanguage.en,
    this.initialThemeMode = AppThemeMode.system,
    this.initialColorPalette = StrustColorPalette.copper,
    this.autoScanOnStart = true,
  });

  @override
  State<StrustApp> createState() => _StrustAppState();
}

class _StrustAppState extends State<StrustApp> {
  late AppThemeMode _themeMode;
  late StrustColorPalette _colorPalette;

  @override
  void initState() {
    super.initState();
    _themeMode = widget.initialThemeMode;
    _colorPalette = widget.initialColorPalette;
  }

  void _setThemeMode(AppThemeMode mode) {
    if (_themeMode == mode) return;
    setState(() => _themeMode = mode);
  }

  void _setColorPalette(StrustColorPalette palette) {
    if (_colorPalette == palette) return;
    setState(() => _colorPalette = palette);
  }

  @override
  Widget build(BuildContext context) {
    return DynamicColorBuilder(
      builder: (lightDynamic, darkDynamic) {
        return MaterialApp(
          title: 'Strust',
          debugShowCheckedModeBanner: false,
          theme: StrustTheme.light(lightDynamic, _colorPalette),
          darkTheme: StrustTheme.dark(darkDynamic, _colorPalette),
          themeMode: _toMaterialThemeMode(_themeMode),
          home: HomeShell(
            store: widget.store,
            initialLanguage: widget.initialLanguage,
            initialThemeMode: _themeMode,
            initialColorPalette: _colorPalette,
            onThemeModeChanged: _setThemeMode,
            onColorPaletteChanged: _setColorPalette,
            autoScanOnStart: widget.autoScanOnStart,
          ),
        );
      },
    );
  }
}

class HomeShell extends StatefulWidget {
  final LocalStore? store;
  final AppLanguage initialLanguage;
  final AppThemeMode initialThemeMode;
  final StrustColorPalette initialColorPalette;
  final ValueChanged<AppThemeMode>? onThemeModeChanged;
  final ValueChanged<StrustColorPalette>? onColorPaletteChanged;
  final bool autoScanOnStart;

  const HomeShell({
    super.key,
    this.store,
    this.initialLanguage = AppLanguage.en,
    this.initialThemeMode = AppThemeMode.system,
    this.initialColorPalette = StrustColorPalette.copper,
    this.onThemeModeChanged,
    this.onColorPaletteChanged,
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
  late AppThemeMode _themeMode;
  late StrustColorPalette _colorPalette;
  bool _allowImageUploads = false;

  PairingConfig _config = const PairingConfig(
    url: 'http://192.168.1.10:8080',
    model: 'minicpm5-15b',
  );
  List<SavedServer> _servers = [];
  String? _activeServerId;
  List<String> _models = const [];
  Map<String, bool> _modelVisionCapabilities = const {};
  bool? _serverSupportsVision;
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

  bool get _visionSupported {
    final modelCap =
        _config.model != null ? _modelVisionCapabilities[_config.model!] : null;
    final serverCap =
        modelCap ?? _telemetry?.supportsVision ?? _serverSupportsVision;
    return supportsVision(
      model: _config.model,
      serverReportsVision: serverCap,
      forceEnable: _allowImageUploads,
    );
  }

  Conversation get _activeConversation {
    final found =
        _conversations.where((c) => c.id == _activeConversationId).firstOrNull;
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
    _themeMode = widget.initialThemeMode;
    _colorPalette = widget.initialColorPalette;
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
    final loadedThemeMode = parseAppThemeMode(loaded.themeMode);
    final loadedColorPalette = parseStrustColorPalette(loaded.colorPalette);
    setState(() {
      _language = parseAppLanguage(loaded.language);
      _themeMode = loadedThemeMode;
      _colorPalette = loadedColorPalette;
      _allowImageUploads = loaded.allowImageUploads;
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
    widget.onThemeModeChanged?.call(loadedThemeMode);
    widget.onColorPaletteChanged?.call(loadedColorPalette);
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
        themeMode: appThemeModeCode(_themeMode),
        colorPalette: strustColorPaletteCode(_colorPalette),
        allowImageUploads: _allowImageUploads,
      ),
    );
  }

  void _setLanguage(AppLanguage lang) {
    setState(() => _language = lang);
    _persistState();
  }

  void _setThemeMode(AppThemeMode mode) {
    setState(() => _themeMode = mode);
    widget.onThemeModeChanged?.call(mode);
    _persistState();
  }

  void _setColorPalette(StrustColorPalette palette) {
    setState(() => _colorPalette = palette);
    widget.onColorPaletteChanged?.call(palette);
    _persistState();
  }

  void _setAllowImageUploads(bool allowed) {
    setState(() => _allowImageUploads = allowed);
    _persistState();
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
        if (snap.supportsVision != null) {
          _serverSupportsVision = snap.supportsVision;
        }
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
        _modelVisionCapabilities = probe.modelVisionCapabilities;
        _serverSupportsVision = probe.serverSupportsVision;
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
      _tab = 0;
    });
    _persistState();
  }

  void _selectConversation(String id) {
    setState(() {
      _activeConversationId = id;
      _tab = 0;
    });
    _persistState();
  }

  void _togglePinConversation(String id) {
    setState(() {
      for (final c in _conversations) {
        if (c.id == id) {
          c.pinned = !c.pinned;
          break;
        }
      }
    });
    _persistState();
  }

  void _renameConversation(String id, String title) {
    final cleaned = title.trim();
    if (cleaned.isEmpty) return;
    setState(() {
      for (final c in _conversations) {
        if (c.id == id) {
          c.title = cleaned;
          break;
        }
      }
    });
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

  Future<void> _sendMessage(
    String text, {
    List<ChatAttachment> attachments = const [],
  }) async {
    if (_isStreaming) return;
    final conv = _activeConversation;
    final userMsg = ChatMessage(
      role: 'user',
      content: text,
      attachments: attachments,
    );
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
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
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
        visionSupported: _visionSupported,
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
        themeMode: _themeMode,
        onThemeModeChanged: _setThemeMode,
        colorPalette: _colorPalette,
        onColorPaletteChanged: _setColorPalette,
        allowImageUploads: _allowImageUploads,
        onAllowImageUploadsChanged: _setAllowImageUploads,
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

    final overlayStyle = SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      systemNavigationBarColor: Colors.transparent,
      statusBarIconBrightness: isDark ? Brightness.light : Brightness.dark,
      systemNavigationBarIconBrightness:
          isDark ? Brightness.light : Brightness.dark,
    );

    return AppStringsScope(
      strings: l10n,
      child: AnnotatedRegion<SystemUiOverlayStyle>(
        value: overlayStyle,
        child: Scaffold(
          extendBody: true,
          drawer: ChatHistoryDrawer(
            conversations: _conversations,
            activeConversationId: _activeConversation.id,
            onNewConversation: _newConversation,
            onSelectConversation: _selectConversation,
            onTogglePin: _togglePinConversation,
            onRenameConversation: _renameConversation,
            onDeleteConversation: _deleteConversation,
          ),
          appBar: AppBar(
            leading: Builder(
              builder: (ctx) => IconButton(
                tooltip: l10n.chatHistory,
                icon: const Icon(Icons.menu),
                onPressed: () => Scaffold.of(ctx).openDrawer(),
              ),
            ),
            title: const Text(
              'Strust',
              style: TextStyle(
                fontWeight: FontWeight.w700,
                fontSize: 20,
                letterSpacing: -0.3,
              ),
            ),
            actions: [
              Padding(
                padding: const EdgeInsets.only(right: 14),
                child: Material(
                  color: scheme.surfaceContainerHigh,
                  borderRadius: BorderRadius.circular(20),
                  clipBehavior: Clip.antiAlias,
                  child: InkWell(
                    onTap: () => setState(() => _tab = 1),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 6,
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Container(
                            width: 8,
                            height: 8,
                            decoration: BoxDecoration(
                              shape: BoxShape.circle,
                              color: _isConnected
                                  ? StrustTheme.success(scheme)
                                  : scheme.onSurfaceVariant,
                            ),
                          ),
                          const SizedBox(width: 7),
                          ConstrainedBox(
                            constraints: const BoxConstraints(maxWidth: 140),
                            child: Text(
                              _config.model ?? l10n.noModel,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w600,
                                color: scheme.onSurface,
                              ),
                            ),
                          ),
                          if (_latencyMs != null) ...[
                            const SizedBox(width: 6),
                            Text(
                              '${_latencyMs}ms',
                              style: TextStyle(
                                fontSize: 11,
                                fontFamily: 'monospace',
                                color: StrustTheme.success(scheme),
                              ),
                            ),
                          ],
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
          body: IndexedStack(index: _tab, children: pages),
          bottomNavigationBar: M3eFloatingNavBar(
            selectedIndex: _tab,
            onDestinationSelected: (i) {
              setState(() => _tab = i);
              if (i == 2 && _isConnected && _telemetry == null) {
                _refreshTelemetry();
              }
            },
            destinations: [
              M3eNavDestination(
                icon: Icons.chat_bubble_outline,
                selectedIcon: Icons.chat_bubble,
                label: l10n.tabChat,
              ),
              M3eNavDestination(
                icon: Icons.qr_code_2,
                selectedIcon: Icons.qr_code_2,
                label: l10n.tabConnect,
              ),
              M3eNavDestination(
                icon: Icons.speed,
                selectedIcon: Icons.speed,
                label: l10n.tabMonitor,
              ),
              M3eNavDestination(
                icon: Icons.settings_outlined,
                selectedIcon: Icons.settings,
                label: l10n.tabSettings,
              ),
            ],
          ),
        ),
      ),
    );
  }
}
