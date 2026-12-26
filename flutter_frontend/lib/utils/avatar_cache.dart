import 'package:flutter/painting.dart';
import 'avatar_cache_web.dart' if (dart.library.io) 'avatar_cache_io.dart'
    as impl;

/// Returns a stable ImageProvider backed by persistent disk/HTTP caching.
ImageProvider avatarImageProvider(String url) => impl.avatarImageProvider(url);

/// Persistent & in-memory avatar cache with eager startup preloading.
class AvatarCache {
  AvatarCache._();

  /// Starts fetching and decoding avatar URLs into disk/RAM/ImageCache
  /// immediately on startup without blocking the UI thread.
  static Future<void> warmUrls(
    Iterable<String> urls, {
    int maxConcurrent = 6,
    bool decodeToImageCache = true,
  }) =>
      impl.warmAvatarUrls(
        urls,
        maxConcurrent: maxConcurrent,
        decodeToImageCache: decodeToImageCache,
      );

  /// Removes cached copies for an exact URL (memory, disk, and ImageCache).
  static Future<void> invalidateUrl(String url) => impl.invalidateAvatarUrl(url);

  /// Removes cached copies associated with a user's avatar endpoint.
  static Future<void> invalidateUser(String userId) =>
      impl.invalidateUserAvatars(userId);

  /// Clears in-memory state (useful on logout or in tests).
  static void clearMemory() => impl.clearAvatarMemory();
}
