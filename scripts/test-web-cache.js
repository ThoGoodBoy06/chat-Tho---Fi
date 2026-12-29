const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const workerSource = fs.readFileSync(path.join(__dirname, '../flutter_frontend/web/app_service_worker.js'), 'utf8');

function harness(version = 'release-a', stores = new Map(), options = {}) {
  const handlers = {}, calls = [], pendingTasks = [];
  let offline = false, status = 200, customFetch = options.fetch || null;
  const toUrl = request => new URL(typeof request === 'string' ? request : request.url, 'https://app.test');
  const key = request => toUrl(request).href;
  const stripSearch = request => {
    const u = toUrl(request);
    return u.origin + u.pathname;
  };
  const caches = {
    keys: async () => [...stores.keys()],
    delete: async name => stores.delete(name),
    open: async name => {
      if (!stores.has(name)) stores.set(name, new Map());
      const entries = stores.get(name);
      return {
        match: async (request, matchOpts = {}) => {
          const exact = entries.get(key(request));
          if (exact) return exact.clone();
          if (matchOpts && matchOpts.ignoreSearch) {
            const target = stripSearch(request);
            for (const [entryKey, value] of entries.entries()) {
              if (stripSearch(entryKey) === target) return value.clone();
            }
          }
          return undefined;
        },
        put: async (request, response) => entries.set(key(request), response.clone()),
        keys: async () => [...entries.keys()].map(url => ({url})),
        delete: async request => entries.delete(key(request)),
      };
    },
  };
  vm.runInNewContext(workerSource.replaceAll('__APP_BUILD_VERSION__', version), {
    self: {location: {origin: 'https://app.test', href: 'https://app.test/app_service_worker.js?shell=4'}, clients: {claim: async () => {}}, skipWaiting: async () => {}, addEventListener: (name, handler) => handlers[name] = handler},
    caches, URL, Response, setTimeout, clearTimeout, AbortController, AbortSignal,
    fetch: async (request, fetchInit) => {
      calls.push({url: key(request), signal: fetchInit?.signal || null});
      if (customFetch) return customFetch(request, fetchInit);
      if (offline) throw Error('offline');
      return new Response(key(request).endsWith('/offline-assets.json') ? JSON.stringify(['/canvaskit/canvaskit.wasm', '/assets/FontManifest.json', '/assets/assets/fonts/Inter-Regular.ttf']) : 'asset ' + version, {status});
    },
  });
  return {
    calls, stores,
    offline: value => offline = value,
    status: value => status = value,
    setFetch: fn => customFetch = fn,
    flush: async () => { while (pendingTasks.length) { const batch = pendingTasks.splice(0); await Promise.allSettled(batch); } },
    lifecycle: async name => { let pending; handlers[name]({waitUntil: p => pending = p}); await pending; },
    request: async (url, {mode = 'cors', range = false, method = 'GET'} = {}) => {
      let response;
      const request = {url: new URL(url, 'https://app.test').href, method, mode, headers: new Headers(range ? {range: 'bytes=0-10'} : {})};
      handlers.fetch({request, waitUntil: p => pendingTasks.push(p), respondWith: result => response = result});
      return response;
    },
  };
}

test('warm assets are reused without repeat background downloads and mismatched versions bypass stale cache', async () => {
  const app = harness('release-a');
  for (const asset of ['/main.dart.js?v=release-a', '/canvaskit/canvaskit.wasm', '/assets/assets/fonts/NotoColorEmoji.ttf']) {
    assert.equal((await app.request(asset)).status, 200);
    assert.equal((await app.request(asset)).status, 200);
  }
  assert.equal(app.calls.length, 3);
  // Requesting a different release version bypasses old cache so browser fetches fresh bundle.
  assert.equal(await app.request('/main.dart.js?v=release-b'), undefined);
  assert.equal(app.calls.length, 3);
});

test('private traffic, external resources and media ranges bypass app cache', async () => {
  const app = harness();
  for (const url of ['/api/chat/a/messages', '/uploads/private.png', '/socket.io/', 'https://cdn.test/image.png', '/firebase-messaging-sw.js']) {
    assert.equal(await app.request(url), undefined);
  }
  assert.equal(await app.request('/assets/movie.mp4', {range: true}), undefined);
  assert.equal(await app.request('/assets/file.png', {method: 'POST'}), undefined);
  assert.equal(app.calls.length, 0);
});

test('app shell falls back offline but navigation revalidates online', async () => {
  const app = harness();
  await app.lifecycle('install');
  app.offline(true);
  assert.equal(await (await app.request('/', {mode: 'navigate'})).text(), 'asset release-a');
  app.offline(false);
  const count = app.calls.length;
  await app.request('/', {mode: 'navigate'});
  assert.equal(app.calls.length, count + 1);
});

