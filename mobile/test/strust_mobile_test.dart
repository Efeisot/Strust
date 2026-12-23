import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:strust_mobile/l10n/app_strings.dart';
import 'package:strust_mobile/main.dart';
import 'package:strust_mobile/models/chat_models.dart';
import 'package:strust_mobile/models/pairing.dart';
import 'package:strust_mobile/models/telemetry.dart';
import 'package:strust_mobile/screens/chat_screen.dart';
import 'package:strust_mobile/screens/connect_screen.dart';
import 'package:strust_mobile/screens/monitor_screen.dart';
import 'package:strust_mobile/screens/settings_screen.dart';
import 'package:strust_mobile/services/lan_discovery.dart';
import 'package:strust_mobile/services/local_store.dart';
import 'package:strust_mobile/services/strust_client.dart';
import 'package:strust_mobile/theme/strust_theme.dart';
import 'package:strust_mobile/widgets/chat_history_drawer.dart';
import 'package:strust_mobile/widgets/m3e_widgets.dart';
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

  test(
      'PersistedAppState round-trips themeMode, pinned, attachments, and Markdown',
      () {
    final att = ChatAttachment(
      id: 'att-1',
      path: '/tmp/sample.png',
      mimeType: 'image/png',
      base64Data: 'iVBORw0KGgo=',
      name: 'sample.png',
    );
    final conv = Conversation(
      title: 'New chat',
      model: 'minicpm5-v',
      pinned: true,
    );
    conv.messages.add(ChatMessage(
      role: 'user',
      content: 'Explain MoE routing',
      attachments: [att],
    ));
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
    expect(md, contains('[Image: sample.png]'));
    expect(md, contains('## Assistant'));
    expect(md, contains('Check top-k sigmoid.'));

    final state = PersistedAppState(
      servers: [
        SavedServer(
          id: 'srv-1',
          name: 'RX 9060 XT',
          url: 'http://192.168.1.10:8080',
          model: 'minicpm5-v',
          lastUsed: DateTime.utc(2026, 12, 20),
        ),
      ],
      activeServerId: 'srv-1',
      conversations: [conv],
      activeConversationId: conv.id,
      telemetryRefreshSeconds: 5,
      language: 'tr',
      themeMode: 'light',
      colorPalette: 'emerald',
      allowImageUploads: true,
    );

    final encodedMap = jsonDecode(state.encode()) as Map<String, dynamic>;
    expect(encodedMap['colorPalette'], 'emerald');
    final decoded = PersistedAppState.fromJson(encodedMap);
    expect(decoded.servers.length, 1);
    expect(decoded.servers.first.name, 'RX 9060 XT');
    expect(decoded.conversations.first.pinned, isTrue);
    expect(decoded.conversations.first.messages.first.content,
        'Explain MoE routing');
    expect(decoded.conversations.first.messages.first.attachments.length, 1);
    expect(
      decoded.conversations.first.messages.first.attachments.first.mimeType,
      'image/png',
    );
    expect(decoded.telemetryRefreshSeconds, 5);
    expect(decoded.language, 'tr');
    expect(decoded.themeMode, 'light');
    expect(decoded.colorPalette, 'emerald');
    expect(decoded.allowImageUploads, isTrue);

    // Backwards compatibility: missing or unknown colorPalette defaults to copper.
    final legacy = PersistedAppState.fromJson(const {'language': 'en'});
    expect(legacy.colorPalette, 'copper');
    final unknown = PersistedAppState.fromJson(const {'colorPalette': 'neon'});
    expect(unknown.colorPalette, 'copper');
  });

  test('supportsVision detects vision models, server capabilities, and override',
      () {
    expect(supportsVision(model: 'minicpm5-15b'), isFalse);
    expect(supportsVision(model: 'qwen3.6-flash'), isFalse);
    expect(supportsVision(model: 'qwen2.5-vl-7b'), isTrue);
    expect(supportsVision(model: 'qwen3-vl-8b'), isTrue);
    expect(supportsVision(model: 'minicpm-v-2.6'), isTrue);
    expect(supportsVision(model: 'minicpm5-v'), isTrue);
    expect(supportsVision(model: 'llava-v1.6-mistral'), isTrue);
    expect(supportsVision(model: 'gemma-3-12b-it'), isTrue);
    expect(supportsVision(model: 'pixtral-12b'), isTrue);
    expect(supportsVision(model: 'nemochonk'), isTrue);
    expect(supportsVision(model: 'internvl2.5-8b'), isTrue);
    expect(supportsVision(model: 'llama-3.2-11b-vision'), isTrue);
    expect(supportsVision(model: 'custom-vl'), isTrue);
    expect(
      supportsVision(model: 'minicpm5-15b', serverReportsVision: true),
      isTrue,
    );
    expect(
      supportsVision(model: 'minicpm5-15b', forceEnable: true),
      isTrue,
    );
  });

  test('StrustClient.buildApiMessages creates OpenAI multimodal payload', () {
    final att = ChatAttachment(
      path: '/tmp/cat.jpg',
      mimeType: 'image/jpeg',
      base64Data: 'QUJD',
      name: 'cat.jpg',
    );
    final msgs = [
      ChatMessage(role: 'user', content: 'What is this?', attachments: [att]),
      ChatMessage(role: 'assistant', content: 'A cat.'),
    ];

    final api = StrustClient.buildApiMessages(msgs, systemPrompt: 'Be helpful.');
    expect(api.length, 3);
    expect(api[0], {'role': 'system', 'content': 'Be helpful.'});
    expect(api[1]['role'], 'user');
    final parts = api[1]['content'] as List;
    expect(parts.length, 2);
    expect(parts[0], {'type': 'text', 'text': 'What is this?'});
    expect(parts[1], {
      'type': 'image_url',
      'image_url': {'url': 'data:image/jpeg;base64,QUJD'},
    });
    expect(api[2], {'role': 'assistant', 'content': 'A cat.'});
  });

  test('TelemetrySnapshot parses Strata /v1/telemetry including GPU & vision',
      () {
    final snap = TelemetrySnapshot.fromJson({
      'model': {'name': 'minicpm5-v', 'context': 8192, 'vision': true},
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
    expect(snap.modelName, 'minicpm5-v');
    expect(snap.contextLength, 8192);
    expect(snap.supportsVision, isTrue);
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

  test('StrustTheme builds Material 3 Light and Dark themes for all 7 palettes', () {
    final light = StrustTheme.light();
    final dark = StrustTheme.dark();
    expect(light.useMaterial3, isTrue);
    expect(light.brightness, Brightness.light);
    expect(dark.useMaterial3, isTrue);
    expect(dark.brightness, Brightness.dark);
    expect(light.colorScheme.surface, isNot(equals(dark.colorScheme.surface)));

    expect(StrustColorPalette.values.length, 7);
    final customDynamic = ColorScheme.fromSeed(
      seedColor: const Color(0xFF00BCD4),
      brightness: Brightness.light,
    );

    // Dynamic uses provided scheme when available and falls back to copper.
    expect(
      StrustTheme.light(customDynamic, StrustColorPalette.dynamic)
          .colorScheme
          .primary,
      equals(customDynamic.primary),
    );
    expect(
      StrustTheme.light(null, StrustColorPalette.dynamic).colorScheme.primary,
      equals(StrustTheme.light(null, StrustColorPalette.copper)
          .colorScheme
          .primary),
    );

    // Non-dynamic palettes override dynamicScheme with their own seed.
    final seededPrimaries = <Color>{};
    for (final palette in StrustColorPalette.values) {
      final pLight = StrustTheme.light(customDynamic, palette);
      final pDark = StrustTheme.dark(null, palette);
      expect(pLight.useMaterial3, isTrue);
      expect(pLight.brightness, Brightness.light);
      expect(pDark.useMaterial3, isTrue);
      expect(pDark.brightness, Brightness.dark);
      if (palette != StrustColorPalette.dynamic) {
        expect(
          pLight.colorScheme.primary,
          isNot(equals(customDynamic.primary)),
        );
        seededPrimaries.add(pLight.colorScheme.primary);
      }
    }
    expect(seededPrimaries.length, 6);
    expect(parseStrustColorPalette(null), StrustColorPalette.copper);
    expect(parseStrustColorPalette('unknown'), StrustColorPalette.copper);
    for (final palette in StrustColorPalette.values) {
      expect(
        parseStrustColorPalette(strustColorPaletteCode(palette)),
        palette,
      );
    }
  });

  testWidgets('MarkdownText renders fenced code block with language badge',
      (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: StrustTheme.light(),
        home: const Scaffold(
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

  testWidgets(
      'renders Strust shell, navigates all 4 tabs, switches TR/EN & Light/Dark themes',
      (tester) async {
    final store = MemoryLocalStore();
    await tester.pumpWidget(
      StrustApp(store: store, autoScanOnStart: false),
    );
    await tester.pumpAndSettle();

    expect(find.text('Strust'), findsOneWidget);
    expect(find.text('Chat'), findsOneWidget);
    expect(find.text('Connect'), findsOneWidget);
    expect(find.text('Monitor'), findsOneWidget);
    expect(find.text('Settings'), findsOneWidget);
    // Vision attach button is visible in composer
    expect(find.byIcon(Icons.add_photo_alternate_outlined), findsOneWidget);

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
    expect(find.text('Appearance & Theme'), findsOneWidget);
    expect(find.text('Language / Dil'), findsOneWidget);
    expect(find.text('Chat & System Prompt'), findsOneWidget);

    // Switch theme to Light and verify Brightness.light + persistence
    await tester.tap(find.text('Light'));
    await tester.pumpAndSettle();
    var app = tester.widget<MaterialApp>(find.byType(MaterialApp));
    expect(app.themeMode, ThemeMode.light);
    expect((await store.load()).themeMode, 'light');

    // Switch theme to Dark and verify Brightness.dark + persistence
    await tester.tap(find.text('Dark'));
    await tester.pumpAndSettle();
    app = tester.widget<MaterialApp>(find.byType(MaterialApp));
    expect(app.themeMode, ThemeMode.dark);
    expect((await store.load()).themeMode, 'dark');

    // Verify Color Theme selector renders and updates theme + persists instantly
    expect(find.text('Color Theme'), findsOneWidget);
    final copperPrimary = app.darkTheme!.colorScheme.primary;
    await tester.tap(find.byKey(const ValueKey('palette_emerald')));
    await tester.pumpAndSettle();
    app = tester.widget<MaterialApp>(find.byType(MaterialApp));
    expect(app.darkTheme!.colorScheme.primary, isNot(equals(copperPrimary)));
    expect(
      app.darkTheme!.colorScheme.primary,
      equals(StrustTheme.dark(null, StrustColorPalette.emerald)
          .colorScheme
          .primary),
    );
    expect((await store.load()).colorPalette, 'emerald');

    // Toggle "Allow image uploads"
    final settingsScroll = find
        .descendant(
          of: find.byType(SettingsScreen),
          matching: find.byType(Scrollable),
        )
        .first;
    await tester.scrollUntilVisible(
      find.text('Allow image uploads'),
      150,
      scrollable: settingsScroll,
    );
    await tester.ensureVisible(find.text('Allow image uploads'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Allow image uploads'));
    await tester.pumpAndSettle();
    expect((await store.load()).allowImageUploads, isTrue);

    // Switch to Turkish
    await tester.scrollUntilVisible(
      find.text('Türkçe (TR)'),
      -150,
      scrollable: settingsScroll,
    );
    await tester.ensureVisible(find.text('Türkçe (TR)'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Türkçe (TR)'));
    await tester.pumpAndSettle();
    expect(find.text('Sohbet'), findsOneWidget);
    expect(find.text('Bağlan'), findsOneWidget);
    expect(find.text('İzle'), findsOneWidget);
    expect(find.text('Ayarlar'), findsOneWidget);
    await tester.scrollUntilVisible(
      find.text('Sistem'),
      -150,
      scrollable: settingsScroll,
    );
    expect(find.text('Sistem'), findsOneWidget);
    expect(find.text('Koyu'), findsOneWidget);
    expect(find.text('Açık'), findsOneWidget);
    expect(find.text('Renk Teması'), findsOneWidget);
    expect(find.text('Dinamik'), findsOneWidget);
    expect(find.text('Bakır'), findsOneWidget);
    expect(find.text('Zümrüt'), findsOneWidget);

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

  testWidgets('ChatHistoryDrawer groups, searches, pins, renames, and deletes',
      (tester) async {
    final now = DateTime.now();
    final convPinned = Conversation(
      id: 'c1',
      title: 'Rust Kernel Notes',
      model: 'minicpm5-15b',
      pinned: true,
      updatedAt: now.subtract(const Duration(days: 5)),
      messages: [ChatMessage(role: 'user', content: 'Explain io_uring')],
    );
    final convToday = Conversation(
      id: 'c2',
      title: 'Vision Test',
      model: 'qwen3-vl',
      updatedAt: now,
      messages: [ChatMessage(role: 'user', content: 'Describe photo')],
    );
    final convYesterday = Conversation(
      id: 'c3',
      title: 'Yesterday Chat',
      model: 'minicpm5-15b',
      updatedAt: now.subtract(const Duration(days: 1)),
    );
    final convEarlier = Conversation(
      id: 'c4',
      title: 'Old Session',
      model: 'gemma-3',
      updatedAt: now.subtract(const Duration(days: 4)),
    );

    final conversations = [convPinned, convToday, convYesterday, convEarlier];
    String? pinnedToggled;
    String? renamedId;
    String? renamedTitle;
    String? deletedId;
    String? selectedId;

    await tester.pumpWidget(
      AppStringsScope(
        strings: const AppStrings(AppLanguage.en),
        child: MaterialApp(
          theme: StrustTheme.dark(),
          home: Scaffold(
            body: ChatHistoryDrawer(
              conversations: conversations,
              activeConversationId: 'c2',
              onNewConversation: () {},
              onSelectConversation: (id) => selectedId = id,
              onTogglePin: (id) => pinnedToggled = id,
              onRenameConversation: (id, t) {
                renamedId = id;
                renamedTitle = t;
              },
              onDeleteConversation: (id) => deletedId = id,
            ),
          ),
        ),
      ),
    );

    expect(find.text('New Chat'), findsOneWidget);
    expect(find.text('Pinned'), findsOneWidget);
    expect(find.text('Today'), findsOneWidget);
    expect(find.text('Yesterday'), findsOneWidget);
    expect(find.text('Earlier'), findsOneWidget);
    expect(find.text('Rust Kernel Notes'), findsOneWidget);
    expect(find.text('Vision Test'), findsOneWidget);
    expect(find.text('qwen3-vl'), findsOneWidget);

    // Search filters by message content ("io_uring" is inside c1)
    await tester.enterText(find.byType(TextField), 'io_uring');
    await tester.pumpAndSettle();
    expect(find.text('Rust Kernel Notes'), findsOneWidget);
    expect(find.text('Vision Test'), findsNothing);

    // Clear search
    await tester.tap(find.byIcon(Icons.close));
    await tester.pumpAndSettle();
    expect(find.text('Vision Test'), findsOneWidget);

    // Open menu on first item (Rust Kernel Notes - pinned) and tap Unpin
    await tester.tap(find.byIcon(Icons.more_vert).first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Unpin'));
    await tester.pumpAndSettle();
    expect(pinnedToggled, 'c1');

    // Open menu on first item and Rename
    await tester.tap(find.byIcon(Icons.more_vert).first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Rename'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, 'Renamed Chat');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(renamedId, 'c1');
    expect(renamedTitle, 'Renamed Chat');

    // Open menu on first item and Delete
    await tester.tap(find.byIcon(Icons.more_vert).first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    expect(deletedId, 'c1');

    // Tap conversation tile to select
    await tester.tap(find.text('Vision Test'));
    await tester.pumpAndSettle();
    expect(selectedId, 'c2');
  });

  testWidgets('ChatScreen renders image attachments inside user bubble',
      (tester) async {
    final conv = Conversation(
      id: 'vis-1',
      model: 'qwen3-vl',
      messages: [
        ChatMessage(
          role: 'user',
          content: 'Check this image',
          attachments: [
            ChatAttachment(
              path: '/tmp/test.png',
              mimeType: 'image/png',
              base64Data: 'invalid-or-placeholder',
              name: 'diagram.png',
            ),
          ],
        ),
      ],
    );

    await tester.pumpWidget(
      AppStringsScope(
        strings: const AppStrings(AppLanguage.en),
        child: MaterialApp(
          theme: StrustTheme.light(),
          home: Scaffold(
            body: ChatScreen(
              conversation: conv,
              conversations: [conv],
              models: const ['qwen3-vl'],
              activeModel: 'qwen3-vl',
              sampling: const SamplingSettings(),
              isStreaming: false,
              isConnected: true,
              visionSupported: true,
              onSend: (_, {attachments = const []}) {},
              onStop: () {},
              onRegenerate: () {},
              onDeleteMessage: (_) {},
              onNewConversation: () {},
              onSelectConversation: (_) {},
              onDeleteConversation: (_) {},
              onSelectModel: (_) {},
              onSamplingChanged: (_) {},
              onOpenConnect: () {},
            ),
          ),
        ),
      ),
    );
    expect(find.text('Check this image'), findsOneWidget);
    expect(find.text('diagram.png'), findsOneWidget);
  });

  testWidgets('ConnectScreen displays discovered LAN hosts', (tester) async {
    await tester.pumpWidget(
      AppStringsScope(
        strings: const AppStrings(AppLanguage.tr),
        child: MaterialApp(
          theme: StrustTheme.dark(),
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
          theme: StrustTheme.light(),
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
          theme: StrustTheme.dark(),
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

  testWidgets('M3eGroupedList uses expressive segmented radii and M3eFloatingNavBar switches tabs',
      (tester) async {
    expect(m3eGroupItemRadius(0, 1), BorderRadius.circular(24));
    expect(
      m3eGroupItemRadius(0, 3),
      const BorderRadius.vertical(
        top: Radius.circular(24),
        bottom: Radius.circular(6),
      ),
    );
    expect(m3eGroupItemRadius(1, 3), BorderRadius.circular(6));
    expect(
      m3eGroupItemRadius(2, 3),
      const BorderRadius.vertical(
        top: Radius.circular(6),
        bottom: Radius.circular(24),
      ),
    );

    var selected = 0;
    await tester.pumpWidget(
      MaterialApp(
        theme: StrustTheme.light(),
        home: StatefulBuilder(
          builder: (ctx, setState) => Scaffold(
            body: ListView(
              children: const [
                M3ePageHeader(title: 'Preferences'),
                M3eSectionHeader(title: 'Group'),
                M3eGroupedList(
                  items: [
                    M3eGroupedTile(title: Text('First')),
                    M3eGroupedTile(title: Text('Middle')),
                    M3eGroupedTile(title: Text('Last')),
                  ],
                ),
              ],
            ),
            bottomNavigationBar: M3eFloatingNavBar(
              selectedIndex: selected,
              onDestinationSelected: (i) => setState(() => selected = i),
              destinations: const [
                M3eNavDestination(
                  icon: Icons.chat_bubble_outline,
                  selectedIcon: Icons.chat_bubble,
                  label: 'Chat',
                ),
                M3eNavDestination(
                  icon: Icons.settings_outlined,
                  selectedIcon: Icons.settings,
                  label: 'Settings',
                ),
              ],
            ),
          ),
        ),
      ),
    );
    expect(find.text('Preferences'), findsOneWidget);
    expect(find.text('First'), findsOneWidget);
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    expect(selected, 1);
  });
}
