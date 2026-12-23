import 'package:material_ui/material_ui.dart';

enum AppLanguage { en, tr }

AppLanguage parseAppLanguage(String? code) {
  if (code == 'tr') return AppLanguage.tr;
  return AppLanguage.en;
}

class AppStrings {
  final AppLanguage lang;

  const AppStrings(this.lang);

  bool get isTr => lang == AppLanguage.tr;
  String get code => isTr ? 'tr' : 'en';

  // Navigation & AppBar
  String get tabChat => isTr ? 'Sohbet' : 'Chat';
  String get tabConnect => isTr ? 'Bağlan' : 'Connect';
  String get tabMonitor => isTr ? 'İzle' : 'Monitor';
  String get tabSettings => isTr ? 'Ayarlar' : 'Settings';
  String get noModel => isTr ? 'model yok' : 'no model';
  String get notConnectedYet => isTr ? 'Henüz bağlı değil' : 'Not connected yet';
  String connectingTo(String url) =>
      isTr ? '$url adresine bağlanılıyor...' : 'Connecting to $url...';
  String connectedModels(int n) =>
      isTr ? 'Bağlı · $n model' : 'Connected · $n model(s)';
  String connectionFailed(String e) =>
      isTr ? 'Bağlantı hatası: $e' : 'Connection failed: $e';
  String savedServerMsg(String name) =>
      isTr ? '"$name" kaydedildi' : 'Saved "$name"';
  String get conversationsCleared =>
      isTr ? 'Sohbetler temizlendi' : 'Conversations cleared';

  // Chat screen & History Drawer
  String get conversations => isTr ? 'Sohbetler' : 'Conversations';
  String get chatHistory => isTr ? 'Sohbet Geçmişi' : 'Chat History';
  String get newLabel => isTr ? 'Yeni' : 'New';
  String get newChat => isTr ? 'Yeni sohbet' : 'New chat';
  String get newChatTitle => isTr ? 'Yeni Sohbet' : 'New Chat';
  String get searchConversationsHint =>
      isTr ? 'Sohbet veya mesajlarda ara…' : 'Search chats or messages…';
  String get noMatchingConversations =>
      isTr ? 'Eşleşen sohbet bulunamadı.' : 'No matching conversations.';
  String get groupPinned => isTr ? 'Sabitlenenler' : 'Pinned';
  String get groupToday => isTr ? 'Bugün' : 'Today';
  String get groupYesterday => isTr ? 'Dün' : 'Yesterday';
  String get groupEarlier => isTr ? 'Daha Eski' : 'Earlier';
  String get pinAction => isTr ? 'Sabitle' : 'Pin';
  String get unpinAction => isTr ? 'Sabitlemeyi kaldır' : 'Unpin';
  String get renameAction => isTr ? 'Yeniden adlandır' : 'Rename';
  String get renameConversationTitle =>
      isTr ? 'Sohbeti yeniden adlandır' : 'Rename conversation';
  String get conversationTitleLabel =>
      isTr ? 'Sohbet başlığı' : 'Conversation title';
  String get cancel => isTr ? 'İptal' : 'Cancel';
  String get selectModel => isTr ? 'Model seç' : 'Select model';
  String get responseSettings => isTr ? 'Yanıt ayarları' : 'Response settings';
  String get messageHint => isTr ? 'Strust\'a yaz...' : 'Message Strust...';
  String get addCaptionHint =>
      isTr ? 'Görselle ilgili bir soru ekle…' : 'Ask about this image…';
  String get stopGeneration => isTr ? 'Üretimi durdur' : 'Stop generation';
  String get sendMessage => isTr ? 'Mesaj gönder' : 'Send message';
  String get readyToChat => isTr ? 'Sohbete hazır' : 'Ready to chat';
  String get greetingHello => isTr ? 'Merhaba' : 'Hello';
  String get connectPageTitle =>
      isTr ? 'Sunucu Bağlantısı' : 'Server Connection';
  String get settingsPageTitle => isTr ? 'Uygulama Ayarları' : 'Preferences';
  String get connectToServerTitle =>
      isTr ? 'Bir Strata sunucusuna bağlan' : 'Connect to a Strata server';
  String get readyToChatHint => isTr
      ? 'Bir başlangıç sorusu seç veya aşağıya yaz.'
      : 'Pick a starter prompt or type a message below.';
  String get connectToServerHint => isTr
      ? 'Bağlan sekmesinden QR okut, ağdaki sunucuyu seç veya elle ekle.'
      : 'Scan a QR code, pick a LAN host, or enter a URL on the Connect tab.';
  String get openConnect => isTr ? 'Bağlan sekmesini aç' : 'Open Connect';
  String get thinkingActive => isTr ? 'Düşünüyor…' : 'Thinking…';
  String get thinkingTitle => isTr ? 'Düşünce' : 'Thinking';
  String get generating => isTr ? 'Üretiliyor…' : 'Generating…';
  String get copyMessage => isTr ? 'Mesajı kopyala' : 'Copy message';
  String get copiedToClipboard =>
      isTr ? 'Panoya kopyalandı' : 'Copied to clipboard';
  String get codeCopied => isTr ? 'Kod kopyalandı' : 'Code copied';
  String get copyLabel => isTr ? 'Kopyala' : 'Copy';
  String get regenerate => isTr ? 'Yeniden üret' : 'Regenerate';
  String get delete => isTr ? 'Sil' : 'Delete';
  String get exportMarkdown =>
      isTr ? 'Markdown olarak kopyala' : 'Copy as Markdown';
  String get markdownCopied =>
      isTr ? 'Sohbet Markdown olarak kopyalandı' : 'Conversation copied as Markdown';
  String get errorPrefix => isTr ? 'Hata' : 'Error';

