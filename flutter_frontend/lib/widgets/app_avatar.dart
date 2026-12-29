import 'package:flutter/material.dart';
import '../utils/avatar_image.dart';
import 'skeleton_box.dart';

/// A circular placeholder occupies precisely the same slot as the loaded photo.
class AppAvatar extends StatelessWidget {
  const AppAvatar(
      {super.key,
      this.radius = 20,
      this.backgroundColor,
      this.backgroundImage,
      this.foregroundImage,
      this.onForegroundImageError,
      this.overlayChild = false,
      this.child});
  final double radius;
  final Color? backgroundColor;
  final ImageProvider? backgroundImage;
  final ImageProvider? foregroundImage;
  final ImageErrorListener? onForegroundImageError;
  final bool overlayChild;
  final Widget? child;

  @override
  Widget build(BuildContext context) {
    final size = radius * 2;
    final provider = foregroundImage ?? backgroundImage;
    final fallback = ColoredBox(
      color: backgroundColor ?? Theme.of(context).colorScheme.primary,
      child: Center(
          child: child ??
              Icon(Icons.person_rounded, color: Colors.white, size: radius)),
    );
    final showFallbackWhileLoading = child != null && !overlayChild;
    final photo = provider == null
        ? fallback
        : Image(
            image: provider is ResizeImage
                ? provider
                : resizeAvatar(provider,
                    size: (size * MediaQuery.devicePixelRatioOf(context))
                        .ceil()
                        .clamp(16, 512)
                        .toInt()),
            width: size,
            height: size,
            fit: BoxFit.cover,
            gaplessPlayback: true,
            frameBuilder: (ctx, image, frame, synchronous) {
              if (synchronous) return image;
              if (!showFallbackWhileLoading) {
                return frame != null
                    ? image
                    : SkeletonBox(width: size, height: size, circle: true);
              }
              final reduced =
                  MediaQuery.maybeDisableAnimationsOf(ctx) ?? false;
              final duration = Duration(milliseconds: reduced ? 0 : 140);
              return AnimatedSwitcher(
                duration: duration,
                switchInCurve: Curves.easeOutCubic,
                switchOutCurve: Curves.easeInCubic,
                layoutBuilder: (currentChild, previousChildren) => Stack(
                  fit: StackFit.expand,
                  alignment: Alignment.center,
                  children: [
                    ...previousChildren,
                    if (currentChild != null) currentChild,
                  ],
                ),
                child: frame != null
                    ? KeyedSubtree(key: const ValueKey('photo'), child: image)
                    : KeyedSubtree(
                        key: const ValueKey('fallback'), child: fallback),
              );
            },
            errorBuilder: (_, error, stack) {
              onForegroundImageError?.call(error, stack);
              return fallback;
            },
          );
    return SizedBox.square(
        dimension: size,
        child: ClipOval(
          child: provider != null && overlayChild && child != null
              ? Stack(
                  fit: StackFit.expand, children: [photo, Center(child: child)])
              : photo,
        ));
  }
}
