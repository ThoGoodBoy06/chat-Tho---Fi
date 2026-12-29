const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');
const html = fs.readFileSync('flutter_frontend/web/index.html', 'utf8');
const extract = id => html.match(new RegExp('<script id="' + id + '">([\\s\\S]*?)</script>'))[1].replaceAll('__APP_BUILD_VERSION__', '1111111111111111');

function harness(opts = {}) {
  const events = {}, deleted = [], banners = [], scripts = [], links = [], reloads = [];
  let offline = false, swUpdateCalls = 0, cacheOpenError = false;
  const keys = opts.keys || [
    {url: 'https://app.test/'},
    {url: 'https://app.test/index.html'},
    {url: 'https://app.test/flutter_bootstrap.js'},
    {url: 'https://app.test/main.dart.js'},
    {url: 'https://app.test/assets/avatar.png'},
  ];
  const cacheNames = opts.cacheNames || ['chat-thofi-assets-old', 'chat-thofi-avatars-v1', 'private-chat-cache'];
  const cache = {
    keys: async () => keys,
    delete: async r => { deleted.push(r.url); return true; },
  };
  const navigatorObj = {
    onLine: true,
    vendor: opts.vendor ?? 'Google Inc.',
    userAgent: opts.userAgent ?? 'Chrome/130.0',
    ...(opts.withServiceWorker === false ? {} : {
      serviceWorker: {
        controller: opts.swController ?? null,
        getRegistration: async () => ({
          update: async () => { swUpdateCalls++; },
        }),
      },
    }),
  };
  const sandbox = {
    URL, AbortController, console, Date, Promise,
    setTimeout: () => 1,
    clearTimeout: () => {},
    setInterval: () => {},
    ImageDecoder: opts.hasChromiumCanvasKit ? function () {} : undefined,
    Intl: opts.hasChromiumCanvasKit ? {v8BreakIterator: function () {}, Segmenter: function () {}} : {},
    location: {href: 'https://app.test/', replace: url => reloads.push(url)},
    navigator: navigatorObj,
    document: {
      hidden: false,
      getElementById: id => banners.find(b => b.id === id),
      createElement: tag => ({tagName: String(tag || '').toUpperCase(), style: {}}),
      head: {
        appendChild: el => {
          if (el.rel === 'preload') links.push(el);
          if (el.src) {
            scripts.push(el.src);
            if (opts.onScriptLoad) opts.onScriptLoad(el.src, sandbox);
            if (el.onload) el.onload();
          }
        },
      },
      body: {
        appendChild: el => {
          if (el.src) { scripts.push(el.src); if (el.onload) el.onload(); }
          else banners.push(el);
        },
      },
      addEventListener: (name, fn) => events[name] = fn,
    },
    caches: {
      keys: async () => cacheNames,
      open: async () => {
        if (cacheOpenError) throw Error('Cache unavailable');
        return cache;
      },
    },
    fetch: async () => {
      if (offline) throw Error('Offline');
      return {ok: true, json: async () => ({version: opts.releaseVersion || '2222222222222222'})};
    },
  };
  sandbox.window = sandbox;
  sandbox.addEventListener = (name, fn) => events[name] = fn;
  return {
    sandbox, events, deleted, banners, scripts, links, reloads,
    getSwUpdateCalls: () => swUpdateCalls,
    setOffline: v => offline = v !== false,
    setCacheOpenError: v => cacheOpenError = !!v,
  };
}

