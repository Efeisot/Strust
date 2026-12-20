import 'dart:async';
import 'dart:convert';
import 'dart:io';

class DiscoveredHost {
  final String url;
  final String hostname;
  final String model;
  final String backend;
  final String deviceName;
  final bool authRequired;
  final int latencyMs;
  final String source; // 'udp' | 'http'

  const DiscoveredHost({
    required this.url,
    required this.hostname,
    this.model = '',
    this.backend = '',
    this.deviceName = '',
    this.authRequired = false,
    this.latencyMs = 0,
    this.source = 'udp',
  });

  String get displayName => hostname.isNotEmpty
      ? hostname
      : (Uri.tryParse(url)?.host ?? url);
}

/// Discovers Strata / Strust hosts on the same LAN using:
/// 1) UDP probe/response beacon (`STRUST_DISCOVER` -> port 45678, passive broadcasts on 45679)
/// 2) Bounded-concurrency HTTP probe of `127.0.0.1` and local `/24` subnets on ports 8080/8000/11434.
class LanDiscovery {
  static const int probePort = 45678;
  static const int broadcastListenPort = 45679;
  static const List<int> defaultHttpPorts = [8080, 8000, 11434];

  /// Scan the LAN for up to [timeout] and return deduplicated hosts.
  Future<List<DiscoveredHost>> scan({
    Duration timeout = const Duration(milliseconds: 2200),
    List<int> httpPorts = defaultHttpPorts,
    bool includeHttpScan = true,
  }) async {
    final found = <String, DiscoveredHost>{};

    void record(DiscoveredHost host) {
      final key = host.url.toLowerCase();
      final existing = found[key];
      if (existing == null ||
          (existing.source != 'udp' && host.source == 'udp') ||
          (existing.model.isEmpty && host.model.isNotEmpty)) {
        found[key] = host;
      }
    }

    final futures = <Future<void>>[
      _scanUdp(record, timeout),
    ];
    if (includeHttpScan) {
      futures.add(_scanSubnetsHttp(record, httpPorts, timeout));
    }

    await Future.wait(futures);
    final list = found.values.toList()
      ..sort((a, b) => a.latencyMs.compareTo(b.latencyMs));
    return list;
  }

  Future<void> _scanUdp(
    void Function(DiscoveredHost) onFound,
    Duration timeout,
  ) async {
    RawDatagramSocket? probeSock;
    RawDatagramSocket? listenSock;
    final sw = Stopwatch()..start();

    void handleDatagram(Datagram dg) {
      try {
        final raw = utf8.decode(dg.data, allowMalformed: true).trim();
        if (!raw.startsWith('{')) return;
        final json = jsonDecode(raw);
        if (json is! Map<String, dynamic>) return;
        if (json['type'] != 'strust-beacon') return;
        final port = (json['port'] as num?)?.toInt() ?? 8080;
        var url = json['url']?.toString() ?? '';
        if (url.isEmpty || url.contains('127.0.0.1') || url.contains('0.0.0.0')) {
          url = 'http://${dg.address.address}:$port';
        }
        onFound(DiscoveredHost(
          url: url,
          hostname: json['hostname']?.toString() ?? dg.address.address,
          model: json['model']?.toString() ?? '',
          backend: json['backend']?.toString() ?? '',
          deviceName: json['device_name']?.toString() ?? '',
          authRequired: json['auth_required'] == true,
          latencyMs: sw.elapsedMilliseconds,
          source: 'udp',
        ));
      } catch (_) {
        // Ignore non-beacon packets.
      }
    }

    try {
      probeSock = await RawDatagramSocket.bind(InternetAddress.anyIPv4, 0);
      probeSock.broadcastEnabled = true;
      probeSock.listen((event) {
        if (event == RawSocketEvent.read) {
          final dg = probeSock?.receive();
          if (dg != null) handleDatagram(dg);
        }
      });

      try {
        listenSock = await RawDatagramSocket.bind(
          InternetAddress.anyIPv4,
          broadcastListenPort,
          reuseAddress: true,
        );
        listenSock.listen((event) {
          if (event == RawSocketEvent.read) {
            final dg = listenSock?.receive();
            if (dg != null) handleDatagram(dg);
          }
        });
      } catch (_) {
        // Port might already be bound by another instance; probeSock still works.
      }

      final payload = utf8.encode('STRUST_DISCOVER');
      final targets = <InternetAddress>{
        InternetAddress('255.255.255.255'),
        InternetAddress('127.0.0.1'),
      };
      try {
        final ifaces = await NetworkInterface.list(
          type: InternetAddressType.IPv4,
          includeLoopback: false,
        );
        for (final iface in ifaces) {
          for (final addr in iface.addresses) {
            final parts = addr.address.split('.');
            if (parts.length == 4) {
              targets.add(
                InternetAddress('${parts[0]}.${parts[1]}.${parts[2]}.255'),
              );
            }
          }
        }
      } catch (_) {}

      for (final target in targets) {
        try {
          probeSock.send(payload, target, probePort);
        } catch (_) {}
      }

      await Future<void>.delayed(timeout);
    } catch (_) {
      // UDP blocked or unavailable; HTTP subnet scan still runs.
    } finally {
      probeSock?.close();
      listenSock?.close();
    }
  }

