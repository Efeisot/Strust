import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../models/chat_models.dart';
import '../models/pairing.dart';
import '../models/telemetry.dart';

export '../models/chat_models.dart' show ChatAttachment, ChatMessage;
export '../models/telemetry.dart' show supportsVision;

class ChatStreamDelta {
  final String content;
  final String reasoning;
  final int? completionTokens;
  final bool done;

  const ChatStreamDelta({
    this.content = '',
    this.reasoning = '',
    this.completionTokens,
    this.done = false,
  });
}

class ChatCancelToken {
  bool _cancelled = false;
  HttpClient? _client;

  bool get isCancelled => _cancelled;

  void attach(HttpClient client) {
    _client = client;
    if (_cancelled) {
      client.close(force: true);
    }
  }

  void cancel() {
    _cancelled = true;
    _client?.close(force: true);
  }
}

class StrustClient {
  final PairingConfig config;

  StrustClient(this.config);

  void _applyHeaders(HttpClientRequest req) {
    req.headers.contentType = ContentType.json;
    if (config.apiKey != null && config.apiKey!.isNotEmpty) {
      req.headers
          .set(HttpHeaders.authorizationHeader, 'Bearer ${config.apiKey}');
    }
  }

  Future<({List<String> models, Map<String, bool> visionByModel})>
      fetchModelsWithCapabilities() async {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 6);
    try {
      final uri = Uri.parse('${config.url}/v1/models');
      final req = await client.getUrl(uri);
      _applyHeaders(req);
      final res = await req.close();
      final body = await utf8.decodeStream(res);
      if (res.statusCode >= 400) {
        throw HttpException('HTTP ${res.statusCode}: $body');
      }
      final json = jsonDecode(body) as Map<String, dynamic>;
      final data = (json['data'] as List?) ?? const [];
      final models = <String>[];
      final visionByModel = <String, bool>{};
      for (final entry in data.whereType<Map<String, dynamic>>()) {
        final id = entry['id']?.toString() ?? '';
        if (id.isEmpty) continue;
        models.add(id);
        final v = parseVisionCapability(entry);
        if (v != null) {
          visionByModel[id] = v;
        }
      }
      return (models: models, visionByModel: visionByModel);
    } finally {
      client.close(force: true);
    }
  }

  Future<List<String>> fetchModels() async {
    final result = await fetchModelsWithCapabilities();
    return result.models;
  }

  Future<bool?> fetchInfoVisionCapability() async {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 3);
    try {
      final uri = Uri.parse('${config.url}/v1/info');
      final req = await client.getUrl(uri);
      req.headers.set(HttpHeaders.acceptHeader, 'application/json');
      _applyHeaders(req);
      final res = await req.close();
      if (res.statusCode >= 400) {
        await res.drain<void>();
        return null;
      }
      final body = await utf8.decodeStream(res);
      final decoded = jsonDecode(body);
      if (decoded is Map<String, dynamic>) {
        return parseVisionCapability(decoded);
      }
      return null;
    } catch (_) {
      return null;
    } finally {
      client.close(force: true);
    }
  }

  Future<ConnectionProbeResult> probeConnection() async {
    final sw = Stopwatch()..start();
    final modelsResult = await fetchModelsWithCapabilities();
    sw.stop();
    var hasTelemetry = false;
    bool? telemetryVision;
    try {
      final snap = await fetchTelemetry();
      hasTelemetry = true;
      telemetryVision = snap.supportsVision;
    } catch (_) {
      hasTelemetry = false;
    }
    final infoVision = await fetchInfoVisionCapability();
    return ConnectionProbeResult(
      models: modelsResult.models,
      latencyMs: sw.elapsedMilliseconds,
      hasTelemetry: hasTelemetry,
      modelVisionCapabilities: modelsResult.visionByModel,
      serverSupportsVision: telemetryVision ?? infoVision,
    );
  }

  Future<TelemetrySnapshot> fetchTelemetry() async {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 4);
    try {
      final uri = Uri.parse('${config.url}/v1/telemetry');
      final req = await client.getUrl(uri);
      req.headers.set(HttpHeaders.acceptHeader, 'application/json');
      _applyHeaders(req);
      final res = await req.close();
      final body = await utf8.decodeStream(res);
      if (res.statusCode >= 400) {
        throw HttpException('HTTP ${res.statusCode}');
      }
      final json = jsonDecode(body) as Map<String, dynamic>;
      return TelemetrySnapshot.fromJson(json);
    } finally {
      client.close(force: true);
    }
  }

  Future<List<ActivityEvent>> fetchActivity({int limit = 20}) async {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 4);
    try {
      final uri = Uri.parse('${config.url}/v1/activity?limit=$limit');
      final req = await client.getUrl(uri);
      req.headers.set(HttpHeaders.acceptHeader, 'application/json');
      _applyHeaders(req);
      final res = await req.close();
      final body = await utf8.decodeStream(res);
      if (res.statusCode >= 400) {
        return const [];
      }
      final json = jsonDecode(body) as Map<String, dynamic>;
      final rawEvents = (json['events'] as List?) ?? const [];
      return rawEvents
          .whereType<Map<String, dynamic>>()
          .map(ActivityEvent.fromJson)
          .toList()
          .reversed
          .toList();
    } catch (_) {
      return const [];
    } finally {
      client.close(force: true);
    }
  }

  /// Builds OpenAI-compatible messages list, converting messages with image
  /// attachments into multimodal `content` parts.
  static List<Map<String, dynamic>> buildApiMessages(
    List<ChatMessage> messages, {
    String systemPrompt = '',
  }) {
    final apiMessages = <Map<String, dynamic>>[];
    final sys = systemPrompt.trim();
    if (sys.isNotEmpty) {
      apiMessages.add({'role': 'system', 'content': sys});
    }
    for (final m in messages) {
      if (m.attachments.isNotEmpty) {
        apiMessages.add({
          'role': m.role,
          'content': [
            {'type': 'text', 'text': m.content},
            for (final att in m.attachments)
              {
                'type': 'image_url',
                'image_url': {
                  'url': 'data:${att.mimeType};base64,${att.base64Data}',
                },
              },
          ],
        });
      } else {
        apiMessages.add({'role': m.role, 'content': m.content});
      }
    }
    return apiMessages;
  }

  /// Stream content and reasoning deltas from an OpenAI-compatible `/v1/chat/completions` endpoint.
  Stream<ChatStreamDelta> streamChat({
    required String model,
    required List<ChatMessage> messages,
    SamplingSettings sampling = const SamplingSettings(),
    ChatCancelToken? cancelToken,
  }) async* {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 10);
    cancelToken?.attach(client);
    try {
      final uri = Uri.parse('${config.url}/v1/chat/completions');
      final req = await client.postUrl(uri);
      _applyHeaders(req);

      final apiMessages = buildApiMessages(
        messages,
        systemPrompt: sampling.systemPrompt,
      );

      final payload = <String, dynamic>{
        'model': model,
        'stream': true,
        'messages': apiMessages,
        ...sampling.toRequestFields(),
      };
      final encodedBody = utf8.encode(jsonEncode(payload));
      req.contentLength = encodedBody.length;
      req.add(encodedBody);
      final res = await req.close();
      if (res.statusCode >= 400) {
        final body = await utf8.decodeStream(res);
        throw HttpException('HTTP ${res.statusCode}: $body');
      }
      final lines = res.transform(utf8.decoder).transform(const LineSplitter());
      await for (final line in lines) {
        if (cancelToken?.isCancelled ?? false) break;
        if (!line.startsWith('data:')) continue;
        final data = line.substring(5).trim();
        if (data == '[DONE]' || data.isEmpty) {
          yield const ChatStreamDelta(done: true);
          break;
        }
        final parsed = jsonDecode(data) as Map<String, dynamic>;
        final err = parsed['error'];
        if (err != null) {
          final msg = err is Map<String, dynamic>
              ? (err['message']?.toString() ?? err.toString())
              : err.toString();
          throw HttpException(msg);
        }
        final usage = parsed['usage'] as Map<String, dynamic>?;
        final completionTokens =
            (usage?['completion_tokens'] as num?)?.toInt();
        final choices = (parsed['choices'] as List?) ?? const [];
        if (choices.isEmpty) {
          if (completionTokens != null) {
            yield ChatStreamDelta(completionTokens: completionTokens);
          }
          continue;
        }
        final delta = (choices.first as Map<String, dynamic>)['delta']
            as Map<String, dynamic>?;
        if (delta == null) continue;
        final content = delta['content']?.toString() ?? '';
        final reasoning = delta['reasoning_content']?.toString() ?? '';
        if (content.isNotEmpty ||
            reasoning.isNotEmpty ||
            completionTokens != null) {
          yield ChatStreamDelta(
            content: content,
            reasoning: reasoning,
            completionTokens: completionTokens,
          );
        }
      }
    } finally {
      client.close(force: true);
    }
  }
}
