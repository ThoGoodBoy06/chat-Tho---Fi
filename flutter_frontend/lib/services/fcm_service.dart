import 'dart:async';
import 'dart:math';
import 'package:shared_preferences/shared_preferences.dart';
import 'dart:convert';
import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';
import 'package:firebase_core/firebase_core.dart';
import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import 'package:http/http.dart' as http;
import 'api_service.dart';
import 'sound_service.dart';
import '../utils/web_helpers.dart';

/// Hàm xử lý thông báo ngầm khi app bị đóng (Kill State / Terminated)
Future<FirebaseApp> _initializeFirebase() {
  const appId = String.fromEnvironment('FIREBASE_APP_ID');
  if (appId.isEmpty) return Firebase.initializeApp();
  return Firebase.initializeApp(
      options: const FirebaseOptions(
    appId: appId,
    apiKey: String.fromEnvironment('FIREBASE_API_KEY'),
    messagingSenderId: String.fromEnvironment('FIREBASE_SENDER_ID'),
    projectId: 'chat-tho-fi',
  ));
}

@pragma('vm:entry-point')
Future<void> _firebaseMessagingBackgroundHandler(RemoteMessage message) async {
  try {
    await _initializeFirebase();
    debugPrint('🔥 [FCMService] Background Message ID: ${message.messageId}');
    final data = message.data;
    final msgId = data['messageId']?.toString();
    final convId = data['conversationId']?.toString();
    if (msgId != null && msgId.isNotEmpty) {
      final url = Uri.parse(
          'https://chat-tho-fi-vn-9s8u.onrender.com/api/chat/messages/mark-delivered');
      await http
          .post(
            url,
            headers: {'Content-Type': 'application/json'},
            body: jsonEncode({
              'messageId': msgId,
              if (convId != null) 'conversationId': convId,
            }),
          )
          .timeout(const Duration(seconds: 8));
      debugPrint('✅ [FCMService] Sent background markAsDelivered for $msgId');
    }
  } catch (e) {
    debugPrint('⚠️ [FCMService] Lỗi xử lý Background Message: $e');
  }
}

class FCMService {
  static final opened = ValueNotifier<Map<String, dynamic>?>(null);
  static StreamSubscription<String>? _refresh;
  static bool _listening = false;
  static int _session = 0;
  static Future<String> _installation() async {
    final prefs = await SharedPreferences.getInstance();
    final existing = prefs.getString('pushInstallation');
    if (existing != null) return existing;
    final random = Random.secure();
    final id = base64UrlEncode(List.generate(18, (_) => random.nextInt(256)));
    await prefs.setString('pushInstallation', id);
    return id;
  }

  static Future<void> logout() async {
    _session++;
    opened.value = null;
    await _refresh?.cancel();
    if (kIsWeb) markWebPushRegistered(false);
    await ApiService.unregisterPush();
  }

  static bool _isRegistering = false;
  static final FlutterLocalNotificationsPlugin _localNotifications =
      FlutterLocalNotificationsPlugin();

  // VAPID Key thực tế từ Firebase Console (chat-tho-fi)
  static const String webVapidKey =
      "BBtraQSvar7RExe_T8aVhoA3TebgLw0S-ucoMcuV-Oef-H7ULkJGWyBctnxfY5tLnawpWQ9Wn8Aihi-wJaLiGu0";

  /// Yêu cầu cấp quyền và lấy FCM Token chủ động khi người dùng bấm nút (Dành riêng cho iOS WebKit User Gesture)
  static Future<bool> requestPermissionAndRegisterToken() async {
    try {
      if (kIsWeb) {
        final granted = await requestWebNotificationPermission();
        if (granted) {
          final token = await getFcmTokenFromWebJs(webVapidKey);
          final deviceId = getWebDeviceId();
          if (token != null && token.isNotEmpty) {
            final saved = await ApiService.updateFcmToken(token,
                platform: 'web', deviceId: deviceId);
            markWebPushRegistered(saved);
            return saved;
          }
        }
      }
    } catch (e) {
      debugPrint('⚠️ [FCMService] Lỗi xin quyền thủ công: $e');
    }
    return false;
  }

