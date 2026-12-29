import 'dart:async';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';
import '../providers/chat_provider.dart';
import '../services/api_service.dart';
import '../services/network_status.dart';
import '../utils/avatar_cache.dart';
import '../utils/avatar_image.dart';

ImageProvider profileCoverImage(String? url) {
  if (url == null || url.isEmpty) {
    return const ExactAssetImage('assets/profile-cover-bay.webp');
  }
  final image = NetworkImage(ApiService.formatImageUrl(url));
  if (kIsWeb) return image;
  return ResizeImage(image, width: 1200);
}

/// Starts as soon as cached account data is displayed, without waiting for API
/// refreshes, message preloads or the first visit to the profile/contacts tabs.
class AccountImageWarmup extends StatelessWidget {
  const AccountImageWarmup({super.key});
  @override
  Widget build(BuildContext context) {
    return Selector<ChatProvider,
        ({String? userId, String? avatar, String? cover, List<String> avatars})>(
      selector: (_, provider) {
        final user = provider.currentUser;
        final avatars = <String>[];
        final seen = <String>{};
        void addUrl(String? raw) {
          if (raw == null) return;
          final trimmed = raw.trim();
          if (trimmed.isEmpty || trimmed.startsWith('data:')) return;
          final formatted = ApiService.formatImageUrl(trimmed);
          if (formatted.isNotEmpty && seen.add(formatted)) {
            avatars.add(formatted);
          }
        }

        if (user != null) {
          // 1. Visible conversation avatars first (up to 40 rooms).
          for (final conversation in provider.conversations.take(40)) {
            addUrl(conversation.avatar);
          }
          // 2. Current user avatar.
          addUrl(user.avatar);
          // 3. Member avatars from top conversations (for read receipts & headers).
          for (final conversation in provider.conversations.take(12)) {
            for (final member in conversation.members.take(6)) {
              if (member.id != user.id) addUrl(member.avatar);
            }
          }
          // 4. Cached contacts/friends avatars so Contacts tab opens with photos ready.
          for (final friendAvatar in provider.friendAvatarUrls.take(40)) {
            addUrl(friendAvatar);
          }
        }
        return (
          userId: user?.id,
          avatar: user?.avatar,
          cover: user?.coverImage,
          avatars: avatars,
        );
      },
      shouldRebuild: (prev, next) =>
          prev.userId != next.userId ||
          prev.avatar != next.avatar ||
          prev.cover != next.cover ||
          !listEquals(prev.avatars, next.avatars),
      builder: (_, data, __) {
        final images = <ImageProvider>[];
        if (data.userId != null) {
          // Warm all avatars first so chat list, headers, and contacts paint immediately.
          for (final avatarUrl in data.avatars) {
            images.add(resizeAvatar(avatarImageProvider(avatarUrl), size: 192));
          }
          if (data.avatar?.isNotEmpty == true && !kIsWeb) {
            images.add(resizeAvatar(
                avatarImageProvider(ApiService.formatImageUrl(data.avatar!)),
                size: 384));
          }
          // Profile cover loads last so the large banner never blocks avatars.
          images.add(profileCoverImage(data.cover));
        }
        return ValueListenableBuilder<bool>(
          valueListenable: NetworkStatus.online,
          builder: (_, online, __) => ImageWarmup(
            key: ValueKey(data.userId),
            images: images,
            enabled: kIsWeb || online,
            retryKey: online,
            concurrency: 6,
          ),
        );
      },
    );
  }
}

/// Bounded parallel workers share the same ImageCache keys as the visible widgets.
/// Rebuilds do not download duplicates; changed/versioned URLs are warmed automatically.
class ImageWarmup extends StatefulWidget {
  const ImageWarmup(
      {super.key,
      required this.images,
      this.enabled = true,
      this.retryKey,
      this.concurrency = 2,
      this.load});
  final List<ImageProvider> images;
  final bool enabled;
  final Object? retryKey;
  final int concurrency;
  @visibleForTesting
  final Future<void> Function(ImageProvider, BuildContext)? load;
  @override
  State<ImageWarmup> createState() => _ImageWarmupState();
}

class _ImageWarmupState extends State<ImageWarmup> {
  final _done = <ImageProvider>{};
  final _running = <ImageProvider>{};
  final _failed = <ImageProvider>{};
  bool _scheduled = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _schedule();
  }

  @override
  void didUpdateWidget(ImageWarmup oldWidget) {
    super.didUpdateWidget(oldWidget);
    if ((!oldWidget.enabled && widget.enabled) ||
        (widget.retryKey != null && oldWidget.retryKey != widget.retryKey)) {
      _failed.clear();
    }
    _schedule();
  }

  void _schedule() {
    if (_scheduled || !widget.enabled) return;
    _scheduled = true;
    scheduleMicrotask(() {
      _scheduled = false;
      if (mounted) _drain();
    });
  }

  void _drain() {
    if (!mounted || !widget.enabled) return;
    final limit = widget.concurrency < 1 ? 1 : widget.concurrency;
    for (final image in widget.images.toSet()) {
      if (_running.length >= limit) break;
      if (_done.contains(image) ||
          _running.contains(image) ||
          _failed.contains(image)) continue;
      _running.add(image);
      unawaited(_warm(image));
    }
  }

  Future<void> _warm(ImageProvider image) async {
    var success = true;
    try {
      if (widget.load != null) {
        await widget.load!(image, context);
      } else {
        await precacheImage(image, context, onError: (_, __) {
          success = false;
        });
      }
    } catch (_) {
      success = false;
    }
    _running.remove(image);
    if (!mounted) return;
    (success ? _done : _failed).add(image);
    _drain();
  }

  @override
  Widget build(BuildContext context) => const SizedBox.shrink();
}
