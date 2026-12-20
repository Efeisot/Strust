import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:strust_mobile/l10n/app_strings.dart';
import 'package:strust_mobile/main.dart';
import 'package:strust_mobile/models/chat_models.dart';
import 'package:strust_mobile/models/pairing.dart';
import 'package:strust_mobile/models/telemetry.dart';
import 'package:strust_mobile/screens/connect_screen.dart';
import 'package:strust_mobile/screens/monitor_screen.dart';
import 'package:strust_mobile/services/lan_discovery.dart';
import 'package:strust_mobile/services/local_store.dart';
import 'package:strust_mobile/widgets/markdown_text.dart';
import 'package:strust_mobile/widgets/sampling_sheet.dart';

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

  test('PersistedAppState round-trips language and Conversation exports Markdown',
      () {
    final conv = Conversation(title: 'New chat', model: 'minicpm5-15b');
    conv.messages.add(ChatMessage(role: 'user', content: 'Explain MoE routing'));
    conv.messages.add(ChatMessage(
      role: 'assistant',
      reasoning: 'Check top-k sigmoid.',
      content: 'Top-k routing activates only a subset of experts.',
    ));
    conv.autoTitleFromFirstMessage();
    expect(conv.title, 'Explain MoE routing');
    expect(conv.estimatedTokens, greaterThan(0));

    final md = conv.toMarkdown();
    expect(md, contains('# Explain MoE routing'));
    expect(md, contains('## User'));
    expect(md, contains('## Assistant'));
    expect(md, contains('Check top-k sigmoid.'));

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
      language: 'tr',
    );

    final decoded = PersistedAppState.fromJson(
      jsonDecode(state.encode()) as Map<String, dynamic>,
    );
    expect(decoded.servers.length, 1);
    expect(decoded.servers.first.name, 'RX 9060 XT');
    expect(decoded.conversations.first.messages.first.content,
        'Explain MoE routing');
    expect(decoded.telemetryRefreshSeconds, 5);
    expect(decoded.language, 'tr');
  });

  test('TelemetrySnapshot parses Strata /v1/telemetry including GPU info', () {
    final snap = TelemetrySnapshot.fromJson({
      'model': {'name': 'minicpm5-15b', 'context': 8192},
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
      'ram': {
        'used_bytes': 8 * 1024 * 1024 * 1024,
        'total_bytes': 32 * 1024 * 1024 * 1024,
      },
      'gpu': {
        'name': 'AMD Radeon RX 9060 XT',
        'arch': 'gfx1200',
        'vram_used_mib': 10240,
        'vram_budget_mib': 14512,
        'experts_on_gpu': 32,
        'experts_total': 32,
        'gpu_usage_limit': 85,
      },
      'topology': {'mode': 'single', 'gpu_count': 1},
    });
    expect(snap.modelName, 'minicpm5-15b');
    expect(snap.contextLength, 8192);
    expect(snap.slotsTotal, 4);
    expect(snap.slotsOccupied, 1);
    expect(snap.activeRequests, 1);
    expect(snap.queuedRequests, 1);
    expect(snap.decodeTokS, closeTo(84.2, 0.01));
    expect(snap.prefillTokS, closeTo(1420.0, 0.01));
    expect(snap.ramUsedGiB, closeTo(8.0, 0.01));
    expect(snap.ramTotalGiB, closeTo(32.0, 0.01));
    expect(snap.gpuName, 'AMD Radeon RX 9060 XT');
    expect(snap.gpuArch, 'gfx1200');
    expect(snap.vramUsedMiB, 10240);
    expect(snap.expertsOnGpu, 32);
    expect(snap.gpuUsageLimit, 85);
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

  testWidgets('renders Strust shell, navigates all 4 tabs, and switches TR/EN',
      (tester) async {
    await tester.pumpWidget(
      StrustApp(store: MemoryLocalStore(), autoScanOnStart: false),
    );
    await tester.pumpAndSettle();

    expect(find.text('Strust'), findsOneWidget);
    expect(find.text('Chat'), findsOneWidget);
    expect(find.text('Connect'), findsOneWidget);
    expect(find.text('Monitor'), findsOneWidget);
    expect(find.text('Settings'), findsOneWidget);

    await tester.tap(find.text('Connect'));
    await tester.pumpAndSettle();
    expect(find.text('Nearby Hosts (LAN)'), findsOneWidget);
    expect(find.text('Scan QR with Camera'), findsOneWidget);
    await tester.scrollUntilVisible(
      find.text('Manual Server'),
      250,
      scrollable: find.byType(Scrollable).first,
    );
    expect(find.text('Manual Server'), findsOneWidget);

    await tester.tap(find.text('Monitor'));
    await tester.pumpAndSettle();
    expect(find.text('Live Telemetry'), findsOneWidget);
    expect(find.text('Multi-user speed estimate'), findsOneWidget);

    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    expect(find.text('Language / Dil'), findsOneWidget);
    expect(find.text('Chat & System Prompt'), findsOneWidget);

    // Switch to Turkish
    await tester.tap(find.text('Türkçe (TR)'));
    await tester.pumpAndSettle();
    expect(find.text('Sohbet'), findsOneWidget);
    expect(find.text('Bağlan'), findsOneWidget);
    expect(find.text('İzle'), findsOneWidget);
    expect(find.text('Ayarlar'), findsOneWidget);

    await tester.tap(find.text('Bağlan'));
    await tester.pumpAndSettle();
    expect(find.text('Manuel Sunucu'), findsOneWidget);
    await tester.scrollUntilVisible(
      find.text('Aynı Ağdaki Sunucular (LAN)'),
      -250,
      scrollable: find.byType(Scrollable).first,
    );
    expect(find.text('Aynı Ağdaki Sunucular (LAN)'), findsOneWidget);
    expect(find.text('Kamerayla QR Oku'), findsOneWidget);
  });

  testWidgets('ConnectScreen displays discovered LAN hosts', (tester) async {
    await tester.pumpWidget(
      AppStringsScope(
        strings: const AppStrings(AppLanguage.tr),
        child: MaterialApp(
          home: Scaffold(
            body: ConnectScreen(
              config: const PairingConfig(url: 'http://192.168.1.10:8080'),
              savedServers: const [],
              activeServerId: null,
              models: const [],
              discoveredHosts: const [
                DiscoveredHost(
                  url: 'http://192.168.1.42:8080',
                  hostname: 'rx9060-box',
                  model: 'minicpm5-15b-a2.5b',
                  backend: 'gfx1200',
                  latencyMs: 3,
                  source: 'udp',
                ),
              ],
              statusText: 'Henüz bağlı değil',
              isConnected: false,
              isBusy: false,
              latencyMs: null,
              hasTelemetry: false,
              onScanLan: () {},
              onConnect: (_) {},
              onSaveServer: (_, _) {},
              onSelectServer: (_) {},
              onDeleteServer: (_) {},
              onSelectModel: (_) {},
            ),
          ),
        ),
      ),
    );
    expect(find.text('rx9060-box'), findsOneWidget);
    expect(find.text('gfx1200'), findsOneWidget);
    expect(find.textContaining('minicpm5-15b-a2.5b'), findsOneWidget);
  });

  testWidgets('MonitorScreen displays GPU & Activity cards', (tester) async {
    final snap = TelemetrySnapshot(
      modelName: 'minicpm5-15b-a2.5b',
      decodeTokS: 62.5,
      prefillTokS: 1180.0,
      slotsOccupied: 1,
      slotsTotal: 1,
      ramUsedGiB: 10.2,
      ramTotalGiB: 64.0,
      gpuName: 'AMD Radeon RX 9060 XT',
      gpuArch: 'gfx1200',
      vramUsedMiB: 9800,
      vramBudgetMiB: 14512,
      expertsOnGpu: 256,
      expertsTotal: 256,
      gpuUsageLimit: 85,
      topologyMode: 'single',
      gpuCount: 1,
      fetchedAt: DateTime.now(),
    );
    await tester.pumpWidget(
      AppStringsScope(
        strings: const AppStrings(AppLanguage.en),
        child: MaterialApp(
          home: Scaffold(
            body: MonitorScreen(
              isConnected: true,
              telemetry: snap,
              activity: const [
                ActivityEvent(
                  seq: 1,
                  at: '14:30:00',
                  requestId: 'req-1',
                  event: 'completed',
                  outcome: 'ok',
                ),
              ],
              telemetryError: null,
              autoRefresh: false,
              refreshSeconds: 3,
              onRefreshNow: () {},
              onAutoRefreshChanged: (_) {},
            ),
          ),
        ),
      ),
    );
    expect(find.text('AMD Radeon RX 9060 XT'), findsOneWidget);
    expect(find.text('gfx1200'), findsOneWidget);
    expect(find.text('62.5 t/s'), findsOneWidget);
    await tester.scrollUntilVisible(
      find.text('completed'),
      250,
      scrollable: find.byType(Scrollable).first,
    );
    expect(find.text('completed'), findsOneWidget);
  });

  testWidgets('SamplingSheet toggles between Sampling and Advanced',
      (tester) async {
    SamplingSettings? saved;
    await tester.pumpWidget(
      AppStringsScope(
        strings: const AppStrings(AppLanguage.tr),
        child: MaterialApp(
          home: Scaffold(
            body: SamplingSheet(
              initial: const SamplingSettings(),
              onSave: (s) => saved = s,
            ),
          ),
        ),
      ),
    );
    expect(find.text('Sıcaklık (Temperature)'), findsOneWidget);
    await tester.tap(find.text('Gelişmiş'));
    await tester.pumpAndSettle();
    expect(find.text('Maks. çıktı tokenı'), findsOneWidget);
    await tester.tap(find.text('Uygula'));
    await tester.pumpAndSettle();
    expect(saved, isNotNull);
  });
}
