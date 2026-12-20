import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../models/chat_models.dart';
import '../models/pairing.dart';
import '../models/telemetry.dart';

export '../models/chat_models.dart' show ChatMessage;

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

  Future<List<String>> fetchModels() async {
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
      return data
          .whereType<Map<String, dynamic>>()
          .map((e) => e['id']?.toString() ?? '')
          .where((id) => id.isNotEmpty)
          .toList();
    } finally {
      client.close(force: true);
    }
  }

  Future<ConnectionProbeResult> probeConnection() async {
    final sw = Stopwatch()..start();
    final models = await fetchModels();
    sw.stop();
    var hasTelemetry = false;
    try {
      await fetchTelemetry();
      hasTelemetry = true;
    } catch (_) {
      hasTelemetry = false;
    }
    return ConnectionProbeResult(
      models: models,
      latencyMs: sw.elapsedMilliseconds,
      hasTelemetry: hasTelemetry,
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

      final apiMessages = <Map<String, String>>[];
      final sys = sampling.systemPrompt.trim();
      if (sys.isNotEmpty) {
        apiMessages.add({'role': 'system', 'content': sys});
      }
      for (final m in messages) {
        apiMessages.add({'role': m.role, 'content': m.content});
      }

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
