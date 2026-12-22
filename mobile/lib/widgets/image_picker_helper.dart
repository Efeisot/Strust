import 'dart:convert';
import 'dart:io';

import 'package:image_picker/image_picker.dart';
import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';

String inferImageMimeType(String path) {
  final lower = path.toLowerCase();
  if (lower.endsWith('.png')) return 'image/png';
  if (lower.endsWith('.webp')) return 'image/webp';
  if (lower.endsWith('.gif')) return 'image/gif';
  if (lower.endsWith('.bmp')) return 'image/bmp';
  return 'image/jpeg';
}

Future<ChatAttachment?> attachmentFromFile(File file) async {
  if (!await file.exists()) return null;
  final bytes = await file.readAsBytes();
  if (bytes.isEmpty) return null;
  final name = file.uri.pathSegments.isNotEmpty
      ? file.uri.pathSegments.last
      : file.path.split(Platform.pathSeparator).last;
  return ChatAttachment(
    path: file.path,
    mimeType: inferImageMimeType(file.path),
    base64Data: base64Encode(bytes),
    name: name.isEmpty ? 'image.jpg' : name,
  );
}

Future<String?> _pickDesktopFileViaNativeDialog() async {
  // Prefer zenity or kdialog when available on Linux/Xlibre, never throw on absence.
  try {
    final zenity = await Process.run('zenity', [
      '--file-selection',
      '--title=Select Image',
      '--file-filter=Images | *.png *.jpg *.jpeg *.webp *.gif',
    ]);
    if (zenity.exitCode == 0) {
      final out = zenity.stdout.toString().trim();
      if (out.isNotEmpty) return out;
    }
  } catch (_) {}

  try {
    final kdialog = await Process.run('kdialog', [
      '--getopenfilename',
      '.',
      '*.png *.jpg *.jpeg *.webp *.gif|Images',
    ]);
    if (kdialog.exitCode == 0) {
      final out = kdialog.stdout.toString().trim();
      if (out.isNotEmpty) return out;
    }
  } catch (_) {}

  return null;
}

/// Platform-safe image picker:
/// - Android / iOS / macOS: M3 bottom sheet with Gallery & Camera via `image_picker`
/// - Desktop Linux: clean M3 dialog with native zenity/kdialog file chooser + path fallback
Future<ChatAttachment?> pickImageAttachment(BuildContext context) async {
  if (Platform.isAndroid || Platform.isIOS || Platform.isMacOS) {
    return _pickMobileImage(context);
  }
  return _pickDesktopImage(context);
}

Future<ChatAttachment?> _pickMobileImage(BuildContext context) async {
  final l10n = context.l10n;
  final source = await showModalBottomSheet<ImageSource>(
    context: context,
    builder: (ctx) => SafeArea(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(20, 4, 20, 8),
            child: Align(
              alignment: Alignment.centerLeft,
              child: Text(
                l10n.chooseImageTitle,
                style: Theme.of(ctx).textTheme.titleMedium?.copyWith(
                      fontWeight: FontWeight.w600,
                    ),
              ),
            ),
          ),
          ListTile(
            leading: const Icon(Icons.photo_library_outlined),
            title: Text(l10n.pickFromGallery),
            onTap: () => Navigator.of(ctx).pop(ImageSource.gallery),
          ),
          ListTile(
            leading: const Icon(Icons.photo_camera_outlined),
            title: Text(l10n.takePhoto),
            onTap: () => Navigator.of(ctx).pop(ImageSource.camera),
          ),
          const SizedBox(height: 8),
        ],
      ),
    ),
  );
  if (source == null) return null;
  try {
    final picker = ImagePicker();
    final xfile = await picker.pickImage(
      source: source,
      maxWidth: 1600,
      imageQuality: 85,
    );
    if (xfile == null) return null;
    final bytes = await xfile.readAsBytes();
    if (bytes.isEmpty) return null;
    return ChatAttachment(
      path: xfile.path,
      mimeType: inferImageMimeType(xfile.path),
      base64Data: base64Encode(bytes),
      name: xfile.name.isEmpty ? 'image.jpg' : xfile.name,
    );
  } catch (_) {
    return null;
  }
}

Future<ChatAttachment?> _pickDesktopImage(BuildContext context) {
  return showDialog<ChatAttachment>(
    context: context,
    builder: (_) => const _DesktopImagePickerDialog(),
  );
}

class _DesktopImagePickerDialog extends StatefulWidget {
  const _DesktopImagePickerDialog();

  @override
  State<_DesktopImagePickerDialog> createState() =>
      _DesktopImagePickerDialogState();
}

class _DesktopImagePickerDialogState extends State<_DesktopImagePickerDialog> {
  final _pathCtrl = TextEditingController();
  String? _errorText;

  @override
  void dispose() {
    _pathCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final l10n = context.l10n;
    final raw = _pathCtrl.text.trim();
    if (raw.isEmpty) {
      setState(() => _errorText = l10n.invalidImageFile);
      return;
    }
    final att = await attachmentFromFile(File(raw));
    if (!mounted) return;
    if (att == null) {
      setState(() => _errorText = l10n.invalidImageFile);
      return;
    }
    Navigator.of(context).pop(att);
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    return AlertDialog(
      title: Text(l10n.chooseImageTitle),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            FilledButton.tonalIcon(
              onPressed: () async {
                final picked = await _pickDesktopFileViaNativeDialog();
                if (picked != null && mounted) {
                  setState(() {
                    _pathCtrl.text = picked;
                    _errorText = null;
                  });
                }
              },
              icon: const Icon(Icons.folder_open_outlined),
              label: Text(l10n.browseFile),
            ),
            const SizedBox(height: 14),
            TextField(
              controller: _pathCtrl,
              decoration: InputDecoration(
                labelText: l10n.imagePathLabel,
                hintText: l10n.imagePathHint,
                errorText: _errorText,
              ),
              onSubmitted: (_) => _submit(),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l10n.cancel),
        ),
        FilledButton(
          onPressed: _submit,
          child: Text(l10n.apply),
        ),
      ],
    );
  }
}
