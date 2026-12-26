import 'dart:async';
import 'dart:collection';
import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';
import 'package:path_provider/path_provider.dart';
import '../services/api_service.dart';
import '../services/network_status.dart';
import 'avatar_image.dart';

const int _maxMemoryEntries = 120;
const int _maxMemoryBytes = 10 * 1024 * 1024;
const int _maxDiskEntries = 200;
const Duration _missingTtl = Duration(minutes: 10);
const Duration _revalidateAfter = Duration(minutes: 5);
const Duration _versionedRevalidateAfter = Duration(days: 7);

final LinkedHashMap<String, Uint8List> _memoryBytes =
    LinkedHashMap<String, Uint8List>();
int _memoryByteTotal = 0;
final Map<String, DateTime> _missingUntil = <String, DateTime>{};
final Map<String, Future<Uint8List?>> _inFlight =
    <String, Future<Uint8List?>>{};
final Map<String, Future<void>> _pendingDiskWrites = <String, Future<void>>{};
final Set<String> _revalidating = <String>{};
final Set<String> _warmedIoUrls = <String>{};
Future<Directory?>? _cacheDirFuture;
int _writesSincePrune = 0;

ImageProvider avatarImageProvider(String url) => CachedAvatarImage(url);

String _urlHash(String input) {
  // 64-bit FNV-1a implemented with two 32-bit halves (safe on all Dart runtimes).
  var h1 = 0x811c9dc5;
  var h2 = 0x01000193;
  for (final unit in input.codeUnits) {
    h1 ^= unit;
    h1 = (h1 * 0x01000193) & 0xffffffff;
    h2 ^= (unit * 31) & 0xff;
    h2 = (h2 * 0x85ebca6b) & 0xffffffff;
  }
  return '${h1.toRadixString(16).padLeft(8, '0')}${h2.toRadixString(16).padLeft(8, '0')}';
}

Future<Directory?> _getCacheDir() {
  return _cacheDirFuture ??= () async {
    Directory base;
    try {
      base = await getApplicationCacheDirectory();
    } catch (_) {
      try {
        base = await getTemporaryDirectory();
      } catch (_) {
        base = Directory.systemTemp;
      }
    }
    try {
      final dir = Directory('${base.path}${Platform.pathSeparator}flashchat_avatars');
      if (!await dir.exists()) {
        await dir.create(recursive: true);
      }
      return dir;
    } catch (_) {
      return null;
    }
  }();
}

void _putMemory(String url, Uint8List bytes) {
  final existing = _memoryBytes.remove(url);
  if (existing != null) _memoryByteTotal -= existing.lengthInBytes;
  if (bytes.lengthInBytes > _maxMemoryBytes) return;
  while (_memoryBytes.isNotEmpty &&
      (_memoryBytes.length >= _maxMemoryEntries ||
          _memoryByteTotal + bytes.lengthInBytes > _maxMemoryBytes)) {
    final oldestKey = _memoryBytes.keys.first;
    final oldest = _memoryBytes.remove(oldestKey)!;
    _memoryByteTotal -= oldest.lengthInBytes;
  }
  _memoryBytes[url] = bytes;
  _memoryByteTotal += bytes.lengthInBytes;
}

Uint8List? _getMemory(String url) {
  final bytes = _memoryBytes.remove(url);
  if (bytes == null) return null;
  _memoryBytes[url] = bytes;
  return bytes;
}

bool _isKnownMissing(String url) {
  final until = _missingUntil[url];
  if (until == null) return false;
  if (DateTime.now().isAfter(until)) {
    _missingUntil.remove(url);
    return false;
  }
  return true;
}

