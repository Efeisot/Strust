bool? parseVisionCapability(Map<String, dynamic>? json) {
  if (json == null) return null;
  final direct = json['vision'] ?? json['multimodal'];
  if (direct is bool) return direct;
  final caps = json['capabilities'];
  if (caps is Map<String, dynamic>) {
    final capVal = caps['vision'] ?? caps['multimodal'];
    if (capVal is bool) return capVal;
  }
  final model = json['model'];
  if (model is Map<String, dynamic>) {
    final modelVal = parseVisionCapability(model);
    if (modelVal != null) return modelVal;
  }
  return null;
}

/// Returns true if the server reports vision OR the model name indicates a
/// multimodal/vision model OR the user explicitly enabled image uploads.
bool supportsVision({
  String? model,
  bool? serverReportsVision,
  bool forceEnable = false,
}) {
  if (forceEnable) return true;
  if (serverReportsVision == true) return true;
  final m = (model ?? '').trim().toLowerCase();
  if (m.isEmpty) return false;
  const directMatches = [
    'vision',
    'minicpm-v',
    'minicpm5-v',
    'llava',
    'gemma-3',
    'gemma3',
    'pixtral',
    'nemochonk',
    'internvl',
    'qwen2.5-vl',
    'qwen3-vl',
  ];
  for (final k in directMatches) {
    if (m.contains(k)) return true;
  }
  if (RegExp(r'(^|[-_.\s/:])vl($|[-_.\s/:0-9])').hasMatch(m)) {
    return true;
  }
  return false;
}

class SlotStatus {
  final int slot;
  final String state;
  final int? promptTokens;
  final int? generated;
  final double? tokS;

  const SlotStatus({
    required this.slot,
    required this.state,
    this.promptTokens,
    this.generated,
    this.tokS,
  });

  factory SlotStatus.fromJson(Map<String, dynamic> json) {
    return SlotStatus(
      slot: (json['slot'] as num?)?.toInt() ?? 0,
      state: json['state']?.toString() ?? 'unknown',
      promptTokens: (json['prompt_tokens'] as num?)?.toInt(),
      generated: (json['generated'] as num?)?.toInt(),
      tokS: (json['tok_s'] as num?)?.toDouble(),
    );
  }
}

class TelemetrySnapshot {
  final String? modelName;
  final int? contextLength;
  final int? slotsTotal;
  final int? slotsOccupied;
  final int? activeRequests;
  final int? queuedRequests;
  final double? decodeTokS;
  final double? prefillTokS;
  final double? ramUsedGiB;
  final double? ramTotalGiB;
  final String? gpuName;
  final String? gpuArch;
  final int? vramUsedMiB;
  final int? vramBudgetMiB;
  final int? expertsOnGpu;
  final int? expertsTotal;
  final int? gpuUsageLimit;
  final String? topologyMode;
  final int? gpuCount;
  final bool? supportsVision;
  final List<SlotStatus> slots;
  final DateTime fetchedAt;

  const TelemetrySnapshot({
    this.modelName,
    this.contextLength,
    this.slotsTotal,
    this.slotsOccupied,
    this.activeRequests,
    this.queuedRequests,
    this.decodeTokS,
    this.prefillTokS,
    this.ramUsedGiB,
    this.ramTotalGiB,
    this.gpuName,
    this.gpuArch,
    this.vramUsedMiB,
    this.vramBudgetMiB,
    this.expertsOnGpu,
    this.expertsTotal,
    this.gpuUsageLimit,
    this.topologyMode,
    this.gpuCount,
    this.supportsVision,
    this.slots = const [],
    required this.fetchedAt,
  });

