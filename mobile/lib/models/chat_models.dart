import 'dart:convert';

enum AppThemeMode { system, dark, light }

AppThemeMode parseAppThemeMode(String? value) {
  switch (value) {
    case 'dark':
      return AppThemeMode.dark;
    case 'light':
      return AppThemeMode.light;
    default:
      return AppThemeMode.system;
  }
}

String appThemeModeCode(AppThemeMode mode) {
  switch (mode) {
    case AppThemeMode.dark:
      return 'dark';
    case AppThemeMode.light:
      return 'light';
    case AppThemeMode.system:
      return 'system';
  }
}

const Set<String> _validColorPalettes = {
  'dynamic',
  'copper',
  'ocean',
  'emerald',
  'amethyst',
  'crimson',
  'slate',
};

String _normalizeColorPalette(String? value) {
  if (value != null && _validColorPalettes.contains(value)) {
    return value;
  }
  return 'copper';
}

class SamplingSettings {
  final double temperature;
  final double topP;
  final int topK;
  final double repeatPenalty;
  final int maxTokens;
  final int seed;
  final String systemPrompt;
  final bool showThinking;

  const SamplingSettings({
    this.temperature = 0.7,
    this.topP = 0.9,
    this.topK = 40,
    this.repeatPenalty = 1.0,
    this.maxTokens = 0,
    this.seed = -1,
    this.systemPrompt = '',
    this.showThinking = true,
  });

  SamplingSettings copyWith({
    double? temperature,
    double? topP,
    int? topK,
    double? repeatPenalty,
    int? maxTokens,
    int? seed,
    String? systemPrompt,
    bool? showThinking,
  }) {
    return SamplingSettings(
      temperature: temperature ?? this.temperature,
      topP: topP ?? this.topP,
      topK: topK ?? this.topK,
      repeatPenalty: repeatPenalty ?? this.repeatPenalty,
      maxTokens: maxTokens ?? this.maxTokens,
      seed: seed ?? this.seed,
      systemPrompt: systemPrompt ?? this.systemPrompt,
      showThinking: showThinking ?? this.showThinking,
    );
  }

  Map<String, dynamic> toJson() => {
        'temperature': temperature,
        'top_p': topP,
        'top_k': topK,
        'repeat_penalty': repeatPenalty,
        'max_tokens': maxTokens,
        'seed': seed,
        'system_prompt': systemPrompt,
        'show_thinking': showThinking,
      };

  factory SamplingSettings.fromJson(Map<String, dynamic> json) {
    return SamplingSettings(
      temperature: (json['temperature'] as num?)?.toDouble() ?? 0.7,
      topP: (json['top_p'] as num?)?.toDouble() ?? 0.9,
      topK: (json['top_k'] as num?)?.toInt() ?? 40,
      repeatPenalty: (json['repeat_penalty'] as num?)?.toDouble() ?? 1.0,
      maxTokens: (json['max_tokens'] as num?)?.toInt() ?? 0,
      seed: (json['seed'] as num?)?.toInt() ?? -1,
      systemPrompt: json['system_prompt']?.toString() ?? '',
      showThinking: json['show_thinking'] as bool? ?? true,
    );
  }

  Map<String, dynamic> toRequestFields() {
    final map = <String, dynamic>{
      'temperature': double.parse(temperature.toStringAsFixed(2)),
      'top_p': double.parse(topP.toStringAsFixed(2)),
    };
    if ((repeatPenalty - 1.0).abs() > 0.005) {
      map['repeat_penalty'] = double.parse(repeatPenalty.toStringAsFixed(2));
    }
    if (topK > 0) map['top_k'] = topK;
    if (maxTokens > 0) map['max_tokens'] = maxTokens;
    if (seed >= 0) map['seed'] = seed;
    return map;
  }
}

class SavedServer {
  final String id;
  final String name;
  final String url;
  final String? model;
  final String? apiKey;
  final DateTime lastUsed;

  const SavedServer({
    required this.id,
    required this.name,
    required this.url,
    this.model,
    this.apiKey,
    required this.lastUsed,
  });

  SavedServer copyWith({
    String? name,
    String? url,
    String? model,
    String? apiKey,
    bool clearApiKey = false,
    DateTime? lastUsed,
  }) {
    return SavedServer(
      id: id,
      name: name ?? this.name,
      url: url ?? this.url,
      model: model ?? this.model,
      apiKey: clearApiKey ? null : (apiKey ?? this.apiKey),
      lastUsed: lastUsed ?? this.lastUsed,
    );
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'name': name,
        'url': url,
        if (model != null) 'model': model,
        if (apiKey != null && apiKey!.isNotEmpty) 'api_key': apiKey,
        'last_used': lastUsed.toIso8601String(),
      };