bool _looksLikeImage(Uint8List bytes, String contentType) {
  if (bytes.length < 4) return false;
  final ct = contentType.toLowerCase();
  if (ct.startsWith('text/') || ct.startsWith('application/json')) return false;
  if (ct.startsWith('image/')) return true;
  // Sniff magic bytes (PNG, JPEG, GIF, WebP, BMP) in case server omits content-type.
  if (bytes[0] == 0x89 && bytes[1] == 0x50 && bytes[2] == 0x4E && bytes[3] == 0x47) {
    return true;
  }
  if (bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF) return true;
  if (bytes[0] == 0x47 && bytes[1] == 0x49 && bytes[2] == 0x46) return true;
  if (bytes.length >= 12 &&
      bytes[0] == 0x52 && bytes[1] == 0x49 && bytes[2] == 0x46 && bytes[3] == 0x46 &&
      bytes[8] == 0x57 && bytes[9] == 0x45 && bytes[10] == 0x42 && bytes[11] == 0x50) {
    return true;
  }
  return false;
}

void _evictImageCache(String url) {
  final provider = CachedAvatarImage(url);
  PaintingBinding.instance.imageCache.evict(provider);
  PaintingBinding.instance.imageCache.evict(resizeAvatar(provider, size: 192));
  PaintingBinding.instance.imageCache.evict(resizeAvatar(provider, size: 384));
}

Future<void> _writeDisk(String url, Uint8List bytes, String? etag) {
  final future = () async {
    try {
      final dir = await _getCacheDir();
      if (dir == null) return;
      final key = _urlHash(url);
      final imgFile = File('${dir.path}${Platform.pathSeparator}$key.img');
      final tmpFile = File('${dir.path}${Platform.pathSeparator}$key.tmp');
      await tmpFile.writeAsBytes(bytes, flush: false);
      await tmpFile.rename(imgFile.path);
      if (etag != null && etag.isNotEmpty) {
        await File('${dir.path}${Platform.pathSeparator}$key.etag')
            .writeAsString(etag, flush: false);
      }
      _writesSincePrune++;
      if (_writesSincePrune >= 25) {
        _writesSincePrune = 0;
        unawaited(_pruneDisk(dir));
      }
    } catch (_) {}
  }();
  _pendingDiskWrites[url] = future;
  future.whenComplete(() {
    if (identical(_pendingDiskWrites[url], future)) {
      _pendingDiskWrites.remove(url);
    }
  });
  return future;
}

Future<void> _pruneDisk(Directory dir) async {
  try {
    final entries = <({File file, DateTime modified})>[];
    await for (final entity in dir.list(followLinks: false)) {
      if (entity is File && entity.path.endsWith('.img')) {
        try {
          final stat = await entity.stat();
          entries.add((file: entity, modified: stat.modified));
        } catch (_) {}
      }
    }
    if (entries.length <= _maxDiskEntries) return;
    entries.sort((a, b) => a.modified.compareTo(b.modified));
    final excess = entries.length - _maxDiskEntries;
    for (var i = 0; i < excess; i++) {
      final imgFile = entries[i].file;
      final base = imgFile.path.substring(0, imgFile.path.length - 4);
      try { await imgFile.delete(); } catch (_) {}
      try { await File('$base.etag').delete(); } catch (_) {}
    }
  } catch (_) {}
}

Future<void> _revalidateInBackground(String url, File imgFile, String? savedEtag, Uint8List oldBytes) async {
  if (!NetworkStatus.online.value || !_revalidating.add(url)) return;
  try {
    final uri = Uri.tryParse(url);
    if (uri == null || !uri.hasScheme) return;
    final headers = <String, String>{
      if (savedEtag != null && savedEtag.isNotEmpty) 'If-None-Match': savedEtag,
    };
    final response = await ApiService.httpClient
        .get(uri, headers: headers)
        .timeout(const Duration(seconds: 12));
    if (response.statusCode == 304) {
      try {
        await imgFile.setLastModified(DateTime.now());
      } catch (_) {}
      return;
    }
    if (response.statusCode == 200) {
      final bytes = response.bodyBytes;
      final ct = response.headers['content-type'] ?? '';
      if (_looksLikeImage(bytes, ct)) {
        final changed = bytes.length != oldBytes.length || !listEquals(bytes, oldBytes);
        await _writeDisk(url, bytes, response.headers['etag']);
        if (changed) {
          _putMemory(url, bytes);
          _evictImageCache(url);
        }
      }
    } else if (response.statusCode == 404 || response.statusCode == 410) {
      _missingUntil[url] = DateTime.now().add(_missingTtl);
      final removed = _memoryBytes.remove(url);
      if (removed != null) _memoryByteTotal -= removed.lengthInBytes;
      try { await imgFile.delete(); } catch (_) {}
      _evictImageCache(url);
    }
  } catch (_) {
    // Keep cached avatar intact when offline or network is flaky.
  } finally {
    _revalidating.remove(url);
  }
}

