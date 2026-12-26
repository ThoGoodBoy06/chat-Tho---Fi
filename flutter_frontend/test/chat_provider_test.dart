import 'dart:async';
import 'dart:convert';

import 'package:flutter_frontend/models/models.dart';
import 'package:flutter_frontend/providers/chat_provider.dart';
import 'package:flutter_frontend/services/api_service.dart';
import 'package:flutter_frontend/services/socket_service.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

class _PendingResponse {
  final started = Completer<void>();
  final response = Completer<http.Response>();

  void complete(List<Map<String, dynamic>> data, {int status = 200}) {
    response.complete(http.Response(jsonEncode({'data': data}), status));
  }
}

class _ApiHarness {
  final _pending = <String, List<_PendingResponse>>{};
  final requests = <String, int>{};
  final unexpected = <String>[];

  _PendingResponse enqueue(String path) {
    final pending = _PendingResponse();
    (_pending[path] ??= []).add(pending);
    return pending;
  }

  Future<http.Response> handle(http.Request request) async {
    if (request.method == 'POST') {
      return http.Response('{}', 200);
    }
    final path = request.url.path;
    if (path.endsWith('/pins')) return http.Response('{"data":[]}',200);
    requests[path] = (requests[path] ?? 0) + 1;
    final queue = _pending[path];
    if (queue == null || queue.isEmpty) {
      unexpected.add('${request.method} $path');
      return http.Response('{}', 500);
    }
    final pending = queue.removeAt(0);
    pending.started.complete();
    return pending.response.future;
  }
}

UserModel _user(String id) => UserModel(id: id, username: id, fullName: id);

ConversationModel _conversation(String id) =>
    ConversationModel(id: id, name: id);

Map<String, dynamic> _message(String id, String conversationId,
        {int second = 0}) =>
    {
      'id': id,
      'conversationId': conversationId,
      'senderId': 'partner',
      'content': 'Message $id',
      'createdAt': DateTime.utc(2026, 1, 1, 0, 0, second).toIso8601String(),
    };

