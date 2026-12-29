'use strict';

// Filled from release content, so a changed bundle always gets a fresh cache.
const CACHE_NAME = 'chat-thofi-assets-__APP_BUILD_VERSION__';
const APP_SHELL = [
  '/',
  '/manifest.json',
  '/flash_search.js',
  '/flash_search.wasm',
  '/tho_fi_logo_web.webp',
  '/main.dart.js',
  '/flutter_bootstrap.js',
  '/app_fonts.css',
  '/icon-192.png',
  '/icon.png',
  '/icon-maskable-192.png',
  '/icon-maskable-512.png',
  '/apple-touch-icon.png'
];

const canvasKitVariant = new URL(self.location.href || self.location.origin).searchParams.get('canvaskit');
const canvasKitDirectories = {
  full: '/canvaskit/',
  chromium: '/canvaskit/chromium/',
  experimental_webparagraph: '/canvaskit/experimental_webparagraph/'
};
if (Object.prototype.hasOwnProperty.call(canvasKitDirectories, canvasKitVariant)) {
  const directory = canvasKitDirectories[canvasKitVariant];
  APP_SHELL.push(directory + 'canvaskit.js', directory + 'canvaskit.wasm');
}

function cleanResponse(response) {
  if (!response.redirected) return response;
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers: response.headers
  });
}

self.addEventListener('install', event => {
  event.waitUntil((async () => {
    const cache = await caches.open(CACHE_NAME);
    // Verify the new app shell root is reachable before committing a new SW install;
    // otherwise abort so an offline device keeps its working previous cache.
    const rootResponse = await fetch('/', {cache: 'no-cache'});
    if (!rootResponse.ok) throw new Error('App shell unavailable');
    await cache.put('/', cleanResponse(rootResponse.clone()));
    // Load the generated list of bundled fonts and local assets.
    // API responses and personal uploads are deliberately absent from this list.
    let urls = APP_SHELL.filter(url => url !== '/');
    try {
      const manifest = await fetch('/offline-assets.json', {cache: 'no-cache'});
      if (manifest.ok) {
        const assets = await manifest.json();
        urls = [...new Set([...urls, ...assets.filter(url => isAppAsset(new URL(url, self.location.origin).pathname))])];
      }
    } catch (_) {}
    for (let index = 0; index < urls.length; index += 3) {
      await Promise.all(urls.slice(index, index + 3).map(async url => {
        try {
          const response = await fetch(url, {cache: 'no-cache'});
          if (response.ok) await cache.put(url, cleanResponse(response));
        } catch (_) {}
      }));
    }
    await self.skipWaiting();
  })());
});

self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    for (const name of await caches.keys()) {
      if (name.startsWith('chat-thofi-assets-') && name !== CACHE_NAME) await caches.delete(name);
    }
    await self.clients.claim();
  })());
});

function isAppAsset(path) {
  return path.startsWith('/assets/') ||
    path.startsWith('/canvaskit/') ||
    path.endsWith('.wasm') ||
    path === '/flash_search.js' || path === '/app_fonts.css' ||
    path === '/manifest.json' ||
    /^\/(main\.dart\.js|flutter(?:_bootstrap)?\.js|webrtc_audio_helper\.js|web_notifications\.js)$/.test(path) ||
    /^\/(?:icon[^/]*|favicon|apple-touch-icon|tho_fi_logo(?:_transparent|_web)?)\.(?:png|jpg|jpeg|svg|webp|ico)$/.test(path) ||
    /^\/(?:ringtone|tuttut|amthanhtinnhan|amthanhtat)\.mp3$/.test(path);
}

const AVATAR_CACHE_NAME = 'chat-thofi-avatars-v1';
const MAX_CACHED_AVATARS = 150;

function isAvatarOrCover(url) {
  const isKnownOrigin = url.origin === self.location.origin ||
    url.hostname === 'chat-tho-fi-vn-9s8u.onrender.com';
  return isKnownOrigin && /^\/api\/users\/[^/]+\/(?:avatar|cover)$/.test(url.pathname);
}