(async () => {
  // Static HTML invariants (preload race removal, standalone CSS, shell=4, --app-bg, dark mode key).
  assert.equal(/<link[^>]+rel=["']preload["'][^>]+flutter_bootstrap\.js/i.test(html), false, 'index.html must not statically preload flutter_bootstrap.js');
  assert(html.includes("workerUrl.searchParams.set('shell', '4')"), 'SW registration must be bumped to shell=4');
  assert(html.includes('height: 100vh !important;'), 'standalone CSS must enforce height: 100vh !important');
  assert(html.includes('bottom: auto !important;'), 'standalone CSS must enforce bottom: auto !important');
  assert(html.includes('background-color: var(--app-bg, #FFFFFF);'), 'html/body must use --app-bg CSS variable');
  assert(html.includes("setProperty('--app-bg', color)"), 'syncAppThemeColor must set --app-bg');
  assert(html.includes("flutter-view,"), 'flutter-view must be styled alongside flt-glass-pane');

  // 1. Update banner + scoped code refresh (preserving avatars/private assets).
  const h = harness();
  vm.runInNewContext(extract('app-update-manager'), h.sandbox);
  await h.events.pageshow();
  assert.equal(h.banners.length, 1);
  await h.banners[0].onclick();
  assert.equal(h.reloads.length, 1);
  assert(h.reloads[0].includes('2222222222222222'));
  assert.deepEqual(h.deleted, [
    'https://app.test/',
    'https://app.test/index.html',
    'https://app.test/flutter_bootstrap.js',
    'https://app.test/main.dart.js',
  ]);

  // 2. Offline click retry keeps banner enabled and preserves caches.
  const o = harness();
  vm.runInNewContext(extract('app-update-manager'), o.sandbox);
  await o.events.pageshow();
  o.setOffline(true);
  await o.banners[0].onclick();
  assert.equal(o.deleted.length, 0);
  assert.equal(o.reloads.length, 0);
  assert.equal(o.banners[0].disabled, false);

  // 3. Auto-update with loop guard; failed applyUpdate must NOT permanently set app_auto_updated_to.
  const retry = harness();
  const retryStore = new Map();
  retry.sandbox.sessionStorage = {getItem: k => retryStore.get(k) ?? null, setItem: (k, v) => retryStore.set(k, v)};
  retry.setCacheOpenError(true);
  vm.runInNewContext(extract('app-update-manager'), retry.sandbox);
  await retry.events.pageshow();
  assert.equal(retry.reloads.length, 0);
  assert.equal(retryStore.get('app_auto_updated_to'), undefined, 'failed applyUpdate must not set sessionStorage guard');
  assert.equal(retry.banners[0].disabled, false, 'banner must re-enable after failed auto-update');
  retry.setCacheOpenError(false);
  await retry.events.online();
  assert.equal(retry.reloads.length, 1);
  assert(retry.reloads[0].includes('app_update=2222222222222222'));
  assert.equal(retryStore.get('app_auto_updated_to'), '2222222222222222');

  // 4. Slow-network app-code-loader purges '/' and '/index.html' too and appends &fresh= when stale entries deleted.
  const slow = harness({releaseVersion: '1111111111111111'});
  slow.sandbox.setTimeout = setTimeout;
  slow.sandbox.clearTimeout = clearTimeout;
  slow.sandbox.fetch = (_, options) => new Promise((resolve, reject) => {
    const timer = setTimeout(() => resolve({ok: true, json: async () => ({version: '1111111111111111'})}), 1100);
    options.signal.addEventListener('abort', () => { clearTimeout(timer); reject(Error('aborted')); });
  });
  await vm.runInNewContext(extract('app-code-loader'), slow.sandbox);
  assert(slow.deleted.includes('https://app.test/'), 'corePaths must purge /');
  assert(slow.deleted.includes('https://app.test/index.html'), 'corePaths must purge /index.html');
  assert(slow.deleted.includes('https://app.test/flutter_bootstrap.js'), 'corePaths must purge /flutter_bootstrap.js');
  assert(slow.deleted.includes('https://app.test/main.dart.js'), 'corePaths must purge /main.dart.js');
  assert.equal(slow.deleted.includes('https://app.test/assets/avatar.png'), false, 'must keep non-core assets');
  const bootSrc = slow.scripts.find(s => s.startsWith('/flutter_bootstrap.js'));
  assert(bootSrc && bootSrc.includes('&fresh='), 'must append &fresh= after deleting stale cache entries');

  // 5. Clean startup with no stale caches does NOT append &fresh=.
  const clean = harness({cacheNames: ['chat-thofi-assets-1111111111111111'], releaseVersion: '1111111111111111'});
  await vm.runInNewContext(extract('app-code-loader'), clean.sandbox);
  const cleanBootSrc = clean.scripts.find(s => s.startsWith('/flutter_bootstrap.js'));
  assert.equal(cleanBootSrc, '/flutter_bootstrap.js?v=1111111111111111');

  // 6. Self-healing verification reloads once (loop-guarded) if a stale SW returned an outdated flutter_bootstrap.js.
  const healStore = new Map();
  const staleHeal = harness({
    cacheNames: ['chat-thofi-assets-1111111111111111'],
    releaseVersion: '1111111111111111',
    onScriptLoad: (src, sb) => {
      if (src.startsWith('/flutter_bootstrap.js')) {
        sb._flutter = {buildConfig: {builds: [{mainJsPath: 'main.dart.js?v=0000000000000000'}]}};
      }
    },
  });
  staleHeal.sandbox.sessionStorage = {getItem: k => healStore.get(k) ?? null, setItem: (k, v) => healStore.set(k, v)};
  await vm.runInNewContext(extract('app-code-loader'), staleHeal.sandbox);
  assert.equal(staleHeal.reloads.length, 1, 'stale bootstrap must trigger one self-heal reload');
  assert.equal(staleHeal.getSwUpdateCalls(), 1, 'self-heal must call registration.update()');
  assert.equal(healStore.get('app_bootstrap_healed_to'), '1111111111111111');
  assert(staleHeal.deleted.includes('https://app.test/flutter_bootstrap.js'), 'self-heal must purge cached bootstrap');

  // Second load with loop guard already set must NOT reload again.
  const staleHealRepeat = harness({
    cacheNames: ['chat-thofi-assets-1111111111111111'],
    releaseVersion: '1111111111111111',
    onScriptLoad: (src, sb) => {
      if (src.startsWith('/flutter_bootstrap.js')) {
        sb._flutter = {buildConfig: {builds: [{mainJsPath: 'main.dart.js?v=0000000000000000'}]}};
      }
    },
  });
  staleHealRepeat.sandbox.sessionStorage = {getItem: k => healStore.get(k) ?? null, setItem: (k, v) => healStore.set(k, v)};
  await vm.runInNewContext(extract('app-code-loader'), staleHealRepeat.sandbox);
  assert.equal(staleHealRepeat.reloads.length, 0, 'self-heal must be loop-guarded via sessionStorage');

  // 7. WebKit skips canvaskit.wasm preload (avoids 7.3 MB double download), while Chromium keeps crossorigin="anonymous".
  const webkitCold = harness({
    cacheNames: [],
    vendor: 'Apple Computer, Inc.',
    userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15',
  });
  await vm.runInNewContext(extract('app-code-loader'), webkitCold.sandbox);
  assert.equal(webkitCold.links.some(l => l.href && l.href.includes('canvaskit.wasm')), false, 'WebKit must not preload canvaskit.wasm');
  assert.equal(webkitCold.links.some(l => l.href === '/main.dart.js?v=1111111111111111'), true, 'WebKit still preloads main.dart.js when no SW controller');

  const chromiumCold = harness({
    cacheNames: [],
    vendor: 'Google Inc.',
    userAgent: 'Mozilla/5.0 Chrome/130.0',
    hasChromiumCanvasKit: true,
  });
  await vm.runInNewContext(extract('app-code-loader'), chromiumCold.sandbox);
  const ckPreload = chromiumCold.links.find(l => l.href && l.href.includes('canvaskit.wasm'));
  assert(ckPreload, 'Chromium should preload canvaskit.wasm');
  assert.equal(ckPreload.href, '/canvaskit/chromium/canvaskit.wasm');
  assert.equal(ckPreload.crossOrigin, 'anonymous');

  console.log('Passed: static HTML invariants, update banner, auto-update retry guard, corePaths + &fresh= cleanup, self-healing bootstrap loop guard, WebKit/Chromium canvaskit preload.');
})().catch(e => { console.error(e); process.exitCode = 1; });
