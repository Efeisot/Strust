import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../models/pairing.dart';

class ChatMessage {
  final String role;
  String content;
  String reasoning;
  double? decodeTokS;

  ChatMessage({
    required this.role,
    required this.content,
    this.reasoning = '',
    this.decodeTokS,
  });
}

class StrustClient {
  final PairingConfig config;

  StrustClient(this.config);

  void _applyHeaders(HttpClientRequest req) {
    req.headers.contentType = ContentType.json;
    if (config.apiKey != null && config.apiKey!.isNotEmpty) {
      req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${config.apiKey}');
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

  /// Stream content deltas from an OpenAI-compatible `/v1/chat/completions` endpoint.
  Stream<Map<String, String>> streamChat({
    required String model,
    required List<ChatMessage> messages,
  }) async* {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 10);
    try {
      final uri = Uri.parse('${config.url}/v1/chat/completions');
      final req = await client.postUrl(uri);
      _applyHeaders(req);
      final payload = {
        'model': model,
        'stream': true,
        'messages': messages
            .map((m) => {'role': m.role, 'content': m.content})
            .toList(),
      };
      req.write(jsonEncode(payload));
      final res = await req.close();
      if (res.statusCode >= 400) {
        final body = await utf8.decodeStream(res);
        throw HttpException('HTTP ${res.statusCode}: $body');
      }
      final lines = res.transform(utf8.decoder).transform(const LineSplitter());
      await for (final line in lines) {
        if (!line.startsWith('data:')) continue;
        final data = line.substring(5).trim();
        if (data == '[DONE]' || data.isEmpty) break;
        final parsed = jsonDecode(data) as Map<String, dynamic>;
        final choices = (parsed['choices'] as List?) ?? const [];
        if (choices.isEmpty) continue;
        final delta =
            (choices.first as Map<String, dynamic>)['delta'] as Map<String, dynamic>?;
        if (delta == null) continue;
        final content = delta['content']?.toString() ?? '';
        final reasoning = delta['reasoning_content']?.toString() ?? '';
        if (content.isNotEmpty || reasoning.isNotEmpty) {
          yield {'content': content, 'reasoning': reasoning};
        }
      }
    } finally {
      client.close(force: true);
    }
  }
}