  factory TelemetrySnapshot.fromJson(Map<String, dynamic> json) {
    final model = json['model'] as Map<String, dynamic>?;
    final work = json['work'] as Map<String, dynamic>?;
    final rates = json['rates'] as Map<String, dynamic>?;
    final ram = json['ram'] as Map<String, dynamic>?;
    final gpu = json['gpu'] as Map<String, dynamic>?;
    final topology = json['topology'] as Map<String, dynamic>?;
    final rawSlots = (work?['slots'] as List?) ?? const [];
    final rawRequests = (work?['requests'] as List?) ?? const [];

    final slots = rawSlots
        .whereType<Map<String, dynamic>>()
        .map(SlotStatus.fromJson)
        .toList();

    final occupied = slots.isNotEmpty
        ? slots.where((s) => s.state != 'idle').length
        : null;
    final queued = rawRequests
        .whereType<Map<String, dynamic>>()
        .where((r) => r['state']?.toString() == 'queued')
        .length;
    final active = rawRequests
        .whereType<Map<String, dynamic>>()
        .where((r) => r['state']?.toString() != 'queued')
        .length;

    double? toGiB(dynamic rawBytes) {
      if (rawBytes is num) {
        return rawBytes.toDouble() / (1024 * 1024 * 1024);
      }
      return null;
    }

    final stages = (topology?['stages'] as List?) ?? const [];

    return TelemetrySnapshot(
      modelName: model?['name']?.toString() ?? model?['id']?.toString(),
      contextLength: (model?['context'] as num?)?.toInt(),
      slotsTotal: (work?['slots_effective'] as num?)?.toInt() ??
          (slots.isNotEmpty ? slots.length : null),
      slotsOccupied: (work?['occupied_slots'] as num?)?.toInt() ?? occupied,
      activeRequests: (work?['active_requests'] as num?)?.toInt() ??
          (rawRequests.isNotEmpty ? active : 0),
      queuedRequests: (work?['queued_requests'] as num?)?.toInt() ??
          (rawRequests.isNotEmpty ? queued : 0),
      decodeTokS: (rates?['decode_tok_s'] as num?)?.toDouble() ??
          (rates?['tok_s'] as num?)?.toDouble() ??
          (rates?['gen_tok_s'] as num?)?.toDouble(),
      prefillTokS: (rates?['prefill_tok_s'] as num?)?.toDouble() ??
          (rates?['prompt_tok_s'] as num?)?.toDouble(),
      ramUsedGiB:
          (ram?['used_gib'] as num?)?.toDouble() ?? toGiB(ram?['used_bytes']),
      ramTotalGiB:
          (ram?['total_gib'] as num?)?.toDouble() ?? toGiB(ram?['total_bytes']),
      gpuName: gpu?['name']?.toString(),
      gpuArch: gpu?['arch']?.toString(),
      vramUsedMiB: (gpu?['vram_used_mib'] as num?)?.toInt(),
      vramBudgetMiB: (gpu?['vram_budget_mib'] as num?)?.toInt(),
      expertsOnGpu: (gpu?['experts_on_gpu'] as num?)?.toInt(),
      expertsTotal: (gpu?['experts_total'] as num?)?.toInt(),
      gpuUsageLimit: (gpu?['gpu_usage_limit'] as num?)?.toInt(),
      topologyMode: topology?['mode']?.toString(),
      gpuCount: (topology?['gpu_count'] as num?)?.toInt() ??
          (stages.isNotEmpty ? stages.length : null),
      supportsVision: parseVisionCapability(json),
      slots: slots,
      fetchedAt: DateTime.now(),
    );
  }
}

class ActivityEvent {
  final int seq;
  final String at;
  final String requestId;
  final String event;
  final String? outcome;

  const ActivityEvent({
    required this.seq,
    required this.at,
    required this.requestId,
    required this.event,
    this.outcome,
  });

  factory ActivityEvent.fromJson(Map<String, dynamic> json) {
    return ActivityEvent(
      seq: (json['seq'] as num?)?.toInt() ?? 0,
      at: json['at']?.toString() ?? '',
      requestId: json['request_id']?.toString() ?? '',
      event: json['event']?.toString() ?? '',
      outcome: json['outcome']?.toString(),
    );
  }
}

class ConnectionProbeResult {
  final List<String> models;
  final int latencyMs;
  final bool hasTelemetry;
  final Map<String, bool> modelVisionCapabilities;
  final bool? serverSupportsVision;

  const ConnectionProbeResult({
    required this.models,
    required this.latencyMs,
    required this.hasTelemetry,
    this.modelVisionCapabilities = const {},
    this.serverSupportsVision,
  });
}
