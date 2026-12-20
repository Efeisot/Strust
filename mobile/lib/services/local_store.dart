import 'dart:convert';
import 'dart:io';

import 'package:path_provider/path_provider.dart';

import '../models/chat_models.dart';

abstract class LocalStore {
  Future<PersistedAppState> load();
  Future<void> save(PersistedAppState state);
}

class MemoryLocalStore implements LocalStore {
  PersistedAppState _state;

  MemoryLocalStore([PersistedAppState? initial])
      : _state = initial ?? const PersistedAppState();

  @override
  Future<PersistedAppState> load() async => _state;

  @override
  Future<void> save(PersistedAppState state) async {
    _state = state;
  }
}

class FileLocalStore implements LocalStore {
  File? _file;

  FileLocalStore({File? file}) {
    _file = file;
  }

  Future<File> _resolveFile() async {
    if (_file != null) return _file!;
    if (Platform.isAndroid || Platform.isIOS) {
      try {
        final dir = await getApplicationDocumentsDirectory();
        _file = File('${dir.path}/mobile_state.json');
        return _file!;
      } catch (_) {}
    }
    final home = Platform.environment['HOME'] ??
        Platform.environment['USERPROFILE'] ??
        Directory.systemTemp.path;
    final dir = Directory('$home/.strust');
    _file = File('${dir.path}/mobile_state.json');
    return _file!;
  }

  @override
  Future<PersistedAppState> load() async {
    try {
      final file = await _resolveFile();
      if (!await file.exists()) {
        return const PersistedAppState();
      }
      final raw = await file.readAsString();
      if (raw.trim().isEmpty) {
        return const PersistedAppState();
      }
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        return PersistedAppState.fromJson(decoded);
      }
    } catch (_) {
      // Fall back cleanly if state file is missing or corrupt.
    }
    return const PersistedAppState();
  }

  @override
  Future<void> save(PersistedAppState state) async {
    try {
      final file = await _resolveFile();
      await file.parent.create(recursive: true);
      final tmp = File('${file.path}.tmp');
      await tmp.writeAsString(state.encode(), flush: true);
      await tmp.rename(file.path);
    } catch (_) {
      // Ignore persistence failures on restricted sandboxes.
    }
  }
}