Future<Uint8List?> _loadAvatarBytes(String url) async {
  final mem = _getMemory(url);
  if (mem != null) return mem;
  if (_isKnownMissing(url)) return null;

  return _inFlight.putIfAbsent(url, () async {
    try {
      final pendingWrite = _pendingDiskWrites[url];
      if (pendingWrite != null) {
        await pendingWrite;
      }
      // 1. Check persistent disk cache first (instant startup, works offline).
      final dir = await _getCacheDir();
      if (dir != null) {
        final key = _urlHash(url);
        final imgFile = File('${dir.path}${Platform.pathSeparator}$key.img');
        if (await imgFile.exists()) {
          try {
            final bytes = await imgFile.readAsBytes();
            if (bytes.length >= 4) {
              _putMemory(url, bytes);
              final stat = await imgFile.stat();
              final uri = Uri.tryParse(url);
              final hasVersion = uri != null &&
                  (uri.queryParameters['v']?.isNotEmpty == true) &&
                  uri.queryParameters['v'] != '0';
              final maxAge = hasVersion ? _versionedRevalidateAfter : _revalidateAfter;
              if (NetworkStatus.online.value &&
                  DateTime.now().difference(stat.modified) > maxAge) {
                String? etag;
                try {
                  final etagFile = File('${dir.path}${Platform.pathSeparator}$key.etag');
                  if (await etagFile.exists()) etag = (await etagFile.readAsString()).trim();
                } catch (_) {}
                unawaited(_revalidateInBackground(url, imgFile, etag, bytes));
              }
              return bytes;
            }
          } catch (_) {}
        }
      }

      // 2. Fetch over keep-alive HTTP client on disk miss.
      if (!NetworkStatus.online.value) return null;
      final uri = Uri.tryParse(url);
      if (uri == null || !uri.hasScheme) return null;
      final response = await ApiService.httpClient
          .get(uri)
          .timeout(const Duration(seconds: 15));
      if (response.statusCode == 200) {
        final bytes = response.bodyBytes;
        final ct = response.headers['content-type'] ?? '';
        if (_looksLikeImage(bytes, ct)) {
          _missingUntil.remove(url);
          _putMemory(url, bytes);
          unawaited(_writeDisk(url, bytes, response.headers['etag']));
          return bytes;
        }
      } else if (response.statusCode == 404 || response.statusCode == 410) {
        _missingUntil[url] = DateTime.now().add(_missingTtl);
      }
      return null;
    } catch (_) {
      return null;
    } finally {
      _inFlight.remove(url);
    }
  });
}

Future<void> warmAvatarUrls(
  Iterable<String> urls, {
  int maxConcurrent = 6,
  bool decodeToImageCache = true,
}) async {
  final queue = <String>[];
  final seen = <String>{};
  for (final raw in urls) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) continue;
    final formatted = ApiService.formatImageUrl(trimmed);
    if (formatted.isEmpty || formatted.startsWith('data:')) continue;
    if (_isKnownMissing(formatted) || _warmedIoUrls.contains(formatted)) continue;
    if (seen.add(formatted)) queue.add(formatted);
  }
  if (queue.isEmpty) return;

  var cursor = 0;
  final workerCount = maxConcurrent < 1
      ? 1
      : (maxConcurrent > queue.length ? queue.length : maxConcurrent);

  Future<void> worker() async {
    while (cursor < queue.length) {
      final url = queue[cursor++];
      final bytes = await _loadAvatarBytes(url);
      if (bytes == null) continue;
      _warmedIoUrls.add(url);
      if (_warmedIoUrls.length > 400) _warmedIoUrls.clear();
      if (!decodeToImageCache) continue;
      final completer = Completer<void>();
      final provider = resizeAvatar(CachedAvatarImage(url), size: 192);
      final stream = provider.resolve(ImageConfiguration.empty);
      late final ImageStreamListener listener;
      listener = ImageStreamListener(
        (_, __) {
          stream.removeListener(listener);
          if (!completer.isCompleted) completer.complete();
        },
        onError: (_, __) {
          stream.removeListener(listener);
          if (!completer.isCompleted) completer.complete();
        },
      );
      stream.addListener(listener);
      await completer.future.timeout(
        const Duration(seconds: 4),
        onTimeout: () => stream.removeListener(listener),
      );
    }
  }

  await Future.wait(List.generate(workerCount, (_) => worker()));
}