  factory SavedServer.fromJson(Map<String, dynamic> json) {
    return SavedServer(
      id: json['id']?.toString() ??
          DateTime.now().microsecondsSinceEpoch.toString(),
      name: json['name']?.toString() ?? 'Server',
      url: json['url']?.toString() ?? '',
      model: json['model']?.toString(),
      apiKey: json['api_key']?.toString(),
      lastUsed:
          DateTime.tryParse(json['last_used']?.toString() ?? '') ?? DateTime.now(),
    );
  }
}

class ChatAttachment {
  final String id;
  final String path;
  final String mimeType;
  final String base64Data;
  final String name;

  ChatAttachment({
    String? id,
    required this.path,
    required this.mimeType,
    required this.base64Data,
    required this.name,
  }) : id = id ?? DateTime.now().microsecondsSinceEpoch.toString();

  Map<String, dynamic> toJson() => {
        'id': id,
        'path': path,
        'mime_type': mimeType,
        'base64_data': base64Data,
        'name': name,
      };

  factory ChatAttachment.fromJson(Map<String, dynamic> json) {
    return ChatAttachment(
      id: json['id']?.toString(),
      path: json['path']?.toString() ?? '',
      mimeType: json['mime_type']?.toString() ?? 'image/jpeg',
      base64Data: json['base64_data']?.toString() ?? '',
      name: json['name']?.toString() ?? 'image.jpg',
    );
  }
}

class ChatMessage {
  final String id;
  final String role;
  String content;
  String reasoning;
  final List<ChatAttachment> attachments;
  double? decodeTokS;
  double? ttftMs;
  int? completionTokens;
  final DateTime createdAt;

  ChatMessage({
    String? id,
    required this.role,
    required this.content,
    this.reasoning = '',
    List<ChatAttachment>? attachments,
    this.decodeTokS,
    this.ttftMs,
    this.completionTokens,
    DateTime? createdAt,
  })  : id = id ?? DateTime.now().microsecondsSinceEpoch.toString(),
        attachments = attachments ?? const [],
        createdAt = createdAt ?? DateTime.now();

  Map<String, dynamic> toJson() => {
        'id': id,
        'role': role,
        'content': content,
        'reasoning': reasoning,
        if (attachments.isNotEmpty)
          'attachments': attachments.map((a) => a.toJson()).toList(),
        if (decodeTokS != null) 'decode_tok_s': decodeTokS,
        if (ttftMs != null) 'ttft_ms': ttftMs,
        if (completionTokens != null) 'completion_tokens': completionTokens,
        'created_at': createdAt.toIso8601String(),
      };

  factory ChatMessage.fromJson(Map<String, dynamic> json) {
    final rawAttachments = (json['attachments'] as List?) ?? const [];
    return ChatMessage(
      id: json['id']?.toString(),
      role: json['role']?.toString() ?? 'user',
      content: json['content']?.toString() ?? '',
      reasoning: json['reasoning']?.toString() ?? '',
      attachments: rawAttachments
          .whereType<Map<String, dynamic>>()
          .map(ChatAttachment.fromJson)
          .toList(),
      decodeTokS: (json['decode_tok_s'] as num?)?.toDouble(),
      ttftMs: (json['ttft_ms'] as num?)?.toDouble(),
      completionTokens: (json['completion_tokens'] as num?)?.toInt(),
      createdAt: DateTime.tryParse(json['created_at']?.toString() ?? ''),
    );
  }
}

class Conversation {
  final String id;
  String title;
  String? model;
  bool pinned;
  final List<ChatMessage> messages;
  DateTime updatedAt;

  Conversation({
    String? id,
    this.title = 'New chat',
    this.model,
    this.pinned = false,
    List<ChatMessage>? messages,
    DateTime? updatedAt,
  })  : id = id ?? DateTime.now().microsecondsSinceEpoch.toString(),
        messages = messages ?? [],
        updatedAt = updatedAt ?? DateTime.now();

  /// Rough token estimate matching ~4 chars/token heuristic.
  int get estimatedTokens {
    var chars = 0;
    for (final m in messages) {
      chars += m.content.length + m.reasoning.length;
    }
    return (chars / 4).ceil();
  }

  void autoTitleFromFirstMessage() {
    if (title != 'New chat' && title != 'Yeni sohbet') return;
    final firstUser = messages.where((m) => m.role == 'user').firstOrNull;
    if (firstUser == null) return;
    final cleaned = firstUser.content.trim().replaceAll(RegExp(r'\s+'), ' ');
    if (cleaned.isNotEmpty) {
      title = cleaned.length > 36 ? '${cleaned.substring(0, 36)}…' : cleaned;
      return;
    }
    if (firstUser.attachments.isNotEmpty) {
      final name = firstUser.attachments.first.name.trim();
      if (name.isNotEmpty) {
        title = name.length > 36 ? '${name.substring(0, 36)}…' : name;
      }
    }
  }