  // Vision / Image uploads
  String get attachImage => isTr ? 'Görsel ekle' : 'Attach image';
  String get visionDisabledHint => isTr
      ? 'Etkin model görsel olarak algılanmadı. Ayarlar > Görsel yüklemeye izin ver seçeneğini açarak etkinleştirebilirsiniz.'
      : 'Active model is not detected as vision-capable. Enable "Allow image uploads" in Settings to override.';
  String get pickFromGallery => isTr ? 'Galeriden seç' : 'Choose from Gallery';
  String get takePhoto => isTr ? 'Kamera ile çek' : 'Take a Photo';
  String get chooseImageTitle => isTr ? 'Görsel Seç' : 'Choose Image';
  String get browseFile => isTr ? 'Dosya Seç…' : 'Browse File…';
  String get imagePathLabel =>
      isTr ? 'Görsel dosya yolu' : 'Image file path';
  String get imagePathHint => '/home/user/picture.png';
  String get invalidImageFile => isTr
      ? 'Geçerli bir görsel dosyası seçin veya yolunu girin.'
      : 'Select or enter a valid image file path.';
  String get removeAttachment => isTr ? 'Görseli kaldır' : 'Remove image';
  String get imagePreviewTitle => isTr ? 'Görsel Önizleme' : 'Image Preview';

  List<String> get starterPrompts => isTr
      ? const [
          'MoE uzman aktarımının VRAM tasarrufunu özetle.',
          'Rust CLI alt komut ayrıştırıcı örneği yaz.',
          'Prefill ve decode darboğazlarını açıkla.',
        ]
      : const [
          'Summarize how MoE expert offloading saves VRAM.',
          'Write a clean Rust CLI subcommand parser example.',
          'Explain prefill vs decode throughput bottlenecks.',
        ];
  String convSubtitle(int msgs, int toks) =>
      isTr ? '$msgs mesaj · ~$toks tok' : '$msgs msg · ~$toks tok';
  String contextTooltip(int used, int limit) => isTr
      ? 'Bağlam: ~$used / $limit token'
      : 'Context: ~$used / $limit tokens';

