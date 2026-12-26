import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:flutter_frontend/models/models.dart';
import 'package:flutter_frontend/providers/chat_provider.dart';
import 'package:flutter_frontend/providers/theme_provider.dart';
import 'package:flutter_frontend/screens/chat_screen.dart';
import 'package:flutter_frontend/services/api_service.dart';
import 'package:flutter_frontend/theme/app_theme.dart';
import 'package:flutter_frontend/utils/avatar_cache.dart';
import 'package:flutter_frontend/widgets/account_image_warmup.dart';

class _StubChatProvider extends ChatProvider {
  @override
  Future<void> fetchConversations(
      {bool showLoading = true, bool preload = true}) async {}
}

// 1x1 transparent PNG
final Uint8List _validPng = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=',
);

void main() {
  setUpAll(() async {
    final loader = FontLoader('Roboto')
      ..addFont(rootBundle.load('assets/fonts/Roboto-Regular.ttf'));
    await loader.load();
  });

  tearDown(() {
    AvatarCache.clearMemory();
    PaintingBinding.instance.imageCache.clear();
  });

  testWidgets(
      'mobile bottom tab bar sits flush at the bottom of the screen including iPhone safe area',
      (tester) async {
    tester.view.physicalSize = const Size(390, 844);
    tester.view.devicePixelRatio = 1;
    tester.view.padding = const FakeViewPadding(top: 47, bottom: 34);
    tester.view.viewPadding = const FakeViewPadding(top: 47, bottom: 34);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPadding);
    addTearDown(tester.view.resetViewPadding);

    SharedPreferences.setMockInitialValues({'authToken': 'test-token'});
    ApiService.setClientForTesting(
      MockClient((_) async => http.Response(jsonEncode({'data': []}), 200)),
    );

    final provider = _StubChatProvider()
      ..currentUser =
          UserModel(id: 'me', username: 'tho', fullName: 'Thanh Tho')
      ..conversations = [
        ConversationModel(id: 'c1', name: 'Minh Khang', lastMessage: 'Xin chào'),
      ];

    await tester.pumpWidget(
      MultiProvider(
        providers: [
          ChangeNotifierProvider<ChatProvider>.value(value: provider),
          ChangeNotifierProvider(create: (_) => ThemeProvider()),
        ],
        child: MaterialApp(
          theme: AppTheme.light,
          home: ChatScreen(onLogout: () {}),
        ),
      ),
    );
    for (var i = 0; i < 6; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }

    final navFinder = find.byType(NavigationBar);
    expect(navFinder, findsOneWidget);
    final navRect = tester.getRect(navFinder);
    final navWidget = tester.widget<NavigationBar>(navFinder);

    // Anchored flush to bottom edge (844.0) with no SafeArea gap underneath!
    expect(navRect.bottom, closeTo(844.0, 0.5));
    // Standard 60px bar height + 34px iPhone home indicator inset = 94px total.
    expect(navWidget.height, 60);
    expect(navRect.height, closeTo(94.0, 1.0));
    expect(navWidget.indicatorColor, Colors.transparent);
    expect(tester.takeException(), isNull);

    await tester.pumpWidget(const SizedBox.shrink());
    provider.dispose();
    await tester.pump();
  });

  testWidgets(
      'AvatarCache persists avatars to disk/memory so second load requires zero HTTP requests and caches 404s',
      (tester) async {
    final requests = <String>[];
    final avatarUrl =
        'https://example.test/api/users/u_${DateTime.now().microsecondsSinceEpoch}/avatar?v=1';
    final missingUrl =
        'https://example.test/api/users/missing_${DateTime.now().microsecondsSinceEpoch}/avatar';

    ApiService.setClientForTesting(
      MockClient((req) async {
        requests.add(req.url.toString());
        if (req.url.toString() == avatarUrl) {
          return http.Response.bytes(
            _validPng,
            200,
            headers: {'content-type': 'image/png', 'etag': '"abc-1"'},
          );
        }
        return http.Response('Not Found', 404);
      }),
    );

    // First load fetches over HTTP and caches to RAM + disk.
    await tester.runAsync(() async {
      await AvatarCache.warmUrls([avatarUrl, missingUrl], maxConcurrent: 4);
    });
    expect(requests.where((u) => u == avatarUrl).length, 1);
    expect(requests.where((u) => u == missingUrl).length, 1);

    // Clear RAM caches to simulate app restart: disk cache should serve avatar with 0 HTTP requests.
    AvatarCache.clearMemory();
    PaintingBinding.instance.imageCache.clear();
    await tester.runAsync(() async {
      await AvatarCache.warmUrls([avatarUrl], maxConcurrent: 2);
    });
    expect(requests.where((u) => u == avatarUrl).length, 1);

    // Invalidating the URL clears disk + RAM cache so subsequent warm fetches again.
    await tester.runAsync(() async {
      await AvatarCache.invalidateUrl(avatarUrl);
      await AvatarCache.warmUrls([avatarUrl], maxConcurrent: 2);
    });
    expect(requests.where((u) => u == avatarUrl).length, 2);

    // Missing URL is negatively cached and does not hammer the server again.
    await tester.runAsync(() async {
      await AvatarCache.warmUrls([missingUrl], maxConcurrent: 2);
      await AvatarCache.warmUrls([missingUrl], maxConcurrent: 2);
    });
    expect(requests.where((u) => u == missingUrl).length, 2);
  });

  testWidgets(
      'AccountImageWarmup prioritizes conversation & friend avatars ahead of profile cover',
      (tester) async {
    SharedPreferences.setMockInitialValues({'authToken': 'test-token'});
    final provider = _StubChatProvider()
      ..currentUser = UserModel(
        id: 'me',
        username: 'tho',
        fullName: 'Thanh Tho',
        avatar: 'https://example.test/api/users/me/avatar?v=1',
        coverImage: 'https://example.test/api/users/me/cover?v=1',
      )
      ..conversations = [
        ConversationModel(
          id: 'c1',
          name: 'Alice',
          avatar: 'https://example.test/api/users/alice/avatar?v=1',
        ),
        ConversationModel(
          id: 'c2',
          name: 'Bob',
          avatar: 'https://example.test/api/users/bob/avatar?v=1',
        ),
      ]
      ..friendAvatarUrls = const [
        'https://example.test/api/users/friend1/avatar?v=1',
      ];

    await tester.pumpWidget(
      ChangeNotifierProvider<ChatProvider>.value(
        value: provider,
        child: const MaterialApp(home: AccountImageWarmup()),
      ),
    );
    await tester.pump();

    final warmup = tester.widget<ImageWarmup>(find.byType(ImageWarmup));
    expect(warmup.concurrency, greaterThanOrEqualTo(6));
    // Conversation avatars & friend avatars must precede the profile cover image.
    final descriptions = warmup.images
        .map((img) =>
            (img is ResizeImage ? img.imageProvider : img).toString())
        .toList();
    final aliceIdx = descriptions.indexWhere((s) => s.contains('/alice/avatar'));
    final bobIdx = descriptions.indexWhere((s) => s.contains('/bob/avatar'));
    final friendIdx =
        descriptions.indexWhere((s) => s.contains('/friend1/avatar'));
    final coverIdx = descriptions.indexWhere((s) => s.contains('/me/cover'));
    expect(aliceIdx, greaterThanOrEqualTo(0));
    expect(bobIdx, greaterThanOrEqualTo(0));
    expect(friendIdx, greaterThanOrEqualTo(0));
    expect(coverIdx, greaterThan(aliceIdx));
    expect(coverIdx, greaterThan(bobIdx));
    expect(coverIdx, greaterThan(friendIdx));

    await tester.pumpWidget(const SizedBox.shrink());
    provider.dispose();
    await tester.pump();
  });
}