  String toMarkdown() {
    final buf = StringBuffer();
    buf.writeln('# $title');
    if (model != null && model!.isNotEmpty) {
      buf.writeln('\n_Model: ${model}_');
    }
    buf.writeln();
    for (final m in messages) {
      final who = m.role == 'user'
          ? 'User'
          : (m.role == 'assistant' ? 'Assistant' : m.role);
      buf.writeln('## $who');
      if (m.reasoning.isNotEmpty) {
        buf.writeln(
            '\n> **Thinking**\n>\n> ${m.reasoning.replaceAll('\n', '\n> ')}');
      }
      if (m.attachments.isNotEmpty) {
        for (final att in m.attachments) {
          buf.writeln('\n_[Image: ${att.name}]_');
        }
      }
      buf.writeln('\n${m.content}\n');
    }
    return buf.toString().trimRight();
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'title': title,
        if (model != null) 'model': model,
        'pinned': pinned,
        'messages': messages.map((m) => m.toJson()).toList(),
        'updated_at': updatedAt.toIso8601String(),
      };

  factory Conversation.fromJson(Map<String, dynamic> json) {
    final rawMessages = (json['messages'] as List?) ?? const [];
    return Conversation(
      id: json['id']?.toString(),
      title: json['title']?.toString() ?? 'New chat',
      model: json['model']?.toString(),
      pinned: json['pinned'] as bool? ?? false,
      messages: rawMessages
          .whereType<Map<String, dynamic>>()
          .map(ChatMessage.fromJson)
          .toList(),
      updatedAt: DateTime.tryParse(json['updated_at']?.toString() ?? ''),
    );
  }
}

class PersistedAppState {
  final List<SavedServer> servers;
  final String? activeServerId;
  final List<Conversation> conversations;
  final String? activeConversationId;
  final SamplingSettings sampling;
  final int telemetryRefreshSeconds;
  final String language;
  final String themeMode;
  final String colorPalette;
  final bool allowImageUploads;

  const PersistedAppState({
    this.servers = const [],
    this.activeServerId,
    this.conversations = const [],
    this.activeConversationId,
    this.sampling = const SamplingSettings(),
    this.telemetryRefreshSeconds = 3,
    this.language = 'en',
    this.themeMode = 'system',
    this.colorPalette = 'copper',
    this.allowImageUploads = false,
  });

  String encode() => jsonEncode(toJson());

  Map<String, dynamic> toJson() => {
        'version': 3,
        'servers': servers.map((s) => s.toJson()).toList(),
        'active_server_id': activeServerId,
        'conversations': conversations.map((c) => c.toJson()).toList(),
        'active_conversation_id': activeConversationId,
        'sampling': sampling.toJson(),
        'telemetry_refresh_seconds': telemetryRefreshSeconds,
        'language': language,
        'theme_mode': themeMode,
        'colorPalette': colorPalette,
        'allow_image_uploads': allowImageUploads,
      };

  factory PersistedAppState.fromJson(Map<String, dynamic> json) {
    final rawServers = (json['servers'] as List?) ?? const [];
    final rawConversations = (json['conversations'] as List?) ?? const [];
    final rawSampling = json['sampling'];
    return PersistedAppState(
      servers: rawServers
          .whereType<Map<String, dynamic>>()
          .map(SavedServer.fromJson)
          .where((s) => s.url.isNotEmpty)
          .toList(),
      activeServerId: json['active_server_id']?.toString(),
      conversations: rawConversations
          .whereType<Map<String, dynamic>>()
          .map(Conversation.fromJson)
          .toList(),
      activeConversationId: json['active_conversation_id']?.toString(),
      sampling: rawSampling is Map<String, dynamic>
          ? SamplingSettings.fromJson(rawSampling)
          : const SamplingSettings(),
      telemetryRefreshSeconds:
          ((json['telemetry_refresh_seconds'] as num?)?.toInt() ?? 3).clamp(1, 30),
      language: json['language']?.toString() == 'tr' ? 'tr' : 'en',
      themeMode: appThemeModeCode(
        parseAppThemeMode(json['theme_mode']?.toString()),
      ),
      colorPalette: _normalizeColorPalette(json['colorPalette']?.toString()),
      allowImageUploads: json['allow_image_uploads'] as bool? ?? false,
    );
  }
}