  // Sampling sheet
  String get reset => isTr ? 'Sıfırla' : 'Reset';
  String get tabSampling => isTr ? 'Örnekleme' : 'Sampling';
  String get tabAdvanced => isTr ? 'Gelişmiş' : 'Advanced';
  String get temperature => isTr ? 'Sıcaklık (Temperature)' : 'Temperature';
  String get tempHint => isTr
      ? 'Düşük daha odaklı, yüksek daha çeşitli yanıt üretir.'
      : 'Lower is focused; higher is more varied.';
  String get topP => 'Top-p';
  String get topPHint => isTr
      ? 'Olasılık kütlesini en olası kelimelerle sınırlar.'
      : 'Limits sampling to the most likely vocabulary.';
  String get topK => 'Top-k';
  String get topKHint => isTr
      ? 'Aday token sayısı. 0 bu sınırı kaldırır.'
      : 'Candidate tokens. Zero removes this limit.';
  String get repeatPenalty =>
      isTr ? 'Tekrar cezası (Repetition penalty)' : 'Repetition penalty';
  String get repeatPenaltyHint => isTr
      ? '1.0 üstü tekrar eden ifadeleri azaltır.'
      : 'Above 1.0 discourages repeated text.';
  String get maxOutputTokens =>
      isTr ? 'Maks. çıktı tokenı' : 'Max output tokens';
  String get engineDefault => isTr ? '0 = motor varsayılanı' : '0 = engine default';
  String get seed => isTr ? 'Tohum (Seed)' : 'Seed';
  String get randomSeed => isTr ? '-1 = rastgele' : '-1 = random';
  String get showThinking =>
      isTr ? 'Düşünce bloklarını göster' : 'Show thinking blocks';
  String get showThinkingHint => isTr
      ? 'Desteklendiğinde açılır-kapanır akıl yürütme bölümü.'
      : 'Display collapsible reasoning tokens when supported.';
  String get apply => isTr ? 'Uygula' : 'Apply';

  // Connect screen
  String modelsCountChip(int n) => isTr ? '$n model' : '$n model(s)';
  String get telemetryActive =>
      isTr ? '/v1/telemetry aktif' : '/v1/telemetry active';
  String get openAiOnly =>
      isTr ? 'Yalnızca OpenAI uyumlu' : 'OpenAI-only server';
  String get nearbyHostsTitle =>
      isTr ? 'Aynı Ağdaki Sunucular (LAN)' : 'Nearby Hosts (LAN)';
  String get scanNetwork => isTr ? 'Ağı Tara' : 'Scan';
  String get scanningNetwork => isTr ? 'Taranıyor…' : 'Scanning…';
  String get noHostsFound => isTr
      ? 'Aynı ağda Strust/Strata sunucusu bulunamadı. Bilgisayarda strata serve --qr başlatıp yeniden tara.'
      : 'No Strust/Strata hosts found on this network. Start strata serve --qr and scan again.';
  String get authRequiredBadge => isTr ? 'Anahtar gerekli' : 'API key';
  String get connectAction => isTr ? 'Bağlan' : 'Connect';
  String get pairWithQrTitle => isTr ? 'QR ile Eşleştir' : 'Pair with QR';
  String get pairWithQrHint => isTr
      ? 'Bilgisayardaki strata qr kodunu kamerayla okut veya JSON/URL verisini aşağıya yapıştır.'
      : 'Scan the strata qr code with your camera or paste the JSON/URL payload below.';
  String get scanQrCamera => isTr ? 'Kamerayla QR Oku' : 'Scan QR with Camera';
  String get pairAndConnect => isTr ? 'Eşleştir ve Bağlan' : 'Pair & Connect';
  String get invalidQrPayload => isTr
      ? 'Geçersiz QR verisi. strata qr JSON çıktısını veya URL yapıştırın.'
      : 'Invalid QR payload. Paste JSON or a URL from strata qr.';
  String get manualServerTitle => isTr ? 'Manuel Sunucu' : 'Manual Server';
  String get labelOptional => isTr ? 'Ad (isteğe bağlı)' : 'Label (optional)';
  String get serverUrlLabel => isTr ? 'Sunucu URL' : 'Server URL';
  String get apiKeyOptional =>
      isTr ? 'API Anahtarı (isteğe bağlı)' : 'API Key (optional)';
  String get testAndConnect =>
      isTr ? 'Test Et ve Bağlan' : 'Test & Connect';
  String get save => isTr ? 'Kaydet' : 'Save';
  String get servedModels => isTr ? 'Sunulan Modeller' : 'Served Models';
  String get savedServers => isTr ? 'Kayıtlı Sunucular' : 'Saved Servers';

