// The decisions of the service worker, as plain functions so they run under node too. A classic script:
// sw.js loads it with importScripts, the tests with a fake scope.
//
// Two rules (PLAN A33.4, A33.7, A33.10):
//   1. The worker caches the app shell and nothing else: never an API response, never a POST, never a stream.
//   2. A push carries one short line and an id. The notification shows that line as plain text; nothing else from
//      the payload is ever used (no links, no HTML, no actions), and the app fetches the content by id after opening.

const KatnissSW = (() => {
  const VERSION = "katniss-shell-v2";
  const SHELL = [
    "/",
    "/index.html",
    "/app.css",
    "/tokens.css",
    "/manifest.webmanifest",
    "/icons/icon.svg",
    "/icons/icon-192.png",
    "/icons/icon-512.png",
    "/icons/apple-touch-icon.png",
    "/js/main.js",
    "/js/config.js",
    "/js/util.js",
    "/js/store.js",
    "/js/api.js",
    "/js/events.js",
    "/js/verdict.js",
    "/js/model.js",
    "/js/composer.js",
    "/js/voice.js",
    "/js/update.js",
    "/js/push.js",
    "/js/pcm-worklet.js",
    "/js/dom.js",
    "/js/icons.js",
    "/js/controller.js",
    "/js/ui.js",
    "/js/screens.js",
    "/js/sheets.js",
  ];
  const LINE_MAX = 90;
  const ID = /^[A-Za-z0-9_-]{1,64}$/;

  // Whether a request may be answered from, and stored in, the shell cache.
  function cacheable(urlString, method, origin) {
    if (method !== "GET") return false;
    let u;
    try {
      u = new URL(urlString, origin);
    } catch {
      return false;
    }
    if (u.origin !== origin) return false;
    if (u.pathname.startsWith("/v1/") || u.pathname.startsWith("/__")) return false;
    return SHELL.includes(u.pathname);
  }

  // Plain text, one line, at most 90 characters: what a notification may show.
  function plainLine(value) {
    if (typeof value !== "string") return "";
    // eslint-disable-next-line no-control-regex
    const s = value.replace(/[\u0000-\u001f\u007f\u2028\u2029]+/g, " ").replace(/\s+/g, " ").trim();
    return s.length > LINE_MAX ? `${s.slice(0, LINE_MAX - 1).trimEnd()}\u2026` : s;
  }

  // The payload is untrusted text from the network: parse defensively, keep only {id, line}.
  function parsePush(text) {
    let p = null;
    try {
      p = JSON.parse(text);
    } catch {
      p = null;
    }
    if (!p || typeof p !== "object") return { id: null, line: "" };
    const n = p.notification && typeof p.notification === "object" ? p.notification : null;
    const id = typeof p.id === "string" && ID.test(p.id) ? p.id : n && typeof n.id === "string" && ID.test(n.id) ? n.id : null;
    const line = plainLine(typeof p.line === "string" ? p.line : n && typeof n.body === "string" ? n.body : "");
    return { id, line };
  }

  // How many things need the person (the icon's badge): a whole number from 0 to 99 in `badge` (or Declarative Web Push's
  // `notification.app_badge`), else null. Nothing else of the payload is read for it.
  function badgeOf(text) {
    let p = null;
    try {
      p = JSON.parse(text);
    } catch {
      return null;
    }
    if (!p || typeof p !== "object") return null;
    const v = Number.isInteger(p.badge) ? p.badge : p.notification && Number.isInteger(p.notification.app_badge) ? p.notification.app_badge : null;
    return v !== null && v >= 0 && v <= 99 ? v : null;
  }

  // A push must always show something (a silent push gets the subscription revoked, A33.0): a payload we can't read
  // still shows the generic line.
  function notificationFor(parsed) {
    return {
      title: "Katniss",
      options: {
        body: parsed.line || "Katniss needs you",
        tag: parsed.id || "katniss",
        renotify: false,
        data: { id: parsed.id },
      },
    };
  }

  // Where a tap goes: the app, on that item. The id was checked above; nothing else from the payload is a link.
  function targetFor(data) {
    const id = data && typeof data.id === "string" && ID.test(data.id) ? data.id : null;
    return id ? `/?item=${encodeURIComponent(id)}` : "/";
  }

  return { VERSION, SHELL, LINE_MAX, cacheable, plainLine, parsePush, badgeOf, notificationFor, targetFor };
})();

if (typeof self !== "undefined") self.KatnissSW = KatnissSW;
