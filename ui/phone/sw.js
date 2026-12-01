// Katniss phone service worker: the app shell for offline opening, and Web Push. See js/sw-logic.js for the rules.
/* global KatnissSW */
importScripts("/js/sw-logic.js");

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(KatnissSW.VERSION).then((c) => c.addAll(KatnissSW.SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== KatnissSW.VERSION).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

// Network first, so an update reaches the phone as soon as it is online; the cached shell opens the app when it isn't.
self.addEventListener("fetch", (event) => {
  const req = event.request;
  const isPage = req.mode === "navigate";
  const url = isPage ? new URL("/index.html", self.location.origin).href : req.url;
  if (!KatnissSW.cacheable(url, req.method, self.location.origin)) return;
  event.respondWith(
    fetch(req)
      .then((res) => {
        if (res.ok) {
          const copy = res.clone();
          caches.open(KatnissSW.VERSION).then((c) => c.put(isPage ? "/index.html" : req, copy));
        }
        return res;
      })
      .catch(() => caches.match(isPage ? "/index.html" : req)),
  );
});

self.addEventListener("push", (event) => {
  let text = "";
  try {
    text = event.data ? event.data.text() : "";
  } catch {}
  const n = KatnissSW.notificationFor(KatnissSW.parsePush(text));
  event.waitUntil(self.registration.showNotification(n.title, n.options));
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const target = KatnissSW.targetFor(event.notification.data);
  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((list) => {
      for (const c of list) {
        if (new URL(c.url).origin === self.location.origin && "focus" in c) {
          c.postMessage({ type: "open-item", id: new URL(target, self.location.origin).searchParams.get("item") });
          return c.focus();
        }
      }
      return self.clients.openWindow(target);
    }),
  );
});