  // QR Scanner screen
  String get qrScannerTitle => isTr ? 'QR Kodu Okut' : 'Scan QR Code';
  String get qrScannerHint => isTr
      ? 'Kamerayı terminaldeki strata qr koduna doğrultun.'
      : 'Point the camera at the strata qr code in your terminal.';
  String get qrDesktopNote => isTr
      ? 'Masaüstü Linux ortamında canlı kamera QR eklentisi kullanılamaz. strata qr JSON çıktısını veya URL\'yi aşağıya yapıştırıp devam edebilirsiniz.'
      : 'Live camera QR scanning is unavailable on desktop Linux. Paste the strata qr JSON payload or URL below instead.';
  String get pasteHint =>
      '{"type":"strust-connect","url":"http://192.168.1.10:8080"}';
  String get torchToggle => isTr ? 'Flaş' : 'Torch';
  String get switchCamera => isTr ? 'Kamerayı değiştir' : 'Switch camera';

  // Monitor screen
  String get liveTelemetry => isTr ? 'Canlı Telemetri' : 'Live Telemetry';
  String autoChip(int s) => isTr ? 'Otomatik (${s}sn)' : 'Auto (${s}s)';
  String get refreshNow => isTr ? 'Şimdi yenile' : 'Refresh now';
  String get monitorConnectHint => isTr
      ? '/v1/telemetry ve /v1/activity verilerini görmek için Bağlan sekmesinden bir sunucuya bağlan.'
      : 'Connect to a server on the Connect tab to poll /v1/telemetry and /v1/activity.';
  String telemetryUnavailable(String e) =>
      isTr ? 'Telemetri alınamadı: $e' : 'Telemetry unavailable: $e';
  String get decodeLabel => 'Decode';
  String get prefillLabel => 'Prefill';
  String get slotsLabel => isTr ? 'Yuvalar' : 'Slots';
  String get ramLabel => 'RAM';
  String get gpuCardTitle => isTr ? 'GPU & Motor' : 'GPU & Engine';
  String get activeSlots => isTr ? 'Aktif Yuvalar' : 'Active Slots';
  String get recentActivity => isTr ? 'Son Etkinlikler' : 'Recent Activity';
  String get speedEstimatorTitle =>
      isTr ? 'Çok kullanıcılı hız tahmini' : 'Multi-user speed estimate';
  String baselineSpeed(double v) => isTr
      ? '1 kullanıcı taban hızı: ${v.toStringAsFixed(1)} tok/s'
      : '1-user baseline: ${v.toStringAsFixed(1)} tok/s';
  String gpuUsageLimit(int pct) =>
      isTr ? 'GPU kullanım sınırı: %$pct' : 'GPU usage limit: $pct%';
  String get colUsers => isTr ? 'Kullanıcı' : 'Users';
  String get colPerUser => isTr ? 'Kişi Başı' : 'Per User';
  String get colTotal => isTr ? 'Toplam' : 'Total';
  String get colGain => isTr ? 'Kazanç' : 'Gain';
  String expertsSummary(int gpu, int total) =>
      isTr ? 'Uzman: $gpu / $total GPU' : 'Experts: $gpu / $total GPU';