Future<void> invalidateAvatarUrl(String url) async {
  final formatted = ApiService.formatImageUrl(url);
  if (formatted.isEmpty) return;
  final pendingWrite = _pendingDiskWrites[formatted];
  if (pendingWrite != null) {
    await pendingWrite;
  }
  _missingUntil.remove(formatted);
  _warmedIoUrls.remove(formatted);
  final removed = _memoryBytes.remove(formatted);
  if (removed != null) _memoryByteTotal -= removed.lengthInBytes;
  _evictImageCache(formatted);
  try {
    final dir = await _getCacheDir();
    if (dir != null) {
      final key = _urlHash(formatted);
      final imgFile = File('${dir.path}${Platform.pathSeparator}$key.img');
      final etagFile = File('${dir.path}${Platform.pathSeparator}$key.etag');
      if (await imgFile.exists()) await imgFile.delete();
      if (await etagFile.exists()) await etagFile.delete();
    }
  } catch (_) {}
}

Future<void> invalidateUserAvatars(String userId) async {
  if (userId.isEmpty) return;
  final marker = '/api/users/$userId/avatar';
  final keys = <String>{
    ..._memoryBytes.keys.where((k) => k.contains(marker)),
    ..._missingUntil.keys.where((k) => k.contains(marker)),
    ..._warmedIoUrls.where((k) => k.contains(marker)),
    ApiService.formatImageUrl(marker),
  };
  for (final url in keys) {
    await invalidateAvatarUrl(url);
  }
}

void clearAvatarMemory() {
  _memoryBytes.clear();
  _memoryByteTotal = 0;
  _missingUntil.clear();
  _warmedIoUrls.clear();
  _revalidating.clear();
}

/// Disk- and memory-cached ImageProvider for user and group avatars.
@immutable
class CachedAvatarImage extends ImageProvider<CachedAvatarImage> {
  const CachedAvatarImage(this.url, {this.scale = 1.0});

  final String url;
  final double scale;

  @override
  Future<CachedAvatarImage> obtainKey(ImageConfiguration configuration) {
    return SynchronousFuture<CachedAvatarImage>(this);
  }

  @override
  ImageStreamCompleter loadImage(
    CachedAvatarImage key,
    ImageDecoderCallback decode,
  ) {
    return MultiFrameImageStreamCompleter(
      codec: _loadAsync(key, decode),
      scale: key.scale,
      debugLabel: key.url,
      informationCollector: () => <DiagnosticsNode>[
        DiagnosticsProperty<ImageProvider>('Image provider', this),
        DiagnosticsProperty<CachedAvatarImage>('Image key', key),
      ],
    );
  }

  Future<ui.Codec> _loadAsync(
    CachedAvatarImage key,
    ImageDecoderCallback decode,
  ) async {
    final bytes = await _loadAvatarBytes(key.url);
    if (bytes == null || bytes.isEmpty) {
      PaintingBinding.instance.imageCache.evict(key);
      throw StateError('Unable to load avatar: ${key.url}');
    }
    final buffer = await ui.ImmutableBuffer.fromUint8List(bytes);
    return decode(buffer);
  }

  @override
  bool operator ==(Object other) {
    if (other.runtimeType != runtimeType) return false;
    return other is CachedAvatarImage && other.url == url && other.scale == scale;
  }

  @override
  int get hashCode => Object.hash(url, scale);

  @override
  String toString() =>
      '${objectRuntimeType(this, 'CachedAvatarImage')}("$url", scale: ${scale.toStringAsFixed(1)})';
}
