import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:strust_mobile/models/chat_models.dart';
import 'package:strust_mobile/models/pairing.dart';
import 'package:strust_mobile/services/strust_client.dart';

void main() {
  late HttpServer server;
  late String baseUrl;
  Map<String, dynamic>? lastChatRequest;

  setUp(() async {
    lastChatRequest = null;
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    baseUrl = 'http://127.0.0.1:${server.port}';

    server.listen((req) async {
      final path = req.uri.path;
      if (path == '/v1/models') {
        req.response.headers.contentType = ContentType.json;
        req.response.write(jsonEncode({
          'object': 'list',
          'data': [
            {'id': 'minicpm5-15b-a2.5b', 'vision': false},
            {
              'id': 'qwen3.6-flash',
              'capabilities': {'vision': true},
            },
          ],
        }));
        await req.response.close();
        return;
      }
      if (path == '/v1/telemetry') {
        req.response.headers.contentType = ContentType.json;
        req.response.write(jsonEncode({
          'schema_version': 1,
          'model': {'name': 'minicpm5-15b-a2.5b'},
          'work': {
            'slots_effective': 4,
            'slots': [
              {'slot': 0, 'state': 'decode', 'generated': 42, 'tok_s': 88.4},
              {'slot': 1, 'state': 'idle'},
            ],
            'requests': [],
          },
          'rates': {'decode_tok_s': 88.4, 'prefill_tok_s': 748.0},
          'ram': {
            'used_bytes': 12 * 1024 * 1024 * 1024,
            'total_bytes': 64 * 1024 * 1024 * 1024,
          },
          'topology': {'mode': 'single', 'gpu_count': 1},
        }));
        await req.response.close();
        return;
      }
      if (path == '/v1/activity') {
        req.response.headers.contentType = ContentType.json;
        req.response.write(jsonEncode({
          'last_seq': 2,
          'events': [
            {'seq': 1, 'at': '14:00:00', 'request_id': 'r1', 'event': 'started'},
            {
              'seq': 2,
              'at': '14:00:01',
              'request_id': 'r1',
              'event': 'completed',
              'outcome': 'ok',
            },
          ],
        }));
        await req.response.close();
        return;
      }
      if (path == '/v1/chat/completions') {
        final body = await utf8.decodeStream(req);
        lastChatRequest = jsonDecode(body) as Map<String, dynamic>;
        req.response.headers.contentType =
            ContentType('text', 'event-stream', charset: 'utf-8');
        req.response.write(
          'data: ${jsonEncode({'choices': [{'delta': {'reasoning_content': 'Plan first. '}}]})}\n\n',
        );
        req.response.write(
          'data: ${jsonEncode({'choices': [{'delta': {'content': 'Hello '}}]})}\n\n',
        );
        req.response.write(
          'data: ${jsonEncode({'choices': [{'delta': {'content': 'Strust!'}}], 'usage': {'completion_tokens': 3}})}\n\n',
        );
        req.response.write('data: [DONE]\n\n');
        await req.response.close();
        return;
      }
      req.response.statusCode = 404;
      await req.response.close();
    });
  });

  tearDown(() async {
    await server.close(force: true);
  });

  test(
      'probeConnection, fetchTelemetry, fetchActivity, and multimodal streamChat work end-to-end',
      () async {
    final client = StrustClient(PairingConfig(url: baseUrl, apiKey: 'test-key'));

    final probe = await client.probeConnection();
    expect(probe.models, ['minicpm5-15b-a2.5b', 'qwen3.6-flash']);
    expect(probe.hasTelemetry, isTrue);
    expect(probe.latencyMs, greaterThanOrEqualTo(0));
    expect(probe.modelVisionCapabilities['minicpm5-15b-a2.5b'], isFalse);
    expect(probe.modelVisionCapabilities['qwen3.6-flash'], isTrue);

    final snap = await client.fetchTelemetry();
    expect(snap.modelName, 'minicpm5-15b-a2.5b');
    expect(snap.decodeTokS, closeTo(88.4, 0.01));
    expect(snap.prefillTokS, closeTo(748.0, 0.01));
    expect(snap.slotsOccupied, 1);
    expect(snap.slotsTotal, 4);

    final events = await client.fetchActivity();
    expect(events.length, 2);
    expect(events.first.seq, 2);
    expect(events.first.outcome, 'ok');

    final reasoning = StringBuffer();
    final content = StringBuffer();
    int? completionTokens;
    final att = ChatAttachment(
      path: '/tmp/photo.png',
      mimeType: 'image/png',
      base64Data: 'aGVsbG8=',
      name: 'photo.png',
    );
    await for (final delta in client.streamChat(
      model: 'qwen3.6-flash',
      messages: [
        ChatMessage(role: 'user', content: 'Describe photo', attachments: [att]),
      ],
      sampling: const SamplingSettings(
        temperature: 0.4,
        topP: 0.9,
        topK: 32,
        maxTokens: 128,
        seed: 7,
        systemPrompt: 'Be brief.',
      ),
    )) {
      reasoning.write(delta.reasoning);
      content.write(delta.content);
      if (delta.completionTokens != null) {
        completionTokens = delta.completionTokens;
      }
    }

    expect(reasoning.toString(), 'Plan first. ');
    expect(content.toString(), 'Hello Strust!');
    expect(completionTokens, 3);
    expect(lastChatRequest, isNotNull);
    expect(lastChatRequest!['temperature'], 0.4);
    expect(lastChatRequest!['top_k'], 32);
    expect(lastChatRequest!['max_tokens'], 128);
    expect(lastChatRequest!['seed'], 7);
    final sentMsgs = lastChatRequest!['messages'] as List;
    expect(sentMsgs.first['role'], 'system');
    expect(sentMsgs.first['content'], 'Be brief.');
    final userContent = sentMsgs.last['content'] as List;
    expect(userContent[0], {'type': 'text', 'text': 'Describe photo'});
    expect(userContent[1], {
      'type': 'image_url',
      'image_url': {'url': 'data:image/png;base64,aGVsbG8='},
    });
  });
}
