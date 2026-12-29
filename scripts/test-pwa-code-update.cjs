const fs = require('node:fs');
const http = require('node:http');
const assert = require('node:assert/strict');
const path = require('node:path');

function loadPlaywright() {
  for (const candidate of ['playwright', 'playwright-core', process.env.PLAYWRIGHT_PACKAGE].filter(Boolean)) {
    try { return require(candidate); } catch (_) {}
  }
  const browsersDir = process.env.PLAYWRIGHT_BROWSERS_PATH || '/opt/ms-playwright';
  const linksDir = path.join(browsersDir, '.links');
  if (fs.existsSync(linksDir)) {
    for (const entry of fs.readdirSync(linksDir)) {
      const target = fs.readFileSync(path.join(linksDir, entry), 'utf8').trim();
      if (target && fs.existsSync(target)) {
        try { return require(target); } catch (_) {}
      }
    }
  }
  throw new Error('Could not resolve playwright or playwright-core package.');
}

const {chromium, webkit} = loadPlaywright();
const root = path.resolve(__dirname, '..');
const OLD_VERSION = 'a22b5dd4d0551b81';
const NEW_VERSION = 'ef1ab7c81468ed35';

const rawIndexHtml = fs.readFileSync(path.join(root, 'flutter_frontend/web/index.html'), 'utf8');
const realHeadMatch = rawIndexHtml.match(/<head>([\s\S]*?)<\/head>/i);
assert(realHeadMatch, 'Expected <head>...</head> in flutter_frontend/web/index.html');
const realHeadHtml = realHeadMatch[1]
  .replaceAll('__APP_BUILD_VERSION__', NEW_VERSION)
  // Avoid external network requests in local offline/isolated tests.
  .replace(/<link[^>]+rel=["'](?:preconnect|dns-prefetch)["'][^>]*>\s*/gi, '');

// Faithful 5c15411 SW behavior: caches core files by pathname with NO ?v= bypass.
function buildLegacySw(cacheName, tag) {
  return `
    const CACHE_NAME = ${JSON.stringify(cacheName)};
    const PATHS = ['/', '/index.html', '/web_notifications.js', '/webrtc_audio_helper.js', '/flutter_bootstrap.js', '/main.dart.js'];
    self.addEventListener('install', e => e.waitUntil((async () => {
      const c = await caches.open(CACHE_NAME);
      await c.put('/', new Response('<!doctype html><body>old root</body>', {headers: {'Content-Type': 'text/html'}}));
      await c.put('/index.html', new Response('<!doctype html><body>old index</body>', {headers: {'Content-Type': 'text/html'}}));
      await c.put('/web_notifications.js', new Response('window.loadedNotifications=${JSON.stringify(tag)};', {headers: {'Content-Type': 'text/javascript'}}));
      await c.put('/webrtc_audio_helper.js', new Response('window.loadedHelper=${JSON.stringify(tag)};', {headers: {'Content-Type': 'text/javascript'}}));
      await c.put('/flutter_bootstrap.js', new Response(
        'window._flutter={buildConfig:{builds:[{mainJsPath:"main.dart.js?v=' + ${JSON.stringify(OLD_VERSION)} + '"}]}};window.loadedBootstrap=${JSON.stringify(tag)};',
        {headers: {'Content-Type': 'text/javascript'}}
      ));
      await c.put('/main.dart.js', new Response('window.loadedMain=${JSON.stringify(tag)};', {headers: {'Content-Type': 'text/javascript'}}));
      await c.put('/assets/font.woff', new Response('cached font'));
      const privateCache = await caches.open('private-data');
      await privateCache.put('/keep', new Response('keep'));
      await self.skipWaiting();
    })()));
    self.addEventListener('activate', e => e.waitUntil(self.clients.claim()));
    self.addEventListener('fetch', e => {
      const url = new URL(e.request.url);
      if (url.origin !== self.location.origin) return;
      if (e.request.mode === 'navigate' && (url.pathname === '/' || url.pathname === '/index.html')) {
        e.respondWith((async () => {
          const c = await caches.open(CACHE_NAME);
          try {
            const res = await fetch(e.request, {cache: 'no-cache'});
            if (res.ok) await c.put('/index.html', res.clone());
            return res;
          } catch (_) {
            return (await c.match('/index.html')) || Response.error();
          }
        })());
        return;
      }
      if (PATHS.includes(url.pathname)) {
        e.respondWith(caches.open(CACHE_NAME).then(async c => (await c.match(url.pathname)) || (await c.match(e.request, {ignoreSearch: true})) || fetch(e.request)));
      }
    });
  `;
}

function getSelectedEngines() {
  if (process.env.TEST_ENGINES) {
    return process.env.TEST_ENGINES.split(',').map(s => s.trim()).filter(Boolean);
  }
  if (process.env.TEST_WEBKIT) return ['webkit'];
  return ['chromium'];
}

async function launchEngine(name) {
  const launchOpts = {headless: true};
  if (name === 'chromium' && process.env.PLAYWRIGHT_EXECUTABLE_PATH) {
    launchOpts.executablePath = process.env.PLAYWRIGHT_EXECUTABLE_PATH;
  }
  if (name === 'webkit') return webkit.launch(launchOpts);
  if (name === 'chromium') return chromium.launch(launchOpts);
  throw new Error('Unknown engine: ' + name);
}

async function runSuite(engineName) {
  let releaseAvailable = true;
  let requestedUrls = [];
  let wasmRequests = [];

  const server = http.createServer((req, res) => {
    const u = new URL(req.url, 'http://127.0.0.1');
    requestedUrls.push(u.pathname + u.search);
    res.setHeader('Cache-Control', 'no-store');

    if (u.pathname === '/sw-5c15411.js') {
      res.setHeader('Content-Type', 'text/javascript');
      return res.end(buildLegacySw('chat-thofi-assets-' + OLD_VERSION, 'old-5c15411'));
    }
    if (u.pathname === '/flutter_service_worker.js') {
      res.setHeader('Content-Type', 'text/javascript');
      return res.end(buildLegacySw('flutter-app-cache', 'old-fsw'));
    }
    if (u.pathname === '/release.json') {
      if (!releaseAvailable) { res.statusCode = 503; return res.end(); }
      res.setHeader('Content-Type', 'application/json');
      return res.end(JSON.stringify({version: NEW_VERSION}));
    }
    if (u.pathname === '/flutter_bootstrap.js') {
      res.setHeader('Content-Type', 'text/javascript');
      const fetchWasm = u.searchParams.has('fetchWasm') || req.headers.referer?.includes('wasmcheck=1');
      const wasmSnippet = fetchWasm
        ? `const hasCk=navigator.vendor==='Google Inc.'&&typeof ImageDecoder!=='undefined'&&typeof Intl.v8BreakIterator!=='undefined'&&typeof Intl.Segmenter!=='undefined';fetch('/canvaskit/'+(hasCk?'chromium/':'')+'canvaskit.wasm').then(()=>window._wasmDone=true);`
        : '';
      return res.end(
        `window._flutter={buildConfig:{builds:[{compileTarget:"dart2js",renderer:"canvaskit",mainJsPath:"main.dart.js?v=${NEW_VERSION}"}]}};window.loadedBootstrap="new";${wasmSnippet}`
      );
    }
    if (u.pathname === '/web_notifications.js') {
      res.setHeader('Content-Type', 'text/javascript');
      return res.end('window.loadedNotifications="new";');
    }
    if (u.pathname === '/webrtc_audio_helper.js') {
      res.setHeader('Content-Type', 'text/javascript');
      return res.end('window.loadedHelper="new";');
    }
    if (u.pathname === '/main.dart.js' || u.pathname === '/flash_search.js') {
      res.setHeader('Content-Type', 'text/javascript');
      return res.end('');
    }
    if (u.pathname.endsWith('canvaskit.wasm')) {
      wasmRequests.push(u.pathname);
      res.setHeader('Content-Type', 'application/wasm');
      res.setHeader('Cache-Control', 'public, max-age=31536000, immutable');
      return res.end(Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]));
    }
    if (u.pathname.endsWith('.webp') || u.pathname.endsWith('.png')) {
      res.setHeader('Content-Type', 'image/png');
      return res.end(Buffer.alloc(0));
    }
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    if (u.searchParams.has('setup')) {
      return res.end('<!doctype html><html><head><title>setup</title></head><body>setup</body></html>');
    }
    return res.end(`<!doctype html><html lang="vi"><head>${realHeadHtml}</head><body><div id="loading-screen"></div></body></html>`);
  });

  let browser;
  try {
    await new Promise(r => server.listen(0, '127.0.0.1', r));
    const baseUrl = 'http://127.0.0.1:' + server.address().port;
    browser = await launchEngine(engineName);

    // 1. Online upgrade + offline fallback from real 5c15411 SW using real index.html <head>.
    for (const online of [true, false]) {
      requestedUrls = [];
      releaseAvailable = online;
      const context = await browser.newContext({viewport: {width: 390, height: 844}});
      const page = await context.newPage();
      await page.goto(baseUrl + '/?setup=1');
      await page.evaluate(async () => {
        await navigator.serviceWorker.register('/sw-5c15411.js');
        await navigator.serviceWorker.ready;
      });
      await page.waitForFunction(() => !!navigator.serviceWorker.controller);
      if (!online) await page.route('**/release.json*', route => route.abort());
      await page.goto(baseUrl + '/');
      await page.waitForFunction(() => window.loadedHelper && window.loadedBootstrap && window.loadedNotifications);
      const result = await page.evaluate(async oldVer => {
        const oldCache = await caches.open('chat-thofi-assets-' + oldVer);
        const privateCache = await caches.open('private-data');
        return {
          notifications: window.loadedNotifications,
          helper: window.loadedHelper,
          bootstrap: window.loadedBootstrap,
          mainJsPath: window._flutter?.buildConfig?.builds?.[0]?.mainJsPath || null,
          rootCached: !!(await oldCache.match('/')),
          mainCached: !!(await oldCache.match('/main.dart.js')),
          font: !!(await oldCache.match('/assets/font.woff')),
          privateData: !!(await privateCache.match('/keep')),
        };
      }, OLD_VERSION);

      assert.equal(result.notifications, online ? 'new' : 'old-5c15411');
      assert.equal(result.helper, online ? 'new' : 'old-5c15411');
      assert.equal(result.bootstrap, online ? 'new' : 'old-5c15411');
      assert.equal(result.mainJsPath, 'main.dart.js?v=' + (online ? NEW_VERSION : OLD_VERSION));
      if (online) {
        assert.equal(result.rootCached, false, 'cleanStaleCachesIfNeeded must purge stale /');
        assert.equal(result.mainCached, false, 'cleanStaleCachesIfNeeded must purge stale /main.dart.js');
        assert(
          requestedUrls.some(u => u.startsWith('/flutter_bootstrap.js?v=' + NEW_VERSION + '&fresh=')),
          'expected &fresh= cache-buster on flutter_bootstrap.js after stale cache purge'
        );
      }
      assert(result.font && result.privateData, 'must retain non-core font and private caches');
      console.log(`[${engineName}] 5c15411 -> new (${online ? 'online upgrade' : 'offline fallback'}):`, JSON.stringify(result));
      await context.close();
    }

    // 2. Legacy flutter_service_worker.js (flutter-app-cache) online upgrade using real index.html <head>.
    {
      releaseAvailable = true;
      const context = await browser.newContext({viewport: {width: 390, height: 844}});
      const page = await context.newPage();
      await page.goto(baseUrl + '/?setup=1');
      await page.evaluate(async () => {
        await navigator.serviceWorker.register('/flutter_service_worker.js');
        await navigator.serviceWorker.ready;
      });
      await page.waitForFunction(() => !!navigator.serviceWorker.controller);
      await page.goto(baseUrl + '/');
      await page.waitForFunction(() => window.loadedBootstrap === 'new');
      const mainJsPath = await page.evaluate(() => window._flutter?.buildConfig?.builds?.[0]?.mainJsPath);
      assert.equal(mainJsPath, 'main.dart.js?v=' + NEW_VERSION);
      console.log(`[${engineName}] flutter_service_worker.js -> new: ok (${mainJsPath})`);
      await context.close();
    }

    // 3. iOS standalone PWA bottom-gap CSS override + dark-mode --app-bg.
    {
      releaseAvailable = true;
      const context = await browser.newContext({viewport: {width: 390, height: 844}});
      const page = await context.newPage();
      await page.goto(baseUrl + '/?setup=1');
      await page.evaluate(() => localStorage.setItem('flutter.is_dark_mode', 'true'));
      await page.goto(baseUrl + '/');
      await page.waitForFunction(() => window.loadedBootstrap === 'new');
      const cssCheck = await page.evaluate(() => {
        // Simulate iOS standalone WebClip + Flutter 3.50 FullPageEmbeddingStrategy inline styles on body.
        document.documentElement.classList.add('pwa-standalone');
        document.body.style.cssText = 'position: fixed; inset: 0px; height: 600px; overflow: hidden; padding: 0px; margin: 0px; user-select: none; touch-action: none;';
        const htmlStyle = getComputedStyle(document.documentElement);
        const bodyStyle = getComputedStyle(document.body);
        const bodyHeight = Math.round(document.body.getBoundingClientRect().height);
        // Temporarily override height to 500px while keeping inline inset: 0px:
        // with `bottom: auto !important`, CSSOM resolves bottom to (innerHeight - 500)px;
        // without `!important`, inline inset: 0px keeps bottom pinned at 0px.
        document.body.style.setProperty('height', '500px', 'important');
        const bodyBottomWhenShort = getComputedStyle(document.body).bottom;
        return {
          htmlPosition: htmlStyle.position,
          bodyHeight,
          bodyBottomWhenShort,
          expectedBottomWhenShort: (window.innerHeight - 500) + 'px',
          innerHeight: window.innerHeight,
          appBgVar: document.documentElement.style.getPropertyValue('--app-bg').trim(),
          htmlBg: htmlStyle.backgroundColor,
        };
      });
      assert.notEqual(cssCheck.htmlPosition, 'fixed', '<html> must not have position: fixed');
      assert.equal(cssCheck.bodyHeight, cssCheck.innerHeight, 'standalone height: 100vh !important must override inline height');
      assert.equal(cssCheck.bodyBottomWhenShort, cssCheck.expectedBottomWhenShort, 'standalone bottom: auto !important must override Flutter inline inset: 0px');
      assert.equal(cssCheck.appBgVar.toUpperCase(), '#0F172A', 'syncAppThemeColor must set --app-bg');
      assert.equal(cssCheck.htmlBg, 'rgb(15, 23, 42)', 'dark mode background must apply early');
      console.log(`[${engineName}] standalone CSS & dark theme check:`, JSON.stringify(cssCheck));
      await context.close();
    }

    // 4. Cold-load canvaskit.wasm download count === 1 with zero canvaskit preload mismatch warnings.
    {
      wasmRequests = [];
      const preloadWarnings = [];
      const context = await browser.newContext({viewport: {width: 390, height: 844}});
      const page = await context.newPage();
      page.on('console', msg => {
        if (/canvaskit\.wasm/i.test(msg.text()) && /preload/i.test(msg.text())) preloadWarnings.push(msg.text());
      });
      await page.goto(baseUrl + '/?wasmcheck=1');
      await page.waitForFunction(() => window._wasmDone === true);
      await page.waitForTimeout(3200);
      assert.equal(wasmRequests.length, 1, `[${engineName}] expected exactly 1 canvaskit.wasm download, got ${wasmRequests.length}`);
      assert.equal(preloadWarnings.length, 0, `[${engineName}] unexpected canvaskit preload warnings: ${JSON.stringify(preloadWarnings)}`);
      console.log(`[${engineName}] cold-load canvaskit.wasm single download:`, JSON.stringify({requests: wasmRequests.length, warnings: preloadWarnings.length}));
      await context.close();
    }
  } finally {
    if (browser) await browser.close();
    await new Promise(r => server.close(r));
  }
}

(async () => {
  for (const engine of getSelectedEngines()) {
    await runSuite(engine);
  }
})().catch(e => {
  console.error(e);
  process.exitCode = 1;
});