test('new releases replace only owned old caches and never reuse old assets', async () => {
  const stores = new Map([['unrelated-cache', new Map()]]);
  const old = harness('old', stores);
  await old.request('/canvaskit/canvaskit.wasm');
  const next = harness('new', stores);
  await next.lifecycle('install');
  await next.lifecycle('activate');
  assert.equal(stores.has('chat-thofi-assets-old'), false);
  assert.equal(stores.has('unrelated-cache'), true);
  assert.equal(await (await next.request('/canvaskit/canvaskit.wasm')).text(), 'asset new');
});

test('failed asset responses do not poison the cache', async () => {
  const app = harness('release-a');
  app.status(503);
  assert.equal((await app.request('/main.dart.js?v=release-a')).status, 503);
  app.status(200);
  assert.equal((await app.request('/main.dart.js?v=release-a')).status, 200);
  assert.equal(app.calls.length, 2);
});

test('first installation caches startup scripts, fonts and engine for offline launch', async () => {
  const app = harness();
  await app.lifecycle('install');
  app.offline(true);
  for (const url of ['/flutter_bootstrap.js?v=release-a', '/main.dart.js?v=release-a', '/app_fonts.css', '/canvaskit/canvaskit.wasm', '/assets/FontManifest.json', '/assets/assets/fonts/Inter-Regular.ttf']) {
    assert.equal(await (await app.request(url)).text(), 'asset release-a');
  }
});

test('incomplete offline install fails and leaves the working version intact', async () => {
  const stores = new Map();
  const old = harness('old', stores);
  await old.lifecycle('install');
  const next = harness('new', stores);
  next.offline(true);
  await assert.rejects(next.lifecycle('install'));
  assert.equal(stores.has('chat-thofi-assets-old'), true);
});

test('versioned avatar ?v= exact cache hit returns immediately without background revalidation', async () => {
  const app = harness('release-a');
  app.setFetch(async req => new Response('img:' + new URL(req.url).searchParams.get('v'), {status: 200}));
  const first = await app.request('/api/users/u1/avatar?v=100');
  assert.equal(await first.text(), 'img:100');
  assert.equal(app.calls.length, 1);
  assert.ok(app.calls[0].signal, 'avatar fetch should pass bounded timeout AbortSignal');

  const second = await app.request('/api/users/u1/avatar?v=100');
  await app.flush();
  assert.equal(await second.text(), 'img:100');
  assert.equal(app.calls.length, 1);

  const renderUrl = 'https://chat-tho-fi-vn-9s8u.onrender.com/api/users/u2/cover?v=555';
  assert.equal(await (await app.request(renderUrl)).text(), 'img:555');
  assert.equal(await (await app.request(renderUrl)).text(), 'img:555');
  await app.flush();
  assert.equal(app.calls.length, 2);
});

test('versioned avatar ?v= change falls back to prior cached pathname and evicts old ?v= after revalidation', async () => {
  const app = harness('release-a');
  app.setFetch(async req => new Response('img:' + new URL(req.url).searchParams.get('v'), {status: 200}));

  const initial = await app.request('https://chat-tho-fi-vn-9s8u.onrender.com/api/users/u1/avatar?v=100');
  assert.equal(await initial.text(), 'img:100');
  assert.equal(app.calls.length, 1);

  // ?v= bumped (e.g. updatedAt changed on non-avatar edit): serve prior cached avatar immediately.
  const upgraded = await app.request('https://chat-tho-fi-vn-9s8u.onrender.com/api/users/u1/avatar?v=200');
  assert.equal(await upgraded.text(), 'img:100');
  await app.flush();
  assert.equal(app.calls.length, 2);

  // Old ?v=100 entry must be evicted once ?v=200 succeeds; ?v=200 is now an immutable hit.
  const avatarEntries = [...app.stores.get('chat-thofi-avatars-v1').keys()];
  assert.deepEqual(avatarEntries, ['https://chat-tho-fi-vn-9s8u.onrender.com/api/users/u1/avatar?v=200']);

  const warm = await app.request('https://chat-tho-fi-vn-9s8u.onrender.com/api/users/u1/avatar?v=200');
  await app.flush();
  assert.equal(await warm.text(), 'img:200');
  assert.equal(app.calls.length, 2);
});

test('unversioned avatar still revalidates in background and failed/aborted fetch does not poison cache', async () => {
  const app = harness('release-a');
  let counter = 0;
  app.setFetch(async () => new Response('unversioned-' + (++counter), {status: 200}));

  assert.equal(await (await app.request('/api/users/u3/avatar')).text(), 'unversioned-1');
  assert.equal(await (await app.request('/api/users/u3/avatar')).text(), 'unversioned-1');
  await app.flush();
  assert.equal(app.calls.length, 2);
  assert.equal(await (await app.request('/api/users/u3/avatar')).text(), 'unversioned-2');

  // Timeout/abort on uncached avatar returns error response instead of throwing.
  app.setFetch(async (_req, init) => {
    assert.ok(init && init.signal, 'expected AbortSignal on avatar fetch');
    const err = new Error('The operation was aborted');
    err.name = 'TimeoutError';
    throw err;
  });
  const timedOut = await app.request('/api/users/u4/avatar?v=1');
  assert.equal(timedOut.type, 'error');
});
