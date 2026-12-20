import 'dart:convert';

class PairingConfig {
  final String url;
  final String? model;
  final String? apiKey;

  const PairingConfig({
    required this.url,
    this.model,
    this.apiKey,
  });

  /// Normalize user-supplied base URL (strips trailing slashes).
  static String normalizeUrl(String raw) {
    var trimmed = raw.trim();
    if (trimmed.isEmpty) return '';
    if (!trimmed.startsWith('http://') && !trimmed.startsWith('https://')) {
      trimmed = 'http://$trimmed';
    }
    while (trimmed.endsWith('/')) {
      trimmed = trimmed.substring(0, trimmed.length - 1);
    }
    return trimmed;
  }

  /// Parse either a `strata qr` JSON payload or a plain HTTP(S) URL.
  static PairingConfig? parse(String raw) {
    final text = raw.trim();
    if (text.isEmpty) return null;
    if (text.startsWith('{')) {
      try {
        final decoded = jsonDecode(text);
        if (decoded is Map<String, dynamic>) {
          final url = normalizeUrl(decoded['url']?.toString() ?? '');
          if (url.isEmpty) return null;
          final model = decoded['model']?.toString();
          final apiKey = decoded['api_key']?.toString();
          return PairingConfig(
            url: url,
            model: (model != null && model.isNotEmpty) ? model : null,
            apiKey: (apiKey != null && apiKey.isNotEmpty) ? apiKey : null,
          );
        }
      } catch (_) {
        return null;
      }
    }
    final url = normalizeUrl(text);
    if (url.isEmpty) return null;
    final uri = Uri.tryParse(url);
    if (uri == null || uri.host.isEmpty) return null;
    return PairingConfig(url: url);
  }
}

class SpeedEstimateRow {
  final int users;
  final double perUserTokS;
  final double totalTokS;
  final double batchGain;

  const SpeedEstimateRow({
    required this.users,
    required this.perUserTokS,
    required this.totalTokS,
    required this.batchGain,
  });
}

/// Same sub-linear batching curve as `strata estimate` in the Rust CLI.
List<SpeedEstimateRow> estimateMultiUserSpeed({
  required double baseTokS,
  int gpuUsageLimitPercent = 100,
  List<int> users = const [1, 2, 4, 8, 16],
}) {
  final duty = gpuUsageLimitPercent.clamp(1, 100) / 100.0;
  final effectiveBase = (baseTokS < 0.1 ? 0.1 : baseTokS) * duty;
  return users.where((u) => u >= 1).map((u) {
    final uf = u.toDouble();
    final gain = u == 1
        ? 1.0
        : (1.0 + 0.55 * (uf - 1.0) / (1.0 + 0.06 * uf)).clamp(1.0, uf);
    final total = effectiveBase * gain;
    return SpeedEstimateRow(
      users: u,
      perUserTokS: total / uf,
      totalTokS: total,
      batchGain: gain,
    );
  }).toList();
}
