// Verified static shell updates automatically. Never caches private responses or replays mutations.
/* global self, caches, fetch, MessageChannel, setTimeout, clearTimeout */
const generation = 'b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7';
const cacheName = `locallink-shell-${generation}`;
const shellFiles = [{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/accessibility.js","integrity":"sha256-mT12QZLpfrZ7K1Hj3L9OIG5//DjMjAfeEbx60hi0vQM="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/app.js","integrity":"sha256-a8Y2KYPGLHeUmvztzwZrhl87ni26v9J9arxlLvUuV8Q="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/companion-view.js","integrity":"sha256-4Pf7xzxMIc4D55AvKqMqV3LaSCzDZX6UNHur68mY3F8="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/compatibility.js","integrity":"sha256-utyfSYFqEeEZZC4M7vqp3Y2ApalA6gIRkDbeoaNf12A="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/device.js","integrity":"sha256-JKlT0mjCU0LRRqXBYMYsuHsYKsIlzJfscyeWiUBVmAA="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/icon-192.png","integrity":"sha256-JeHq97uQLPJKIRrm+I6eZzaXBonOOcl14oOaAZKiXl0="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/icon-512.png","integrity":"sha256-M092CgQsFn+0hCfcLSAOAXqYUwtWDJpLnvBJQlPhVe4="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/icon.svg","integrity":"sha256-TzYAdGS3TipGhrnsdNB4z05bHnqI8CY4W22W5gM2T+E="},{"url":"/index.html","integrity":"sha256-BGrLTmp7BXchM3BdZhTicN2i6g1PvBQpSwpHeVp62YE="},{"url":"/manifest.webmanifest","integrity":"sha256-Iujzs8SBv1VDp9P/F1D/ygAFEO8+huNgquvYbTzEWOQ="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/notifications.js","integrity":"sha256-CzYQJnG0LGr7N0pjwPYU67T7gLBs74m7CsGRvbSfFf8="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/offline.js","integrity":"sha256-LOWQAiC8RqYikqI3Ez4dkugTXeRGKZLxchAm2r4pzVg="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/pairing.js","integrity":"sha256-TtgzsUixGwiBPj9RGw3CeNnsK56rXnl1WnL+znWXIJQ="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/session-view.js","integrity":"sha256-le4zm7NjpTpvzGroaGjR0QEf22l16uSZObEthA4NT7c="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/session.js","integrity":"sha256-8hCZYpl+42zyy5hpcZgarm4CKlbcOK376hWFVxsJhmA="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/style.css","integrity":"sha256-5cQRVadMl0MG3NbdHBYnLAqKKisTIJrk9v6B5w2sCK8="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/theme.js","integrity":"sha256-9Wjmlsb8zp/+YeUQOU/Py0eZt20JwQg94++dXVbAe4U="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/thinking.js","integrity":"sha256-H8zYziIJXlDVzMCLIKtXR1bUTn821DDasZ/NXDs+pHY="},{"url":"/assets/b88e8a920797b8925407b8fb4e30e00602e18a8339f2c04911c45454de99edb7/update-state.js","integrity":"sha256-qmF5Snmjo523e1LcvWKetdx/AKDTK2M18wcG//qj1HM="}];
const shellPaths = new Set(shellFiles.map((file) => file.url));
self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    try {
      const responses = await Promise.all(shellFiles.map(async (file) => {
        const response = await fetch(file.url, { integrity: file.integrity, credentials: 'omit', cache: 'no-store', redirect: 'error' });
        if (!response.ok) throw new Error('Shell unavailable');
        return [file.url, response];
      }));
      const cache = await caches.open(cacheName);
      await Promise.all(responses.map(([url, response]) => cache.put(url, response)));
      await self.skipWaiting();
    } catch (error) { await caches.delete(cacheName); throw error; }
  })());
});
self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    await self.clients.claim();
    const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
    await Promise.all(windows.map(async (client) => {
      const url = new URL(client.url);
      if (url.origin !== self.location.origin || !['/', '/index.html'].includes(url.pathname)) return;
      const state = await new Promise((resolve) => {
        const channel = new MessageChannel();
        const finish = (state) => { clearTimeout(timer); channel.port1.close(); resolve(state); };
        const timer = setTimeout(() => finish(null), 1500);
        channel.port1.onmessage = ({ data }) => finish(data);
        try { client.postMessage({ type: 'shell-update', generation }, [channel.port2]); }
        catch { finish(null); }
      });
      if (state?.generation !== generation && !state?.defer) {
        // Do not await navigation inside activate: that navigation may itself
        // wait for activation to finish.
        void client.navigate(client.url).catch(() => { /* Tab was closed. */ });
      }
    }));
    for (const name of await caches.keys()) {
      if (name.startsWith('locallink-shell-') && name !== cacheName) await caches.delete(name);
    }
  })());
});
self.addEventListener('fetch', (event) => {
  const { request } = event;
  const url = new URL(request.url);
  if (request.method !== 'GET' || url.origin !== self.location.origin || url.search) return;
  const navigation = request.mode === 'navigate' && request.destination === 'document' && ['/', '/index.html'].includes(url.pathname);
  // HTML is only ever returned to a document navigation, never an API fetch.
  if (!navigation && (url.pathname === '/index.html' || !shellPaths.has(url.pathname))) return;
  event.respondWith((async () => {
    // An online navigation gets current HTML, never a stale cached entry point.
    // Failed/offline navigation can still open the last fully verified shell.
    if (navigation) {
      try {
        const live = await fetch(request, { cache: 'no-store', redirect: 'error' });
        if (live.ok && live.headers.get('content-type')?.includes('text/html')) {
          const html = await live.clone().text();
          const identity = /<meta name="locallink-generation" content="([a-f0-9]{64})">/.exec(html)?.[1];
          if (identity === generation) return live;
          // Do not serve an entry point from an unverified newer build. Install
          // its entire shell first; activation will refresh this window.
          event.waitUntil(self.registration.update().catch(() => {}));
        }
      } catch { /* Offline: use the complete installed generation. */ }
    }
    const cache = await caches.open(cacheName);
    const response = await cache.match(navigation ? '/index.html' : url.pathname);
    // A missing pinned file must not fall back to bytes from another generation.
    if (!response) throw new Error('Offline shell incomplete. Reopen online to repair.');
    return response;
  })());
});
// The PC sends only a kind ({"k":"ask"|"stopped"|"test"}); the visible text stays generic.
// The kind decides where a tap leads: an ask to Attention, a finished turn to its session.
const destinations = { ask: 'attention', stopped: 'sessions', test: 'devices' };
function pushKind(event) {
  try { const kind = event.data?.json()?.k; return Object.hasOwn(destinations, kind) ? kind : 'update'; } catch { return 'update'; }
}
self.addEventListener('push', (event) => {
  const kind = pushKind(event);
  event.waitUntil(self.registration.showNotification('LocalLink', {
    body: 'There is an update on your PC. Open LocalLink to check.', tag: `locallink-${kind}`, data: { k: kind },
  }));
});
self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  event.waitUntil((async () => {
    const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
    const client = windows.find((client) => new URL(client.url).origin === self.location.origin && new URL(client.url).pathname === '/');
    const destination = destinations[event.notification.data?.k] || 'attention';
    if (client) { client.postMessage({ type: 'notification-open', destination }); await client.focus(); }
    else await self.clients.openWindow(`/#${destination}`);
  })());
});
