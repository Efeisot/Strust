import 'dart:io' show Platform;

import 'package:material_ui/material_ui.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

import '../l10n/app_strings.dart';
import '../models/pairing.dart';
import '../theme/strust_theme.dart';

/// Full-screen QR scanner backed by `mobile_scanner` on Android/iOS,
/// with a safe paste-fallback screen on desktop Linux (no camera plugin required).
class QrScannerScreen extends StatefulWidget {
  const QrScannerScreen({super.key});

  static bool get supportsCamera =>
      Platform.isAndroid || Platform.isIOS || Platform.isMacOS;

  @override
  State<QrScannerScreen> createState() => _QrScannerScreenState();
}

class _QrScannerScreenState extends State<QrScannerScreen> {
  MobileScannerController? _controller;
  final _pasteCtrl = TextEditingController();
  bool _handled = false;
  bool _torchOn = false;

  @override
  void initState() {
    super.initState();
    if (QrScannerScreen.supportsCamera) {
      _controller = MobileScannerController(
        detectionSpeed: DetectionSpeed.noDuplicates,
        facing: CameraFacing.back,
      );
    }
  }

  @override
  void dispose() {
    _controller?.dispose();
    _pasteCtrl.dispose();
    super.dispose();
  }

  void _onRawCode(String? raw) {
    if (_handled || raw == null || raw.trim().isEmpty) return;
    final parsed = PairingConfig.parse(raw);
    if (parsed == null) return;
    _handled = true;
    Navigator.of(context).pop(raw.trim());
  }

  void _submitManualPaste() {
    final l10n = context.l10n;
    final parsed = PairingConfig.parse(_pasteCtrl.text);
    if (parsed == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(l10n.invalidQrPayload)),
      );
      return;
    }
    Navigator.of(context).pop(_pasteCtrl.text.trim());
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final useCamera = QrScannerScreen.supportsCamera && _controller != null;

    return Scaffold(
      appBar: AppBar(
        title: Text(l10n.qrScannerTitle),
        actions: [
          if (useCamera) ...[
            IconButton(
              tooltip: l10n.torchToggle,
              icon: Icon(_torchOn ? Icons.flash_on : Icons.flash_off),
              onPressed: () async {
                await _controller?.toggleTorch();
                if (mounted) setState(() => _torchOn = !_torchOn);
              },
            ),
            IconButton(
              tooltip: l10n.switchCamera,
              icon: const Icon(Icons.cameraswitch_outlined),
              onPressed: () => _controller?.switchCamera(),
            ),
          ],
        ],
      ),
      body: useCamera
          ? Stack(
              fit: StackFit.expand,
              children: [
                MobileScanner(
                  controller: _controller!,
                  onDetect: (capture) {
                    for (final barcode in capture.barcodes) {
                      if (barcode.rawValue != null) {
                        _onRawCode(barcode.rawValue);
                        break;
                      }
                    }
                  },
                ),
                // Viewfinder overlay
                Center(
                  child: Container(
                    width: 240,
                    height: 240,
                    decoration: BoxDecoration(
                      borderRadius: BorderRadius.circular(20),
                      border: Border.all(
                        color: StrustTheme.accent,
                        width: 3,
                      ),
                    ),
                  ),
                ),
                Positioned(
                  left: 24,
                  right: 24,
                  bottom: 36,
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 16,
                      vertical: 12,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.black.withValues(alpha: 0.72),
                      borderRadius: BorderRadius.circular(14),
                      border: Border.all(color: StrustTheme.border),
                    ),
                    child: Text(
                      l10n.qrScannerHint,
                      textAlign: TextAlign.center,
                      style: const TextStyle(
                        color: StrustTheme.textPrimary,
                        fontSize: 13.5,
                      ),
                    ),
                  ),
                ),
              ],
            )
          : Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 460),
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Card(
                    child: Padding(
                      padding: const EdgeInsets.all(20),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          const Icon(
                            Icons.qr_code_scanner,
                            size: 48,
                            color: StrustTheme.accent,
                          ),
                          const SizedBox(height: 12),
                          Text(
                            l10n.qrDesktopNote,
                            textAlign: TextAlign.center,
                            style: const TextStyle(
                              fontSize: 13.5,
                              color: StrustTheme.textSecondary,
                              height: 1.45,
                            ),
                          ),
                          const SizedBox(height: 16),
                          TextField(
                            controller: _pasteCtrl,
                            maxLines: 3,
                            decoration: InputDecoration(
                              hintText: l10n.pasteHint,
                            ),
                          ),
                          const SizedBox(height: 14),
                          FilledButton.icon(
                            onPressed: _submitManualPaste,
                            icon: const Icon(Icons.link),
                            label: Text(l10n.pairAndConnect),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
    );
  }
}