  /// Khởi tạo và Đăng ký FCM Device Token
  static Future<void> initAndRegisterToken() async {
    if (_isRegistering) return;
    if (!kIsWeb &&
        defaultTargetPlatform != TargetPlatform.android &&
        defaultTargetPlatform != TargetPlatform.iOS) return;
    _isRegistering = true;
    final session = _session;

    try {
      if (kIsWeb) {
        markWebPushRegistered(false);
        // 🌐 Xử lý FCM cho nền tảng Web PWA (Thuần Web Push API & Service Worker)
        final token = await getFcmTokenFromWebJs(webVapidKey);
        final deviceId = getWebDeviceId();
        if (session != _session) return;

        if (token != null && token.isNotEmpty) {
          final saved = await ApiService.updateFcmToken(token,
              platform: 'web', deviceId: deviceId);
          markWebPushRegistered(saved);
        } else {
          debugPrint(
              '⚠️ [FCM Web] Chưa lấy được FCM Token Web (Cần cấp quyền hoặc Add to Home Screen trên iOS 16.4+).');
        }
      } else {
        // 📱 Xử lý FCM cho Mobile Native (Android & iOS)
        await _initializeFirebase();

        // Đăng ký Background Handler
        FirebaseMessaging.onBackgroundMessage(
            _firebaseMessagingBackgroundHandler);

        // Xin quyền nhận thông báo
        final messaging = FirebaseMessaging.instance;
        final settings = await messaging.requestPermission(
          alert: true,
          badge: true,
          sound: true,
          criticalAlert: false,
        );

        debugPrint('🔔 Authorization status: ${settings.authorizationStatus}');

        // Khởi tạo Local Notifications Channel chỉ riêng cho Mobile
        if (session != _session) return;
        if (!_listening) {
          await _initLocalNotifications();
          FirebaseMessaging.onMessage.listen(_showForegroundNotification);
          FirebaseMessaging.onMessageOpenedApp
              .listen((m) => opened.value = m.data);
          _listening = true;
          final initial = await messaging.getInitialMessage();
          if (initial != null && session == _session)
            opened.value = initial.data;
        }
        if (settings.authorizationStatus == AuthorizationStatus.denied) return;
        final installation = await _installation();

        // Vòng lặp chờ APNs token sẵn sàng trên iOS và lấy FCM Token
        String? token;
        final platformStr =
            defaultTargetPlatform == TargetPlatform.iOS ? 'ios' : 'android';

        for (int i = 0; i < 10; i++) {
          try {
            if (defaultTargetPlatform == TargetPlatform.iOS) {
              if (await messaging.getAPNSToken() == null) {
                await Future.delayed(const Duration(milliseconds: 800));
                continue;
              }
            }
            token = await messaging.getToken();
            if (token != null && token.isNotEmpty) break;
          } catch (_) {}
          await Future.delayed(const Duration(milliseconds: 800));
        }
        if (session != _session) return;
        await _refresh?.cancel();
        if (session != _session) return;
        _refresh = messaging.onTokenRefresh.listen((value) {
          if (session == _session)
            ApiService.updateFcmToken(value,
                platform: platformStr, deviceId: installation);
        });
        if (token != null && token.isNotEmpty) {
          await ApiService.updateFcmToken(token,
              platform: platformStr, deviceId: installation);
        }
      }
    } catch (e) {
      debugPrint('⚠️ [FCMService] Ngoại lệ khi đăng ký FCM: $e');
    } finally {
      _isRegistering = false;
    }
  }

  /// Khởi tạo kênh thông báo Local Notification trên Android/iOS
  static Future<void> _initLocalNotifications() async {
    const androidSettings =
        AndroidInitializationSettings('@mipmap/ic_launcher');
    const iosSettings = DarwinInitializationSettings(
      requestAlertPermission: true,
      requestBadgePermission: true,
      requestSoundPermission: true,
      requestCriticalPermission: false,
    );

    const initSettings =
        InitializationSettings(android: androidSettings, iOS: iosSettings);
    void tap(NotificationResponse response) {
      final payload = response.payload;
      if (payload != null && payload.isNotEmpty)
        opened.value = jsonDecode(payload) as Map<String, dynamic>;
    }

    await _localNotifications.initialize(initSettings,
        onDidReceiveNotificationResponse: tap);
    final launch = await _localNotifications.getNotificationAppLaunchDetails();
    if (launch?.didNotificationLaunchApp == true &&
        launch?.notificationResponse != null) {
      tap(launch!.notificationResponse!);
    }

    // Tạo Notification Channel riêng cho Android
    final androidPlugin =
        _localNotifications.resolvePlatformSpecificImplementation<
            AndroidFlutterLocalNotificationsPlugin>();

    if (androidPlugin != null) {
      // Kênh cuộc gọi đến
      const callChannel = AndroidNotificationChannel(
        'incoming_calls_v3',
        'Cuộc gọi đến',
        description: 'Thông báo cuộc gọi đến kèm âm thanh chuông',
        importance: Importance.max,
        playSound: true,
        sound: RawResourceAndroidNotificationSound('ringtone'),
        enableVibration: true,
      );

      // Kênh tin nhắn
      const chatChannel = AndroidNotificationChannel(
        'chat_messages_v3',
        'Tin nhắn mới',
        description: 'Thông báo tin nhắn mới',
        importance: Importance.high,
        playSound: true,
        sound: RawResourceAndroidNotificationSound('amthanhtinnhan'),
        enableVibration: true,
      );

      await androidPlugin.createNotificationChannel(callChannel);
      await androidPlugin.createNotificationChannel(chatChannel);
    }
  }

  /// Hiển thị thông báo khi app đang chạy Foreground
  static void _showForegroundNotification(RemoteMessage message) {
    final notification = message.notification;
    final data = message.data;

    if (data['type'] == 'chat' &&
        WidgetsBinding.instance.lifecycleState == AppLifecycleState.resumed)
      return;
    bool isCall = data['type'] == 'INCOMING_CALL' ||
        data['type'] == 'call' ||
        data['type'] == 'incoming_call';
    if (isCall) {
      SoundService.playRingtone();
    } else {
      SoundService.playMessageSound();
    }

    if (notification != null) {
      _localNotifications.show(
        notification.hashCode,
        notification.title ?? 'Thông báo',
        notification.body ?? '',
        NotificationDetails(
          android: AndroidNotificationDetails(
            isCall ? 'incoming_calls_v3' : 'chat_messages_v3',
            isCall ? 'Cuộc gọi đến' : 'Tin nhắn mới',
            importance: Importance.max,
            priority: Priority.high,
            playSound: true,
            enableVibration: true,
            sound: RawResourceAndroidNotificationSound(
                isCall ? 'ringtone' : 'amthanhtinnhan'),
          ),
          iOS: DarwinNotificationDetails(
            sound: isCall ? 'ringtone.mp3' : 'amthanhtinnhan.mp3',
            presentSound: true,
            presentAlert: true,
            presentBadge: true,
            presentBanner: true,
            presentList: true,
          ),
        ),
        payload: jsonEncode(data),
      );
    }
  }
}
