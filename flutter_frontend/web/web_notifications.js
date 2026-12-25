(function () {
  'use strict';
  const backend = 'https://chat-tho-fi-vn-9s8u.onrender.com';
  let registered = false;
  let foregroundListening = false;
  let tokenRegistration = null;
  window.isNotificationSupported = () => window.isSecureContext &&
    'Notification' in window && 'serviceWorker' in navigator && 'PushManager' in window;
  window.isWebPushRegistered = () => registered && Notification.permission === 'granted';
  window.markWebPushRegistered = function (value) {
    registered = value === true;
    if (window.updateNotificationModalState) window.updateNotificationModalState();
  };
  window.getWebDeviceId = function () {
    let id = localStorage.getItem('tho_fi_web_device_id');
    if (!id) {
      id = 'web_' + Math.random().toString(36).slice(2) + '_' + Date.now();
      localStorage.setItem('tho_fi_web_device_id', id);
    }
    return id;
  };
  window.postUserPushApi = async function (path, body) {
    const stored = localStorage.getItem('flutter.authToken') || localStorage.getItem('authToken');
    if (!stored) throw new Error('Bạn cần đăng nhập trước khi bật thông báo.');
    let token;
    try { token = JSON.parse(stored); } catch (_) { token = stored; }
    const local = /^(localhost|127\.0\.0\.1)$/.test(location.hostname);
    const response = await fetch((local ? '' : backend) + '/api/users/' + path, {
      method: 'POST',
      headers: {'Content-Type': 'application/json', Authorization: 'Bearer ' + token},
      body: JSON.stringify(body || {})
    });
    let result;
    try { result = await response.json(); }
    catch (_) { throw new Error('Máy chủ thông báo trả về dữ liệu không hợp lệ.'); }
    if (!response.ok || result.success !== true) {
      throw new Error(result.message || 'Máy chủ chưa đăng ký được thông báo.');
    }
    if (path === 'fcm-token' && body?.fcmToken) {
      localStorage.setItem('flutter.registeredPushToken', JSON.stringify(body.fcmToken));
    }
    return result;
  };
  let firebaseSdkPromise = null;
  function loadExternalScript(src) {
    return new Promise((resolve, reject) => {
      if (document.querySelector('script[src="' + src + '"]')) { resolve(); return; }
      const s = document.createElement('script');
      s.src = src;
      s.async = true;
      s.onload = resolve;
      s.onerror = () => reject(new Error('Không tải được SDK thông báo: ' + src));
      document.head.appendChild(s);
    });
  }
  function ensureFirebaseSdk() {
    if (window.firebase && typeof window.firebase.messaging === 'function') return Promise.resolve();
    if (!firebaseSdkPromise) {
      firebaseSdkPromise = loadExternalScript('https://www.gstatic.com/firebasejs/10.7.1/firebase-app-compat.js')
        .then(() => loadExternalScript('https://www.gstatic.com/firebasejs/10.7.1/firebase-messaging-compat.js'))
        .catch(err => { firebaseSdkPromise = null; throw err; });
    }
    return firebaseSdkPromise;
  }
  async function registerToken(vapidKey, options) {
    if (!window.isNotificationSupported()) return null;
    // A permission prompt must originate directly from an explicit tap on iOS.
    let permission = Notification.permission;
    if (permission !== 'granted' && options && options.requestPermission && permission !== 'denied') {
      permission = await Notification.requestPermission();
    }
    if (permission !== 'granted') return null;
    try {
      await ensureFirebaseSdk();
      if (!window.firebase) throw new Error('Không tải được dịch vụ thông báo. Hãy kiểm tra mạng rồi thử lại.');
      if (!firebase.apps.length) firebase.initializeApp({
        apiKey: 'AIzaSyDk6fayVDs0YbbhwldYxgHcN4nnjnPwmRc',
        authDomain: 'chat-tho-fi.firebaseapp.com', projectId: 'chat-tho-fi',
        storageBucket: 'chat-tho-fi.firebasestorage.app', messagingSenderId: '513501588929',
        appId: '1:513501588929:web:54fd6c5fab227868bfd340'
      });
      const registration = await navigator.serviceWorker.register('/firebase-messaging-sw.js?v=push-6', {
        scope: '/firebase-cloud-messaging-push-scope', updateViaCache: 'none'
      });
      if (!registration.active) await new Promise((resolve, reject) => {
        const worker = registration.installing || registration.waiting;
        if (!worker) { reject(new Error('Chưa khởi tạo được thông báo nền.')); return; }
        const timer = setTimeout(() => { cleanup(); reject(new Error('Thông báo nền khởi tạo quá lâu.')); }, 15000);
        function cleanup() { clearTimeout(timer); worker.removeEventListener('statechange', changed); }
        function changed() {
          if (worker.state === 'activated') { cleanup(); resolve(); }
          if (worker.state === 'redundant') { cleanup(); reject(new Error('Khởi tạo thông báo nền thất bại.')); }
        }
        worker.addEventListener('statechange', changed);
        changed();
      });
      const messaging = firebase.messaging();
      // A cached FCM token can outlive an iOS push subscription. Only an
      // explicit repair tap may replace it; normal startup must preserve it.
      if (options?.renewSubscription) await messaging.deleteToken();
      if (!foregroundListening) {
        messaging.onMessage(payload => {
          const data = payload.data || {};
          if (/^(call_ended|CALL_ENDED)$/.test(data.type || '')) {
            if (data.callId) dispatchIntent({...data,type:'call_ended'});
            return;
          }
          if (data.type === 'chat' && document.visibilityState === 'visible' && document.hasFocus()) return;
          const notice = payload.notification || {};
          registration.showNotification(notice.title || data.title || 'Tin nhắn mới', {
            body: notice.body || data.body || 'Bạn có tin nhắn mới',
            icon: data.avatar || '/icon.png', badge: '/icon.png', data,
            tag: data.conversationId ? 'conv-' + data.conversationId : 'tho-fi-message',
            silent: false, vibrate: [200,100,200], renotify: true
          }).catch(error => console.warn('[Push] Không hiện được thông báo:', error.message));
        });
        foregroundListening = true;
      }
      const token = await messaging.getToken({
        vapidKey: vapidKey || 'BBtraQSvar7RExe_T8aVhoA3TebgLw0S-ucoMcuV-Oef-H7ULkJGWyBctnxfY5tLnawpWQ9Wn8Aihi-wJaLiGu0',
        serviceWorkerRegistration: registration
      });
      const subscription = await registration.pushManager.getSubscription();
      const json = subscription?.toJSON();
      if (!token || !json?.endpoint || !json.keys?.p256dh || !json.keys?.auth) {
        throw new Error('Đăng ký thông báo của thiết bị chưa hoàn tất. Hãy mở PWA từ màn hình chính và bấm bật lại.');
      }
      return token;
    } catch (error) {
      console.warn('[Push] Đăng ký thất bại:', error.message);
      throw error;
    }
  }
  window.registerFCMAndGetToken = function (vapidKey, options) {
    // Serialize token requests so repair never unsubscribes halfway through
    // another getToken call. Startup never silently replaces a subscription.
    if (tokenRegistration) {
      if (options?.renewSubscription || options?.requestPermission) {
        return tokenRegistration.catch(() => {}).then(() => window.registerFCMAndGetToken(vapidKey, options));
      }
      return tokenRegistration;
    }
    tokenRegistration = registerToken(vapidKey, options).finally(() => {tokenRegistration=null;});
    return tokenRegistration;
  };
  let pendingIntent = null;
  function dispatchIntent(data) {
    pendingIntent = data;
    window.dispatchEvent(new CustomEvent('tho-fi-push', {detail:JSON.stringify(data)}));
  }
  window.consumePushIntent = function () {
    const value = pendingIntent;
    pendingIntent = null;
    return value ? JSON.stringify(value) : null;
  };
  if (navigator.serviceWorker?.addEventListener) navigator.serviceWorker.addEventListener('message', event => {
    if (event.data?.type !== 'PUSH_OPEN' && event.data?.type !== 'PUSH_CALL_ENDED') return;
    const data = event.data.data || {};
    dispatchIntent(event.data.type === 'PUSH_CALL_ENDED' ? {...data,type:'call_ended'} : data);
  });
  let refreshing = false, lastRefresh = 0;
  const probeStorage = 'tho_fi_background_push_probe';
  let probeTimer;
  function probeStatus(text) {
    const el=document.getElementById('notif-background-test-status');
    if(el) el.textContent=text;
  }
  window.startBackgroundPushTest = async function () {
    const button=document.getElementById('notif-background-test-btn');
    if(button) button.disabled=true;
    try {
      const result=await window.postUserPushApi('test-push-background',{deviceId:window.getWebDeviceId()});
      localStorage.setItem(probeStorage,JSON.stringify({testId:result.testId,expiresAt:result.expiresAt}));
      probeStatus('Đã hẹn gửi sau 15 giây. Bây giờ hãy khóa màn hình hoặc vuốt đóng app. Mở lại app để xem kết quả nhận nền.');
      clearTimeout(probeTimer);
      probeTimer=setTimeout(window.refreshBackgroundPushTest,17000);
    } catch(error) {probeStatus(error.message);}
    finally {if(button) button.disabled=false;}
  };
  window.refreshBackgroundPushTest = async function () {
    if(document.hidden) return;
    let probe;try{probe=JSON.parse(localStorage.getItem(probeStorage));}catch(_){return;}
    if(!probe?.testId) return;
    if(probe.expiresAt<Date.now()) {localStorage.removeItem(probeStorage);probeStatus('Lượt thử đã hết hạn. Bấm thử lại khi khóa màn hình.');return;}
    try {
      const result=await window.postUserPushApi('test-push-background/status',{testId:probe.testId});
      const descriptions={scheduled:'Đang chờ gửi. Bạn có thể khóa màn hình hoặc đóng app ngay.',
        sending:'Máy chủ đang gửi thông báo thử.',accepted:'Firebase đã nhận lệnh gửi, nhưng chưa có xác nhận từ bộ nhận nền của thiết bị. Chưa thể kết luận thông báo đã đến.',
        send_failed:'Máy chủ chưa gửi được thông báo tới đăng ký của thiết bị. Hãy làm mới đăng ký rồi thử lại.',
        worker_received:result.notificationRequested ? 'Bộ nhận nền trên thiết bị đã nhận push và yêu cầu hệ điều hành hiển thị. Nếu không thấy banner/rung, kiểm tra Thông báo, Âm thanh & Cảm ứng và chế độ Tập trung trên iPhone.' : 'Bộ nhận nền đã nhận push nhưng hệ điều hành từ chối yêu cầu hiển thị. Kiểm tra quyền thông báo của FlashChat.'};
      probeStatus(descriptions[result.phase] || 'Đang kiểm tra thông báo nền.');
      clearTimeout(probeTimer);
      if(['scheduled','sending','accepted'].includes(result.phase)) probeTimer=setTimeout(window.refreshBackgroundPushTest,5000);
    }catch(error){probeStatus(error.message);}
  };
  window.refreshPushRegistration = async function () {
    if (refreshing || Date.now()-lastRefresh < 60000 || !window.isNotificationSupported() || Notification.permission !== 'granted') return;
    if (!localStorage.getItem('flutter.authToken') && !localStorage.getItem('authToken')) return;
    refreshing = true; lastRefresh = Date.now();
    try {
      const token = await window.registerFCMAndGetToken();
      if (token) {
        await window.postUserPushApi('fcm-token',{fcmToken:token,platform:'web',deviceId:window.getWebDeviceId()});
        window.markWebPushRegistered(true);
      }
    } catch (error) { window.markWebPushRegistered(false); console.warn('[Push] Không cập nhật được đăng ký:',error.message); }
    finally {refreshing=false;}
  };
  if (window.addEventListener) window.addEventListener('online',window.refreshPushRegistration);
  if (window.addEventListener) window.addEventListener('load',window.refreshPushRegistration);
  if (window.addEventListener) window.addEventListener('load',window.refreshBackgroundPushTest);
  if (document.addEventListener) document.addEventListener('visibilitychange', () => {
    if (!document.hidden) {window.refreshPushRegistration();window.refreshBackgroundPushTest();}
    else clearTimeout(probeTimer);
  });
})();
