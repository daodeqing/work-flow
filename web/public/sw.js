const CACHE_NAME = 'work-platform-shell-v4';
const SHELL_ASSETS = ['/manifest.webmanifest', '/icon.svg', '/icon-maskable.svg', '/apple-touch-icon.png'];

function isTauriOrigin(loc) {
  return Boolean(loc && (loc.hostname === 'tauri.localhost' || loc.protocol === 'tauri:'));
}

function shouldCacheResponse(url, res) {
  if (!res || !res.ok || res.type !== 'basic') {
    return false;
  }
  const contentType = (res.headers.get('content-type') || '').toLowerCase();
  const isStaticAsset =
    url.pathname.startsWith('/assets/') ||
    /\.(?:js|mjs|css|svg|png|jpg|jpeg|webp|woff2?|wasm|json)$/i.test(url.pathname);
  if (isStaticAsset && contentType.includes('text/html')) {
    return false;
  }
  return true;
}

self.addEventListener('install', (event) => {
  if (isTauriOrigin(self.location)) {
    event.waitUntil(self.skipWaiting());
    return;
  }
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then((cache) => cache.addAll(SHELL_ASSETS))
      .catch(() => undefined)
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener('activate', (event) => {
  if (isTauriOrigin(self.location)) {
    event.waitUntil(
      caches
        .keys()
        .then((keys) => Promise.all(keys.map((k) => caches.delete(k))))
        .catch(() => undefined)
        .then(() => self.registration.unregister().catch(() => undefined))
        .then(() => self.clients.claim()),
    );
    return;
  }
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k))),
      )
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') {
    return;
  }

  let url;
  try {
    url = new URL(req.url);
  } catch {
    return;
  }

  if (isTauriOrigin(self.location) || isTauriOrigin(url)) {
    return;
  }

  if (url.origin !== self.location.origin) {
    return;
  }

  // Never intercept control-plane REST, SSE, MCP traffic, or the SW script itself.
  if (
    url.pathname === '/sw.js' ||
    url.pathname.startsWith('/api/') ||
    url.pathname.startsWith('/mcp') ||
    url.pathname.startsWith('/sse')
  ) {
    return;
  }

  const fetchPromise =
    req.mode === 'navigate' ? fetch(req, { cache: 'no-store' }) : fetch(req);

  event.respondWith(
    fetchPromise
      .then((res) => {
        if (shouldCacheResponse(url, res)) {
          const clone = res.clone();
          caches.open(CACHE_NAME).then((cache) => cache.put(req, clone)).catch(() => undefined);
        }
        return res;
      })
      .catch(() => caches.match(req).then((cached) => cached || Response.error())),
  );
});