async function trimAvatarCache(cache) {
  try {
    const keys = await cache.keys();
    if (keys.length > MAX_CACHED_AVATARS) {
      const excess = keys.length - MAX_CACHED_AVATARS;
      for (let i = 0; i < excess; i++) await cache.delete(keys[i]);
    }
  } catch (_) {}
}

function isCacheableExternal(url) {
  const host = url.hostname;
  return host === 'fonts.googleapis.com' ||
    host === 'fonts.gstatic.com' ||
    (host === 'www.gstatic.com' && (url.pathname.includes('canvaskit') || url.pathname.includes('flutter'))) ||
    host === 'cdn.jsdelivr.net';
}

self.addEventListener('fetch', event => {
  const request = event.request;
  const url = new URL(request.url);

  // Private uploads, API, media proxies, push workers and range requests remain under browser control.
  if (request.method !== 'GET' || request.headers.has('range')) return;

  // Stale-While-Revalidate cache for user avatars/covers so startup paints photos instantly.
  if (isAvatarOrCover(url)) {
    event.respondWith((async () => {
      const cache = await caches.open(AVATAR_CACHE_NAME);
      const cached = await cache.match(request);
      const revalidate = fetch(request).then(async response => {
        if (response.ok) {
          await cache.put(request, response.clone());
          trimAvatarCache(cache);
        }
        return response;
      }).catch(() => null);
      if (cached) {
        if (event.waitUntil) event.waitUntil(revalidate);
        return cached;
      }
      return (await revalidate) || Response.error();
    })());
    return;
  }

  // External core assets: Google Fonts, remote CanvasKit, CDN libraries
  if (url.origin !== self.location.origin) {
    if (!isCacheableExternal(url)) return;
    event.respondWith((async () => {
      const cache = await caches.open(CACHE_NAME);
      const cached = await cache.match(request);
      if (cached) return cached;
      try {
        const response = await fetch(request);
        if (response.ok || response.type === 'opaque') {
          await cache.put(request, response.clone());
        }
        return response;
      } catch (_) {
        return (await cache.match(request)) || Response.error();
      }
    })());
    return;
  }

  // Navigation requests: prefer fresh network HTML (with 1800ms offline/slow-network fallback)
  // and store under '/' (non-redirected) so Cloudflare Pages /index.html -> / redirects never break Safari.
  if (request.mode === 'navigate' && (url.pathname === '/' || url.pathname === '/index.html')) {
    const cache = caches.open(CACHE_NAME);
    const saved = cache.then(async c => (await c.match('/')) || (await c.match('/index.html'))).catch(() => null);
    const network = fetch(request, {cache: 'no-cache'}).catch(() => null);
    const persist = network.then(async response => {
      if (response?.ok) {
        const clean = cleanResponse(response.clone());
        await (await cache).put('/', clean);
      }
    }).catch(() => {});
    if (event.waitUntil) event.waitUntil(persist);
    event.respondWith((async () => {
      const fallback = saved.then(page => page && new Promise(resolve => setTimeout(() => resolve(page), 1800)));
      const first = await Promise.race([network, fallback]);
      if (first?.ok) return cleanResponse(first);
      return (await saved) || (await network) || Response.error();
    })());
    return;
  }
  if (!isAppAsset(url.pathname)) return;

  // Cache-First strategy for core assets: CanvasKit wasm/js, localized fonts, app icons, JS bundles
  if (url.searchParams.has('v') && url.searchParams.get('v') !== '__APP_BUILD_VERSION__') return;
  event.respondWith((async () => {
    const cache = await caches.open(CACHE_NAME);
    const cached = (await cache.match(url.pathname)) || (await cache.match(request, {ignoreSearch: true}));
    if (cached) return cached;
    const response = await fetch(request, {cache: 'no-cache'});
    if (response.ok && response.type !== 'opaque') await cache.put(url.pathname, response.clone());
    return response;
  })());
});