  Future<void> _scanSubnetsHttp(
    void Function(DiscoveredHost) onFound,
    List<int> ports,
    Duration timeout,
  ) async {
    final targets = <({String ip, int port})>[];
    for (final p in ports) {
      targets.add((ip: '127.0.0.1', port: p));
    }

    try {
      final ifaces = await NetworkInterface.list(
        type: InternetAddressType.IPv4,
        includeLoopback: false,
      );
      final seenPrefixes = <String>{};
      for (final iface in ifaces) {
        for (final addr in iface.addresses) {
          final ip = addr.address;
          if (!ip.startsWith('192.168.') &&
              !ip.startsWith('10.') &&
              !ip.startsWith('172.')) {
            continue;
          }
          final parts = ip.split('.');
          if (parts.length != 4) continue;
          final prefix = '${parts[0]}.${parts[1]}.${parts[2]}';
          if (!seenPrefixes.add(prefix)) continue;
          final selfOctet = int.tryParse(parts[3]) ?? -1;
          for (var i = 1; i <= 254; i++) {
            if (i == selfOctet) continue;
            targets.add((ip: '$prefix.$i', port: 8080));
          }
        }
      }
    } catch (_) {}

    final deadline = DateTime.now().add(timeout);
    const concurrency = 32;
    var index = 0;

    Future<void> worker() async {
      while (DateTime.now().isBefore(deadline)) {
        final myIdx = index++;
        if (myIdx >= targets.length) break;
        final t = targets[myIdx];
        final host = await _probeHttp(t.ip, t.port);
        if (host != null) {
          onFound(host);
        }
      }
    }

    await Future.wait(List.generate(concurrency, (_) => worker()));
  }

  Future<DiscoveredHost?> _probeHttp(String ip, int port) async {
    final sw = Stopwatch()..start();
    Socket? tcp;
    try {
      tcp = await Socket.connect(
        ip,
        port,
        timeout: const Duration(milliseconds: 220),
      );
      tcp.destroy();
    } catch (_) {
      tcp?.destroy();
      return null;
    }

    final client = HttpClient()
      ..connectionTimeout = const Duration(milliseconds: 450);
    try {
      final infoUri = Uri.parse('http://$ip:$port/v1/info');
      final infoReq = await client.getUrl(infoUri);
      final infoRes =
          await infoReq.close().timeout(const Duration(milliseconds: 550));
      if (infoRes.statusCode == 200) {
        final body = await utf8.decodeStream(infoRes);
        final json = jsonDecode(body);
        if (json is Map<String, dynamic> && json['type'] == 'strust-beacon') {
          sw.stop();
          return DiscoveredHost(
            url: 'http://$ip:$port',
            hostname: json['hostname']?.toString() ?? ip,
            model: json['model']?.toString() ?? '',
            backend: json['backend']?.toString() ?? '',
            deviceName: json['device_name']?.toString() ?? '',
            authRequired: json['auth_required'] == true,
            latencyMs: sw.elapsedMilliseconds,
            source: 'http',
          );
        }
      } else {
        await infoRes.drain<void>();
      }

      // Fallback probe for standard OpenAI /v1/models (llama-server, vLLM, Ollama, Strata).
      final modelsUri = Uri.parse('http://$ip:$port/v1/models');
      final modelsReq = await client.getUrl(modelsUri);
      final modelsRes =
          await modelsReq.close().timeout(const Duration(milliseconds: 550));
      if (modelsRes.statusCode == 200) {
        final body = await utf8.decodeStream(modelsRes);
        final json = jsonDecode(body);
        if (json is Map<String, dynamic> && json['data'] is List) {
          final data = json['data'] as List;
          final firstModel = data
                  .whereType<Map<String, dynamic>>()
                  .map((e) => e['id']?.toString() ?? '')
                  .where((id) => id.isNotEmpty)
                  .firstOrNull ??
              '';
          sw.stop();
          return DiscoveredHost(
            url: 'http://$ip:$port',
            hostname: ip,
            model: firstModel,
            backend: 'openai',
            latencyMs: sw.elapsedMilliseconds,
            source: 'http',
          );
        }
      } else if (modelsRes.statusCode == 401) {
        await modelsRes.drain<void>();
        sw.stop();
        return DiscoveredHost(
          url: 'http://$ip:$port',
          hostname: ip,
          authRequired: true,
          latencyMs: sw.elapsedMilliseconds,
          source: 'http',
        );
      } else {
        await modelsRes.drain<void>();
      }
    } catch (_) {
      return null;
    } finally {
      client.close(force: true);
    }
    return null;
  }
}
