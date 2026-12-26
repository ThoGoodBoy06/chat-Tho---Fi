import 'dart:async';
import 'package:flutter/painting.dart';
import '../services/api_service.dart';
import '../services/network_status.dart';
import 'avatar_image.dart';

final Set<String> _warmedWebUrls = <String>{};
final Set<String> _inFlightWebUrls = <String>{};

ImageProvider avatarImageProvider(String url) => NetworkImage(url);

Future<void> warmAvatarUrls(
  Iterable<String> urls, {
  int maxConcurrent = 6,
  bool decodeToImageCache = true,
}) async {
  if (!NetworkStatus.online.value) return;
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
      if (!NetworkStatus.online.value) return;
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

Future<void> invalidateAvatarUrl(String url) async {
  final formatted = ApiService.formatImageUrl(url);
  if (formatted.isEmpty) return;
  _warmedWebUrls.remove(formatted);
  _inFlightWebUrls.remove(formatted);
  final provider = NetworkImage(formatted);
  PaintingBinding.instance.imageCache.evict(provider);
  PaintingBinding.instance.imageCache.evict(resizeAvatar(provider, size: 192));
  PaintingBinding.instance.imageCache.evict(resizeAvatar(provider, size: 384));
}

Future<void> invalidateUserAvatars(String userId) async {
  if (userId.isEmpty) return;
  final marker = '/api/users/$userId/avatar';
  final matching = _warmedWebUrls.where((u) => u.contains(marker)).toList();
  for (final u in matching) {
    await invalidateAvatarUrl(u);
  }
  await invalidateAvatarUrl(marker);
}

void clearAvatarMemory() {
  _warmedWebUrls.clear();
  _inFlightWebUrls.clear();
}