  // Settings screen
  String get appearanceGroup => isTr ? 'Görünüm ve Tema' : 'Appearance & Theme';
  String get themeModeLabel => isTr ? 'Tema Modu' : 'Theme Mode';
  String get themeSystem => isTr ? 'Sistem' : 'System';
  String get themeDark => isTr ? 'Koyu' : 'Dark';
  String get themeLight => isTr ? 'Açık' : 'Light';
  String get colorThemeLabel => isTr ? 'Renk Teması' : 'Color Theme';
  String get paletteDynamic => isTr ? 'Dinamik' : 'Dynamic';
  String get paletteCopper => isTr ? 'Bakır' : 'Copper';
  String get paletteOcean => isTr ? 'Okyanus' : 'Ocean';
  String get paletteEmerald => isTr ? 'Zümrüt' : 'Emerald';
  String get paletteAmethyst => isTr ? 'Ametist' : 'Amethyst';
  String get paletteCrimson => isTr ? 'Kızıl' : 'Crimson';
  String get paletteSlate => isTr ? 'Arduvaz' : 'Slate';
  String paletteLabel(String code) {
    switch (code) {
      case 'dynamic':
        return paletteDynamic;
      case 'ocean':
        return paletteOcean;
      case 'emerald':
        return paletteEmerald;
      case 'amethyst':
        return paletteAmethyst;
      case 'crimson':
        return paletteCrimson;
      case 'slate':
        return paletteSlate;
      case 'copper':
      default:
        return paletteCopper;
    }
  }
  String get languageGroup => isTr ? 'Dil / Language' : 'Language / Dil';
  String get chatSystemPromptGroup =>
      isTr ? 'Sohbet ve Sistem İstemi' : 'Chat & System Prompt';
  String get defaultSystemPrompt =>
      isTr ? 'Varsayılan sistem istemi' : 'Default system prompt';
  String get defaultSystemPromptHint => isTr
      ? 'Kısa ve yardımcı bir asistansın.'
      : 'You are a concise, helpful assistant.';
  String get showThinkingSubtitle => isTr
      ? 'Asistan mesajlarında açılır-kapanır düşünce bölümü.'
      : 'Expandable reasoning section on assistant messages.';
  String get allowImageUploads =>
      isTr ? 'Görsel yüklemeye izin ver' : 'Allow image uploads';
  String get allowImageUploadsSubtitle => isTr
      ? 'Sunucu veya model adından bağımsız olarak sohbette resim eklemeyi aç.'
      : 'Always enable image attachments in chat, even if the model name is unrecognized.';
  String get samplingDefaultsGroup =>
      isTr ? 'Örnekleme Varsayılanları' : 'Sampling Defaults';
  String get resetSamplingDefaults =>
      isTr ? 'Varsayılanlara sıfırla' : 'Reset sampling defaults';
  String get telemetryGroup => isTr ? 'Telemetri' : 'Telemetry';
  String get autoRefreshInterval =>
      isTr ? 'Otomatik yenileme aralığı' : 'Auto-refresh interval';
  String get storageGroup => isTr ? 'Depolama ve Veri' : 'Storage & Data';
  String get conversationsStored =>
      isTr ? 'Yerel sohbet sayısı' : 'Conversations stored locally';
  String get savedServersCount =>
      isTr ? 'Kayıtlı sunucu sayısı' : 'Saved servers';
  String get clearAllChats =>
      isTr ? 'Tüm sohbetleri temizle' : 'Clear all conversations';
  String get aboutTitle => 'Strust Mobile';
  String get aboutDesc => isTr
      ? 'Rust öncelikli Strata istemcisi · Material You dinamik tema, OpenAI uyumlu SSE & görsel sohbet, kamera/yapıştır QR eşleştirme, LAN sunucu keşfi, canlı /v1/telemetry izleme.'
      : 'Rust-first Strata companion client · Material You dynamic theme, OpenAI-compatible SSE & vision chat, camera/paste QR pairing, LAN host discovery, live /v1/telemetry monitor.';
}

class AppStringsScope extends InheritedWidget {
  final AppStrings strings;

  const AppStringsScope({
    super.key,
    required this.strings,
    required super.child,
  });

  static AppStrings of(BuildContext context) {
    final scope =
        context.dependOnInheritedWidgetOfExactType<AppStringsScope>();
    return scope?.strings ?? const AppStrings(AppLanguage.en);
  }

  @override
  bool updateShouldNotify(covariant AppStringsScope oldWidget) =>
      oldWidget.strings.lang != strings.lang;
}

extension AppStringsContext on BuildContext {
  AppStrings get l10n => AppStringsScope.of(this);
}
