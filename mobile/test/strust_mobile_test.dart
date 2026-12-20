import 'package:flutter_test/flutter_test.dart';
import 'package:strust_mobile/main.dart';
import 'package:strust_mobile/models/pairing.dart';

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
    final rows100 = estimateMultiUserSpeed(baseTokS: 100, gpuUsageLimitPercent: 100);
    expect(rows100.first.perUserTokS, closeTo(100.0, 0.01));
    expect(rows100[2].totalTokS, greaterThan(100.0));
    expect(rows100[2].perUserTokS, lessThan(100.0));

    final rows80 = estimateMultiUserSpeed(baseTokS: 100, gpuUsageLimitPercent: 80);
    expect(rows80.first.perUserTokS, closeTo(80.0, 0.01));
  });

  testWidgets('renders Strust shell with Chat, Connect and Speed tabs',
      (tester) async {
    await tester.pumpWidget(const StrustApp());
    expect(find.text('Strust'), findsOneWidget);
    expect(find.text('Chat'), findsOneWidget);
    expect(find.text('Connect'), findsOneWidget);
    expect(find.text('Speed'), findsOneWidget);
  });
}
