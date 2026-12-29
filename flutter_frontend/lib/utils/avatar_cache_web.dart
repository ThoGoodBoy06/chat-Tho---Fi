import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'package:flutter/painting.dart';
import '../services/api_service.dart';
import 'avatar_image.dart';

const String _avatarCacheStorageName = 'chat-thofi-avatars-v1';

final Set<String> _warmedWebUrls = <String>{};
final Set<String> _inFlightWebUrls = <String>{};

ImageProvider avatarImageProvider(String url) => NetworkImage(url);

Future<void> _deleteFromBrowserAvatarCache(
  bool Function(String reqUrl) matches,
) async {
  try {
    if (!globalContext.has('caches')) return;
    final caches = globalContext['caches'] as JSObject?;
    if (caches == null) return;
    final cache = await caches
        .callMethod<JSPromise<JSAny?>>(
          'open'.toJS,
          _avatarCacheStorageName.toJS,
        )
        .toDart as JSObject?;
    if (cache == null) return;
    final keys = await cache
        .callMethod<JSPromise<JSAny?>>('keys'.toJS)
        .toDart as JSObject?;
    if (keys == null) return;
    final length = (keys['length'] as JSNumber?)?.toDartInt ?? 0;
    for (var i = 0; i < length; i++) {
      final request = keys.getProperty<JSAny?>(i.toJS) as JSObject?;
      if (request == null) continue;
      final reqUrl = (request['url'] as JSString?)?.toDart ?? '';
      if (reqUrl.isNotEmpty && matches(reqUrl)) {
        await cache
            .callMethod<JSPromise<JSAny?>>('delete'.toJS, request)
            .toDart;
      }
    }
  } catch (_) {
    // Cache Storage may be unavailable (e.g. private browsing / non-secure context).
  }
}

Future<void> warmAvatarUrls(
  Iterable<String> urls, {
  int maxConcurrent = 6,
  bool decodeToImageCache = true,
}) async {
  // Do not skip when offline on Web: the Service Worker's chat-thofi-avatars-v1
  // cache can still serve previously cached avatars immediately.
  final queue = <String>[];
  final seen = <String>{};
  for (final raw in urls) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) continue;
    final formatted = ApiService.formatImageUrl(trimmed);
    if (formatted.isEmpty || formatted.startsWith('data:')) continue;
    if (_warmedWebUrls.contains(formatted) || _inFlightWebUrls.contains(formatted)) {
      continue;
    }
    if (seen.add(formatted)) queue.add(formatted);
  }
  if (queue.isEmpty) return;

  var cursor = 0;
  final workerCount =
      maxConcurrent < 1 ? 1 : (maxConcurrent > queue.length ? queue.length : maxConcurrent);

  Future<void> worker() async {
    while (cursor < queue.length) {
      final url = queue[cursor++];
      if (!_inFlightWebUrls.add(url)) continue;
      final completer = Completer<void>();
      final provider = resizeAvatar(NetworkImage(url), size: 192);
      final stream = provider.resolve(ImageConfiguration.empty);
      late final ImageStreamListener listener;
      listener = ImageStreamListener(
        (_, __) {
          stream.removeListener(listener);
          _inFlightWebUrls.remove(url);
          _warmedWebUrls.add(url);
          if (_warmedWebUrls.length > 400) _warmedWebUrls.clear();
          if (!completer.isCompleted) completer.complete();
        },
        onError: (_, __) {
          stream.removeListener(listener);
          _inFlightWebUrls.remove(url);
          if (!completer.isCompleted) completer.complete();
        },
      );
      stream.addListener(listener);
      await completer.future.timeout(
        const Duration(seconds: 8),
        onTimeout: () {
          stream.removeListener(listener);
          _inFlightWebUrls.remove(url);
        },
      );
    }
  }

  await Future.wait(List.generate(workerCount, (_) => worker()));
}

void _evictAvatarMemory(String formatted) {
  _warmedWebUrls.remove(formatted);
  _inFlightWebUrls.remove(formatted);
  final provider = NetworkImage(formatted);
  PaintingBinding.instance.imageCache.evict(provider);
  PaintingBinding.instance.imageCache.evict(resizeAvatar(provider, size: 192));
  PaintingBinding.instance.imageCache.evict(resizeAvatar(provider, size: 384));
}

Future<void> invalidateAvatarUrl(String url) async {
  final formatted = ApiService.formatImageUrl(url);
  if (formatted.isEmpty) return;
  _evictAvatarMemory(formatted);
  final parsed = Uri.tryParse(formatted);
  final matchByPath = parsed != null && parsed.query.isEmpty;
  await _deleteFromBrowserAvatarCache((reqUrl) {
    if (reqUrl == formatted) return true;
    if (matchByPath) {
      final reqUri = Uri.tryParse(reqUrl);
      return reqUri != null &&
          reqUri.origin == parsed.origin &&
          reqUri.path == parsed.path;
    }
    return false;
  });
}

Future<void> invalidateUserAvatars(String userId) async {
  if (userId.isEmpty) return;
  final marker = '/api/users/$userId/avatar';
  final matching = _warmedWebUrls.where((u) => u.contains(marker)).toList();
  for (final u in matching) {
    _evictAvatarMemory(u);
  }
  final formattedMarker = ApiService.formatImageUrl(marker);
  if (formattedMarker.isNotEmpty) {
    _evictAvatarMemory(formattedMarker);
  }
  await _deleteFromBrowserAvatarCache((reqUrl) => reqUrl.contains(marker));
}

void clearAvatarMemory() {
  _warmedWebUrls.clear();
  _inFlightWebUrls.clear();
}
