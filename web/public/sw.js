// Keeps the page itself, so that it opens while the PC is off and can explain what is wrong.
const CACHE_NAME = 'link-anything-shell-v2';
const SHELL_ASSETS = ['./', './manifest.webmanifest', './icon.svg'];
/** A PC that is off does not refuse a connection, it just never answers. */
const NETWORK_WAIT_MS = 4000;

async function fillCache() {
  const cache = await caches.open(CACHE_NAME);
  await cache.addAll(SHELL_ASSETS);
  // The names of the script and style files change with every version.
  const page = await (await cache.match('./')).text();
  await cache.addAll(page.match(/\.\/assets\/[^"']+/g) ?? []);
}

self.addEventListener('install', (event) => {
  event.waitUntil(fillCache().catch(() => {}));
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches.keys().then((keys) =>
      Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k)))
    )
  );
  self.clients.claim();
});

async function fromNetwork(request) {
  const res = await fetch(request);
  if (res.ok && res.type === 'basic') {
    const copy = res.clone();
    caches.open(CACHE_NAME).then((cache) => cache.put(request, copy)).catch(() => {});
  }
  return res;
}

async function answer(request) {
  const network = fromNetwork(request);
  const cached = await caches.match(request, { ignoreSearch: request.mode === 'navigate' });
  if (!cached) return network;
  const late = new Promise((resolve) => setTimeout(() => resolve(cached), NETWORK_WAIT_MS));
  return Promise.race([network.catch(() => cached), late]);
}

self.addEventListener('fetch', (event) => {
  const { request } = event;
  const url = new URL(request.url);
  if (
    request.method !== 'GET' ||
    url.origin !== self.location.origin ||
    url.pathname.startsWith('/api/') ||
    url.pathname.startsWith('/ws/') ||
    request.headers.has('range')
  ) {
    return;
  }
  event.respondWith(answer(request));
});