List<String> _messageIds(ChatProvider provider) =>
    provider.messages.map((message) => message.id).toList();

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _ApiHarness api;
  late ChatProvider provider;
  var disposed = false;

  setUp(() {
    SharedPreferences.setMockInitialValues({'authToken': 'test-token'});
    api = _ApiHarness();
    ApiService.setClientForTesting(MockClient(api.handle));
    // Socket connection is unrelated to these HTTP state transitions.
    provider = ChatProvider()..currentUser = _user('alice');
    disposed = false;
  });

  tearDown(() {
    if (!disposed) provider.dispose();
    SocketService.disconnect();
    expect(api.unexpected, isEmpty,
        reason: 'All test HTTP traffic must be mocked.');
  });

  test('read marker advances once per reader and ignores stale receipts', () {
    provider.selectedConversation = _conversation('a');
    provider.messages = [for (final i in [1,2]) MessageModel.fromJson({
      ..._message('m$i','a',second:i), 'senderId':'alice','isDelivered':true,
    })];
    void read(String who, String id) => provider.applyReadReceipt({
      'conversationId':'a','readBy':who,'lastReadMessageId':id,
    });
    read('alice','m2');
    expect(provider.messages.last.isRead,false);
    read('bob','m1');
    read('eve','m1');
    read('bob','m2');
    read('bob','m1');
    expect(provider.readersFor('a','m2'), ['bob']);
    expect(provider.readersFor('a','m1'), ['eve']);
    expect(provider.animateRead('m2'),isTrue);
  });

  test('private media uses only the active API origin', () {
    final url = ApiService.baseUrl + '/chat/messages/abc-123/media';
    expect(ApiService.isChatMedia(url),isTrue);
    expect(ApiService.isChatMedia('https://example.org/api/chat/messages/abc/media'),isFalse);
    expect(ApiService.isChatMedia(url + '/extra'),isFalse);
  });

  test('receipt arriving before send acknowledgement survives the unread acknowledgement', () async {
    provider.selectedConversation = _conversation('a');
    final response = Completer<http.Response>();
    ApiService.setClientForTesting(MockClient((_) => response.future));
    final sending = provider.sendMessage('Hello');
    final tempId = provider.messages.single.id;
    provider.applyReadReceipt({'conversationId': 'a', 'readBy': 'partner', 'lastReadMessageId': 'saved'});
    response.complete(http.Response(jsonEncode({'success': true, 'data': {
      ..._message('saved', 'a'), 'senderId': 'alice', 'clientTempId': tempId,
      'content': 'Hello', 'isRead': false, 'isDelivered': false,
    }}), 201));
    await sending;
    expect(provider.messages.single.isRead, true);
    expect(provider.messages.single.isDelivered, true);
    provider.addRealtimeMessage(provider.messages.single.copyWith(isRead: false, isDelivered: false));
    expect(provider.messages.single.isRead, true);
  });

  test('read watermark does not mark newer messages or the reader own receipts', () {
    provider.selectedConversation = _conversation('a');
    provider.messages = List.generate(3, (i) => MessageModel.fromJson({
      ..._message('m$i', 'a', second: i), 'senderId': 'alice'}));
    provider.applyReadReceipt({'conversationId': 'a', 'readBy': 'partner',
      'lastReadMessageId': 'm1', 'lastReadCreatedAt': DateTime.utc(2026, 1, 1, 0, 0, 1).toIso8601String()});
    expect(provider.messages.map((m) => m.isRead), [true, true, false]);
    provider.applyReadReceipt({'conversationId': 'a', 'readBy': 'alice', 'lastReadMessageId': 'm2'});
    expect(provider.messages.last.isRead, false);
  });

  test('message snapshots stay stable until the displayed history changes', () {
    provider.selectedConversation = _conversation('a');
    final original = MessageModel.fromJson({
      ..._message('optimistic-1', 'a'),
      'senderId': 'alice',
      'clientTempId': 'optimistic-1',
    });
    provider.messages = [original];
    final pending = provider.messages;
    provider.setReplyingToMessage(original);
    expect(provider.messages, same(pending));

    provider.addRealtimeMessage(original.copyWith(id: 'saved'));
    final confirmed = provider.messages;
    expect(confirmed.single.id, 'saved');
    expect(pending.single, same(original));

    provider.applyReadReceipt({
      'conversationId': 'a',
      'readBy': 'partner',
      'lastReadMessageId': 'saved',
    });
    expect(provider.messages.single.isRead, isTrue);
    expect(confirmed.single.isRead, isFalse);
    expect(() => confirmed.clear(), throwsUnsupportedError);
  });

  test('older pages share an in-flight request, retry and ignore a previous conversation', () async {
    final olderCursors = <String>[];
    var olderRequests = 0;
    final latePage = Completer<http.Response>();
    ApiService.setClientForTesting(MockClient((request) async {
      if (request.url.path.endsWith('/a/messages')) {
        final cursor = request.url.queryParameters['before'];
        if (cursor != null) {
          olderCursors.add(cursor);
          olderRequests++;
          return olderRequests == 1
              ? http.Response('{}', 503)
              : await latePage.future;
        }
        return http.Response(jsonEncode({
          'data': [_message('a-current', 'a', second: 1)],
          'hasMore': true,
        }), 200);
      }
      if (request.url.path.endsWith('/b/messages')) {
        return http.Response(jsonEncode({
          'data': [_message('b-current', 'b')],
          'hasMore': false,
        }), 200);
      }
      return http.Response('{"data":[]}', 200);
    }));

    await provider.selectConversation(_conversation('a'));
    final first = provider.loadOlderMessages();
    expect(provider.loadOlderMessages(), same(first));
    await first;
    expect(provider.olderMessagesLoadFailed, isTrue);
    expect(provider.hasOlderMessages, isTrue);

    final retry = provider.loadOlderMessages();
    await provider.selectConversation(_conversation('b'));
    latePage.complete(http.Response(jsonEncode({
      'data': [_message('a-old', 'a')],
      'hasMore': false,
    }), 200));
    await retry;
    expect(olderCursors, ['a-current', 'a-current']);
    expect(_messageIds(provider), ['b-current']);
    expect(provider.hasOlderMessages, isFalse);
    expect(provider.isLoadingOlderMessages, isFalse);
    expect(provider.olderMessagesLoadFailed, isFalse);
  });

  test('identical rapid messages reconcile by client ID and late relays cannot replace saved messages', () {
    provider.selectedConversation = _conversation('a');
    MessageModel message(String id, String temp) => MessageModel(
      id: id, clientTempId: temp, conversationId: 'a', senderId: 'partner',
      content: 'Same text', createdAt: DateTime.utc(2026, 1, 1),
    );
    provider.addRealtimeMessage(message('optimistic-1', 'optimistic-1'));
    provider.addRealtimeMessage(message('optimistic-2', 'optimistic-2'));
    expect(provider.messages.length, 2);
    provider.addRealtimeMessage(message('saved-2', 'optimistic-2'));
    provider.addRealtimeMessage(message('saved-1', 'optimistic-1'));
    expect(_messageIds(provider), ['saved-1', 'saved-2']);
    expect(provider.addRealtimeMessage(message('optimistic-1', 'optimistic-1')), false);
    expect(_messageIds(provider), ['saved-1', 'saved-2']);
  });

  test('sending appears immediately, carries correlation ID and reports HTTP failure', () async {
    provider.selectedConversation = _conversation('a');
    final response = Completer<http.Response>();
    late Map<String, dynamic> sentBody;
    ApiService.setClientForTesting(MockClient((request) async {
      sentBody = jsonDecode(request.body) as Map<String, dynamic>;
      return response.future;
    }));
    final pending = provider.sendMessage('Instant');
    expect(provider.messages.single.content, 'Instant');
    expect(provider.messages.single.status, 'sending');
    await Future<void>.delayed(Duration.zero);
    expect(sentBody['clientTempId'], provider.messages.single.id);
    response.complete(http.Response('{"success":false}', 503));
    await pending;
    expect(provider.messages.single.status, 'error');
  });

  test('startup prepares recent messages and selection reuses the in-flight request', () async {
    final list = api.enqueue('/api/chat/conversations');
    final history = api.enqueue('/api/chat/a/messages');
    final preparation = provider.prepareInitialConversations();
    await list.started.future;
    list.complete([{'id': 'a', 'name': 'a'}]);
    await history.started.future;
    final selection = provider.selectConversation(provider.conversations.single);
    history.complete([_message('ready', 'a')]);
    await Future.wait([preparation, selection]);
    expect(_messageIds(provider), ['ready']);
    expect(api.requests['/api/chat/a/messages'], 1);
  });

  test('startup preload is bounded and can prepare a newly recent conversation later', () async {
    final list = api.enqueue('/api/chat/conversations');
    final histories = List.generate(5, (i) => api.enqueue('/api/chat/$i/messages'));
    final preparation = provider.prepareInitialConversations();
    await list.started.future;
    list.complete(List.generate(6, (i) => {'id': '$i', 'name': '$i'}));
    for (var i = 0; i < histories.length; i++) {
      await histories[i].started.future;
      histories[i].complete([_message('ready-$i', '$i')]);
    }
    await preparation;
    expect(api.requests['/api/chat/5/messages'], isNull);
    await provider.prepareInitialConversations();
    final later = api.enqueue('/api/chat/5/messages');
    provider.conversations = [_conversation('5'), ...provider.conversations.take(5)];
    final secondPreparation = provider.prepareInitialConversations();
    await later.started.future;
    later.complete([_message('ready-5', '5')]);
    await secondPreparation;
    expect(api.requests['/api/chat/5/messages'], 1);
  });

  test('realtime message changes notify listeners once', () async {
    provider.selectedConversation = _conversation('a');
    provider.selectedConversationId = 'a';
    provider.conversations = [_conversation('a')];
    var notifications = 0;
    provider.addListener(() => notifications++);

    provider
        .addRealtimeMessage(MessageModel.fromJson(_message('live-once', 'a')));

    expect(notifications, 1);
    expect(_messageIds(provider), ['live-once']);
  });

  test('local cache stays bounded and preserves recent message order', () async {
    provider.selectedConversation = _conversation('a');
    provider.selectedConversationId = 'a';
    for (var i = 0; i < 8; i++) {
      provider.addRealtimeMessage(MessageModel(
        id: 'bounded-$i', conversationId: 'a', senderId: 'partner',
        content: '"\\\n' * 15000,
        createdAt: DateTime.utc(2026, 1, 1, 0, 0, i),
      ));
    }
    await Future<void>.delayed(const Duration(milliseconds: 350));
    final prefs = await SharedPreferences.getInstance();
    final cached = prefs.getString('cached_msgs_a')!;
    expect(cached.length, lessThanOrEqualTo(512 * 1024));
    final decoded = jsonDecode(cached) as List;
    expect(decoded.last['id'], 'bounded-7');
    expect(decoded.length, lessThan(8));
    final ids = decoded.map((m) => m['id']).toList();
    expect(ids, List.generate(decoded.length, (i) => 'bounded-' + (8 - decoded.length + i).toString()));
    expect(decoded.last['content'], provider.messages.last.content);
  });

  test('oversized text stays in memory without entering persistent cache', () async {
    provider.selectedConversation = _conversation('a');
    provider.selectedConversationId = 'a';
    provider.addRealtimeMessage(MessageModel(
      id: 'oversized', conversationId: 'a', senderId: 'partner',
      content: 'x' * (600 * 1024), createdAt: DateTime.utc(2026, 1, 1),
    ));
    await Future<void>.delayed(const Duration(milliseconds: 350));
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getString('cached_msgs_a'), isNull);
    expect(provider.messages.single.content.length, 600 * 1024);
  });

  test('large inline media is not written into the local message cache',
      () async {
    provider.selectedConversation = _conversation('a');
    provider.selectedConversationId = 'a';
    final payload = 'data:image/png;base64,${'A' * 40000}';

    provider.addRealtimeMessage(MessageModel(
      id: 'large-media',
      conversationId: 'a',
      senderId: 'partner',
      type: 'image',
      content: payload,
      imageUrl: payload,
      createdAt: DateTime.utc(2026, 1, 1),
    ));
    await Future<void>.delayed(const Duration(milliseconds: 350));

    expect(provider.messages.single.content, payload);
    final prefs = await SharedPreferences.getInstance();
    final cached = prefs.getString('cached_msgs_a');
    expect(cached, isNull);
    expect(cached ?? '', isNot(contains(payload)));
  });

  test(
      'reselecting the current conversation avoids a redundant state notification',
      () async {
    final pending = api.enqueue('/api/chat/a/messages');
    final firstLoad = provider.selectConversation(_conversation('a'));
    await pending.started.future;
    pending.complete([_message('a-1', 'a')]);
    await firstLoad;

    var notifications = 0;
    provider.addListener(() => notifications++);
    final refresh = api.enqueue('/api/chat/a/messages');
    final reselect = provider.selectConversation(_conversation('a'));
    await refresh.started.future;
    expect(notifications, 0);

    refresh.complete([_message('a-1', 'a')]);
    await reselect;
    expect(notifications, 0, reason: 'Identical refreshed history must not rebuild listeners.');
  });

  test(
      'selecting a conversation preserves theme and nicknames while clearing unread',
      () async {
    final initial = api.enqueue('/api/chat/a/messages');
    final loading = provider.selectConversation(_conversation('a'));
    await initial.started.future;
    initial.complete([_message('a-1', 'a')]);
    await loading;
    provider.conversations = [
      ConversationModel(
        id: 'a',
        name: 'a',
        unreadCount: 3,
        theme: 'ocean',
        nicknames: const {'partner': 'Bạn chat'},
      )
    ];

    final refresh = api.enqueue('/api/chat/a/messages');
    final selecting = provider.selectConversation(_conversation('a'));
    expect(provider.conversations.single.unreadCount, 0);
    expect(provider.conversations.single.theme, 'ocean');
    expect(provider.conversations.single.nicknames, {'partner': 'Bạn chat'});
    await refresh.started.future;
    refresh.complete([_message('a-1', 'a')]);
    await selecting;
  });

  test('a slow previous conversation cannot replace the current conversation',
      () async {
    final a = api.enqueue('/api/chat/a/messages');
    final b = api.enqueue('/api/chat/b/messages');
    final loadingA = provider.selectConversation(_conversation('a'));
    await a.started.future;
    final loadingB = provider.selectConversation(_conversation('b'));
    await b.started.future;

    b.complete([_message('b-1', 'b')]);
    await loadingB;
    a.complete([_message('a-1', 'a')]);
    await loadingA;

    expect(provider.selectedConversationId, 'b');
    expect(_messageIds(provider), ['b-1']);
    expect(provider.isLoadingMessages, isFalse);
  });

  test('rapidly reopening a loading conversation reuses its pending request',
      () async {
    final a = api.enqueue('/api/chat/a/messages');
    final b = api.enqueue('/api/chat/b/messages');
    final firstA = provider.selectConversation(_conversation('a'));
    await a.started.future;
    final loadingB = provider.selectConversation(_conversation('b'));
    await b.started.future;
    final secondA = provider.selectConversation(_conversation('a'));

    a.complete([_message('a-1', 'a')]);
    b.complete([_message('b-1', 'b')]);
    await Future.wait([firstA, loadingB, secondA]);

    expect(api.requests['/api/chat/a/messages'], 1);
    expect(provider.selectedConversationId, 'a');
    expect(_messageIds(provider), ['a-1']);
  });

  test('logout prevents a late message response from restoring old state',
      () async {
    final pending = api.enqueue('/api/chat/a/messages');
    final loading = provider.selectConversation(_conversation('a'));
    await pending.started.future;

    provider.clearCurrentUser();
    pending.complete([_message('private-a', 'a')]);
    await loading;

    expect(provider.currentUser, isNull);
    expect(provider.selectedConversation, isNull);
    expect(provider.selectedConversationId, isNull);
    expect(provider.messages, isEmpty);
    expect(provider.isLoadingMessages, isFalse);
  });

  test('a message received during refresh survives an older HTTP snapshot',
      () async {
    final pending = api.enqueue('/api/chat/a/messages');
    final loading = provider.selectConversation(_conversation('a'));
    await pending.started.future;

    provider.addRealtimeMessage(
        MessageModel.fromJson(_message('live', 'a', second: 2)));
    pending.complete([_message('old', 'a')]);
    await loading;

    expect(_messageIds(provider), ['old', 'live']);
  });

  test(
      'an optimistic message is acknowledged by sender, content, and time window',
      () async {
    final pending = api.enqueue('/api/chat/a/messages');
    final loading = provider.selectConversation(_conversation('a'));
    await pending.started.future;

    provider.addRealtimeMessage(MessageModel.fromJson({
      ..._message('optimistic-1', 'a', second: 10),
      'senderId': 'alice',
      'content': 'Hello',
    }));
    pending.complete([
      {
        ..._message('saved-1', 'a', second: 20),
        'senderId': 'alice',
        'content': 'Hello'
      },
    ]);
    await loading;

    expect(_messageIds(provider), ['saved-1']);
  });

  test('an unmatched optimistic message survives history refresh', () async {
    final pending = api.enqueue('/api/chat/a/messages');
    final loading = provider.selectConversation(_conversation('a'));
    await pending.started.future;

    provider.addRealtimeMessage(MessageModel.fromJson({
      ..._message('optimistic-1', 'a', second: 10),
      'senderId': 'alice',
      'content': 'Unsent yet',
    }));
    pending.complete([_message('other', 'a', second: 20)]);
    await loading;

    expect(_messageIds(provider), ['optimistic-1', 'other']);
  });

  test('cached messages appear synchronously and survive a failed refresh',
      () async {
    final initial = api.enqueue('/api/chat/a/messages');
    final firstLoad = provider.selectConversation(_conversation('a'));
    await initial.started.future;
    initial.complete([_message('cached', 'a')]);
    await firstLoad;
    provider.clearSelectedConversation();

    final refresh = api.enqueue('/api/chat/a/messages');
    final refreshing = provider.selectConversation(_conversation('a'));
    expect(_messageIds(provider), ['cached']);
    expect(provider.isLoadingMessages, isFalse);
    await refresh.started.future;
    refresh.complete([], status: 503);
    await refreshing;

    expect(_messageIds(provider), ['cached']);
    expect(provider.isLoadingMessages, isFalse);
  });

  test('a receipt or reaction received during refresh is not rolled back',
      () async {
    final initial = api.enqueue('/api/chat/a/messages');
    final firstLoad = provider.selectConversation(_conversation('a'));
    await initial.started.future;
    initial.complete([_message('message-1', 'a')]);
    await firstLoad;

    final refresh = api.enqueue('/api/chat/a/messages');
    final refreshing = provider.selectConversation(_conversation('a'));
    await refresh.started.future;
    provider.addRealtimeMessage(provider.messages.single.copyWith(
      isRead: true,
      isDelivered: true,
      reactions: {'alice': 'like'},
    ));
    refresh.complete([_message('message-1', 'a')]);
    await refreshing;

    expect(provider.messages.single.isRead, isTrue);
    expect(provider.messages.single.isDelivered, isTrue);
    expect(provider.messages.single.reactions, {'alice': 'like'});
  });

  test('logout clears memory cache before another account opens the same chat',
      () async {
    final initial = api.enqueue('/api/chat/a/messages');
    final firstLoad = provider.selectConversation(_conversation('a'));
    await initial.started.future;
    initial.complete([_message('alice-private', 'a')]);
    await firstLoad;

    provider.clearCurrentUser();
    provider.currentUser = _user('bob');
    final bob = api.enqueue('/api/chat/a/messages');
    final bobLoad = provider.selectConversation(_conversation('a'));
    expect(provider.messages, isEmpty);
    expect(provider.isLoadingMessages, isTrue);
    await bob.started.future;
    bob.complete([_message('bob-private', 'a')]);
    await bobLoad;

    expect(_messageIds(provider), ['bob-private']);
  });

  test(
      'conversation disk cache and late refreshes stay scoped to their account',
      () async {
    SharedPreferences.setMockInitialValues({
      'cached_conversations_alice': jsonEncode([
        {'id': 'alice-cached', 'name': 'Alice'}
      ]),
      'cached_conversations_bob': jsonEncode([
        {'id': 'bob-cached', 'name': 'Bob'}
      ]),
    });
    final alice = api.enqueue('/api/chat/conversations');
    final aliceLoad = provider.fetchConversations();
    await alice.started.future;
    expect(provider.conversations.single.id, 'alice-cached');

    provider.clearCurrentUser();
    provider.currentUser = _user('bob');
    final bob = api.enqueue('/api/chat/conversations');
    final bobLoad = provider.fetchConversations();
    await bob.started.future;
    expect(provider.conversations.single.id, 'bob-cached');

    bob.complete([
      {'id': 'bob-fresh', 'name': 'Bob'}
    ]);
    await bobLoad;
    alice.complete([
      {'id': 'alice-late', 'name': 'Alice'}
    ]);
    await aliceLoad;

    expect(provider.conversations.single.id, 'bob-fresh');
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getString('cached_conversations_bob'), contains('bob-fresh'));
    expect(prefs.getString('cached_conversations_alice'),
        contains('alice-cached'));
  });

  test('disposing during a request prevents late listener notifications',
      () async {
    final pending = api.enqueue('/api/chat/a/messages');
    final loading = provider.selectConversation(_conversation('a'));
    await pending.started.future;
    provider.dispose();
    disposed = true;

    pending.complete([_message('late', 'a')]);
    await expectLater(loading, completes);
  });
}
