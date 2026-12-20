import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:strust_mobile/main.dart';
import 'package:strust_mobile/models/chat_models.dart';
import 'package:strust_mobile/models/pairing.dart';
import 'package:strust_mobile/models/telemetry.dart';
import 'package:strust_mobile/services/local_store.dart';
import 'package:strust_mobile/widgets/markdown_text.dart';

void main() {
  test('parses strata qr JSON payload and plain URLs', () {
    final jsonCfg = PairingConfig.parse(
      '{"type":"strust-connect","version":1,"url":"http://192.168.1.50:8080/","model":"minicpm5-15b","api_key":"sk-123"}',
    );
    expect(jsonCfg, isNotNull);
    expect(jsonCfg!.url, 'http://192.168.1.50:8080');
    expect(jsonCfg.model, 'minicpm5-15b');
    expect(jsonCfg.apiKey, 'sk-123');

    final urlCfg = PairingConfig.parse('192.168.1.50:8080');
    expect(urlCfg, isNotNull);
    expect(urlCfg!.url, 'http://192.168.1.50:8080');
    expect(PairingConfig.parse('   '), isNull);
  });

  test('estimates multi-user throughput honoring gpu duty limit', () {
    final rows100 =
        estimateMultiUserSpeed(baseTokS: 100, gpuUsageLimitPercent: 100);
    expect(rows100.first.perUserTokS, closeTo(100.0, 0.01));
    expect(rows100[2].totalTokS, greaterThan(100.0));
    expect(rows100[2].perUserTokS, lessThan(100.0));

    final rows80 =
        estimateMultiUserSpeed(baseTokS: 100, gpuUsageLimitPercent: 80);
    expect(rows80.first.perUserTokS, closeTo(80.0, 0.01));
  });

  test('SamplingSettings serializes and builds request fields', () {
    const s = SamplingSettings(
      temperature: 0.35,
      topP: 0.85,
      topK: 0,
      repeatPenalty: 1.1,
      maxTokens: 512,
      seed: 42,
      systemPrompt: 'Be concise.',
      showThinking: false,
    );
    final roundTrip = SamplingSettings.fromJson(s.toJson());
    expect(roundTrip.temperature, closeTo(0.35, 0.001));
    expect(roundTrip.maxTokens, 512);
    expect(roundTrip.seed, 42);
    expect(roundTrip.systemPrompt, 'Be concise.');
    expect(roundTrip.showThinking, isFalse);

    final req = roundTrip.toRequestFields();
    expect(req['temperature'], 0.35);
    expect(req.containsKey('top_k'), isFalse);
    expect(req['max_tokens'], 512);
    expect(req['seed'], 42);
  });

  test('PersistedAppState and Conversation round-trip cleanly', () {
    final conv = Conversation(title: 'New chat', model: 'minicpm5-15b');
    conv.messages.add(ChatMessage(role: 'user', content: 'Explain MoE routing'));
    conv.autoTitleFromFirstMessage();
    expect(conv.title, 'Explain MoE routing');
    expect(conv.estimatedTokens, greaterThan(0));

    final state = PersistedAppState(
      servers: [
        SavedServer(
          id: 'srv-1',
          name: 'RX 9060 XT',
          url: 'http://192.168.1.10:8080',
          model: 'minicpm5-15b',
          lastUsed: DateTime.utc(2026, 12, 20),
        ),
      ],
      activeServerId: 'srv-1',
      conversations: [conv],
      activeConversationId: conv.id,
      telemetryRefreshSeconds: 5,
    );

    final decoded = PersistedAppState.fromJson(
      jsonDecode(state.encode()) as Map<String, dynamic>,
    );
    expect(decoded.servers.length, 1);
    expect(decoded.servers.first.name, 'RX 9060 XT');
    expect(decoded.conversations.first.messages.first.content,
        'Explain MoE routing');
    expect(decoded.telemetryRefreshSeconds, 5);
  });

  test('TelemetrySnapshot parses Strata /v1/telemetry shape', () {
    final snap = TelemetrySnapshot.fromJson({
      'model': {'name': 'minicpm5-15b'},
      'work': {
        'slots_effective': 4,
        'slots': [
          {'slot': 0, 'state': 'decode', 'generated': 120, 'tok_s': 84.2},
          {'slot': 1, 'state': 'idle'},
        ],
        'requests': [
          {'id': 'r1', 'state': 'running'},
          {'id': 'r2', 'state': 'queued'},
        ],
      },
      'rates': {'decode_tok_s': 84.2, 'prefill_tok_s': 1420.0},
      'ram': {'used_bytes': 8 * 1024 * 1024 * 1024, 'total_bytes': 32 * 1024 * 1024 * 1024},
      'topology': {'mode': 'single', 'gpu_count': 1},
    });
    expect(snap.modelName, 'minicpm5-15b');
    expect(snap.slotsTotal, 4);
    expect(snap.slotsOccupied, 1);
    expect(snap.activeRequests, 1);
    expect(snap.queuedRequests, 1);
    expect(snap.decodeTokS, closeTo(84.2, 0.01));
    expect(snap.prefillTokS, closeTo(1420.0, 0.01));
    expect(snap.ramUsedGiB, closeTo(8.0, 0.01));
    expect(snap.ramTotalGiB, closeTo(32.0, 0.01));
    expect(snap.gpuCount, 1);

    final ev = ActivityEvent.fromJson({
      'seq': 7,
      'at': '12:00:01',
      'request_id': 'req-7',
      'event': 'completed',
      'outcome': 'ok',
    });
    expect(ev.seq, 7);
    expect(ev.outcome, 'ok');
  });

  testWidgets('MarkdownText renders fenced code block with language badge',
      (tester) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: MarkdownText(
            text: 'Here is code:\n```rust\nfn main() {}\n```',
          ),
        ),
      ),
    );
    expect(find.text('rust'), findsOneWidget);
    expect(find.text('Copy'), findsOneWidget);
    expect(find.textContaining('fn main()'), findsOneWidget);
  });

  testWidgets('renders Strust shell and navigates all 4 tabs', (tester) async {
    await tester.pumpWidget(StrustApp(store: MemoryLocalStore()));
    await tester.pumpAndSettle();

    expect(find.text('Strust'), findsOneWidget);
    expect(find.text('Chat'), findsOneWidget);
    expect(find.text('Connect'), findsOneWidget);
    expect(find.text('Monitor'), findsOneWidget);
    expect(find.text('Settings'), findsOneWidget);

    await tester.tap(find.text('Connect'));
    await tester.pumpAndSettle();
    expect(find.text('Pair with strata qr'), findsOneWidget);
    expect(find.text('Manual Server'), findsOneWidget);

    await tester.tap(find.text('Monitor'));
    await tester.pumpAndSettle();
    expect(find.text('Live Telemetry'), findsOneWidget);
    expect(find.text('Multi-user speed estimate'), findsOneWidget);

    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    expect(find.text('Chat & System Prompt'), findsOneWidget);
    expect(find.text('Sampling Defaults'), findsOneWidget);
    await tester.scrollUntilVisible(
      find.text('Storage & Data'),
      300,
      scrollable: find.byType(Scrollable).last,
    );
    expect(find.text('Storage & Data'), findsOneWidget);
  });
}
