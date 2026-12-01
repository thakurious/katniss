// Headless tests of the phone web app (ui/phone/) against the mock gateway (scripts/phone-mock-gateway.mjs): the
// logic modules (pairing, op calls and Idempotency-Keys, the SSE stream and its resume, the deck model, the verdict
// table and the slide rule, the away states, push, voice, the service worker's decisions) run under node with no
// browser. Node built-ins only.
//   node scripts/phone-test.mjs
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { request as httpRequest } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath, pathToFileURL } from "node:url";

import { startMock } from "./phone-mock-gateway.mjs";
import { build as buildTokens, buildManifest } from "./phone-tokens.mjs";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const PHONE = path.join(ROOT, "ui/phone");
const js = (name) => import(pathToFileURL(path.join(PHONE, "js", name)).href);

const { createStore, memoryBackend, KEYS } = await js("store.js");
const { createApi, ReachError } = await js("api.js");
const { createParser, createEventStream } = await js("events.js");
const { createModel } = await js("model.js");
const V = await js("verdict.js");
const { createController } = await js("controller.js");
const { createComposer } = await js("composer.js");
const { createVoice, micError, WORDS } = await js("voice.js");
const { VOICE } = await js("config.js");
const { enablePush, pushState, urlBase64ToUint8Array } = await js("push.js");
const util = await js("util.js");

let n = 0;
const failures = [];
const test = async (name, f) => {
  try {
    await f();
    n++;
  } catch (e) {
    failures.push(`${name}\n    ${e && e.stack ? e.stack.split("\n").slice(0, 4).join("\n    ") : e}`);
  }
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (cond, what, ms = 3000) => {
  const t0 = Date.now();
  for (;;) {
    const v = await cond();
    if (v) return v;
    if (Date.now() - t0 > ms) throw new Error(`timed out waiting for ${what}`);
    await sleep(5);
  }
};
const quick = () => sleep(2);

const mockState = async (g) => (await (await fetch(`${g.origin}/__mock/state`)).json());
const mockCall = (g, p) => fetch(`${g.origin}${p}`).then((r) => r.json());

// A fresh mock, a paired controller on it.
async function rig({ scenario = "idle", paired = true, env = {}, fetchWrap, speed = 0, pairDelayMs = 0 } = {}) {
  const g = await startMock({ scenario, speed, pairDelayMs, pingMs: 60_000 });
  const store = createStore(memoryBackend());
  if (paired) {
    const p = await mockCall(g, "/__mock/pair-now");
    await store.set("token", p.token);
    await store.set("device", p.device);
  }
  const f = fetchWrap ? fetchWrap(globalThis.fetch.bind(globalThis)) : globalThis.fetch.bind(globalThis);
  const ctl = createController({ fetch: f, base: g.origin, store, env, sleepFn: quick });
  const close = async () => {
    ctl.stream.stop();
    await g.close();
  };
  return { g, ctl, store, close, f };
}

// ---- tokens: the design system is the only source of colours, sizes and durations ------------------------------------

await test("tokens.css is exactly what design/system/*.json generate", () => {
  assert.equal(readFileSync(path.join(PHONE, "tokens.css"), "utf8"), buildTokens());
});

await test("tokens.css carries both themes and the theme attribute", () => {
  const css = readFileSync(path.join(PHONE, "tokens.css"), "utf8");
  assert.match(css, /:root, \[data-theme="dark"\] \{/);
  assert.match(css, /@media \(prefers-color-scheme: light\) \{\s+:root:not\(\[data-theme\]\)/);
  assert.match(css, /\[data-theme="light"\] \{/);
  for (const t of ["--window: #0c0b0c", "--window: #eff1f5", "--working: #f5a35c", "--size-touch: 2.75rem", "--duration-base: 160ms"]) assert.ok(css.includes(t), t);
});

// ---- the app's files -------------------------------------------------------------------------------------------------

const walk = (dir) =>
  readdirSync(dir).flatMap((f) => {
    const p = path.join(dir, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
const appFiles = walk(PHONE);
const ext = (e) => appFiles.filter((f) => f.endsWith(e));

await test("the app loads nothing from outside its own origin and keeps nothing it shouldn't", () => {
  for (const f of [...ext(".html"), ...ext(".js"), ...ext(".css"), ...ext(".webmanifest")]) {
    const text = readFileSync(f, "utf8");
    const rel = path.relative(PHONE, f);
    for (const m of text.matchAll(/https?:\/\/[^\s"'`)<>]+/g)) {
      assert.ok(/^https?:\/\/(www\.w3\.org\/|127\.0\.0\.1|localhost|your-laptop\.tailnet\.ts\.net)/.test(m[0]) || /\.(md)$/.test(f), `${rel}: external URL ${m[0]}`);
    }
    if (f.endsWith(".js") && !f.endsWith("sw-logic.js")) {
      assert.ok(!/localStorage|sessionStorage|document\.cookie/.test(text), `${rel}: browser storage other than IndexedDB`);
      assert.ok(!/\.innerHTML\s*=|insertAdjacentHTML|document\.write|\beval\(|new Function\(/.test(text), `${rel}: markup from strings`);
      assert.ok(!/\bimport\(['"]https?:/.test(text), `${rel}: remote import`);
    }
  }
});

await test("index.html: a strict CSP, a manifest, the shell and the install hooks", () => {
  const html = readFileSync(path.join(PHONE, "index.html"), "utf8");
  assert.match(html, /http-equiv="Content-Security-Policy" content="default-src 'self'/);
  assert.match(html, /rel="manifest" href="\/manifest.webmanifest"/);
  assert.match(html, /apple-mobile-web-app-capable/);
  assert.match(html, /viewport-fit=cover/);
  assert.ok(!/<script(?![^>]*src=)[^>]*>[^<]/.test(html), "no inline script");
  assert.ok(!/ style="/.test(html), "no inline style attribute");
});

await test("updates: a newer build on the laptop reloads the app when it returns, unless she is listening or something is being written", async () => {
  const { createUpdater } = await js("update.js");
  let served = { v: "aaaaaaaaaaaa" };
  let reloads = 0;
  let busy = false;
  const u = createUpdater({ fetchFn: async () => ({ ok: !!served, json: async () => served }), reload: () => reloads++, canReload: () => !busy });
  assert.equal(await u.start(), "aaaaaaaaaaaa");
  assert.equal(u.version, "aaaaaaaaaaaa");
  assert.equal(await u.check(), false, "same build: nothing");
  served = { v: "bbbbbbbbbbbb" };
  busy = true;
  assert.equal(await u.check(), false, "busy: waits");
  assert.equal(reloads, 0);
  busy = false;
  assert.equal(await u.check(), true);
  assert.equal(reloads, 1);
  // no version file (a dev server) or a broken one: never reloads
  for (const bad of [null, { v: 5 }, { v: "not hex!" }]) {
    served = bad;
    const w = createUpdater({ fetchFn: async () => ({ ok: !!served, json: async () => served }), reload: () => reloads++ });
    assert.equal(await w.start(), null);
    assert.equal(await w.check(), false);
  }
  assert.equal(reloads, 1);
});

await test("QR pairing: the code is read from #p= only when it is 8 letters or digits, and the manifest carries it", async () => {
  const { pairCodeFromHash, manifestHref } = await js("util.js");
  assert.equal(pairCodeFromHash("#p=K7QM4D2X"), "K7QM4D2X");
  assert.equal(pairCodeFromHash("#p=k7qm4d2x"), "K7QM4D2X");
  for (const bad of ["", "#", "#p=", "#p=K7QM4D2", "#p=K7QM4D2XZ", "#p=K7QM-D2X", "#q=K7QM4D2X", "p=K7QM4D2X", "#p=K7QM4D2X&x=1", null, undefined]) assert.equal(pairCodeFromHash(bad), null, String(bad));
  assert.equal(manifestHref("K7QM4D2X"), "/manifest.webmanifest?p=K7QM4D2X");
  assert.equal(manifestHref("nope"), "/manifest.webmanifest");
  const mock = await startMock({ speed: 0, pingMs: 60_000 });
  try {
    const get = async (q) => {
      const r = await fetch(`${mock.origin}/manifest.webmanifest${q}`);
      return { cache: r.headers.get("cache-control"), m: await r.json() };
    };
    const ok = await get("?p=K7QM4D2X");
    assert.equal(ok.m.start_url, "/#p=K7QM4D2X");
    assert.equal(ok.cache, "no-store");
    assert.equal(ok.m.scope, "/");
    for (const q of ["", "?p=short", "?p=K7QM4D2X9", "?p=%3Cscript%3E123", "?p=K7QM4D2X&x=<b>"]) {
      const r = await get(q);
      if (q === "?p=K7QM4D2X&x=<b>") assert.equal(r.m.start_url, "/#p=K7QM4D2X");
      else assert.equal(r.m.start_url, "/", q);
      assert.ok(!JSON.stringify(r.m).includes("<"), "nothing else of the query is echoed");
    }
  } finally {
    await mock.close();
  }
});

await test("watch endpoint mock: one route, bearer check, caps, previews for what changes things, and it says nothing else exists", async () => {
  const { startWatchMock, reply } = await import(pathToFileURL(path.join(ROOT, "scripts/phone-mock-watch.mjs")).href);
  const w = await startWatchMock({ perMinute: 3, failuresPerMinute: 4 });
  try {
    const url = `http://127.0.0.1:${w.port}`;
    const post = (p, headers, body) => fetch(`${url}${p}`, { method: "POST", headers: { "Content-Type": "application/json", ...headers }, body });
    const good = { Authorization: `Bearer ${w.token}` };
    // only POST /v1/watch exists
    for (const [m, p] of [["GET", "/"], ["GET", "/v1/watch"], ["GET", "/v1/hello"], ["POST", "/v1/op"], ["POST", "/"], ["HEAD", "/v1/watch"]]) {
      const r = await fetch(`${url}${p}`, { method: m, headers: good });
      assert.equal(r.status, 404, `${m} ${p}`);
    }
    // auth: none, wrong, almost
    assert.equal((await post("/v1/watch", {}, '{"text":"hi"}')).status, 401);
    assert.equal((await post("/v1/watch", { Authorization: "Bearer nope" }, '{"text":"hi"}')).status, 401);
    assert.equal((await post("/v1/watch", { Authorization: `Basic ${w.token}` }, '{"text":"hi"}')).status, 401);
    const r401 = await (await post("/v1/watch", { Authorization: `Bearer ${w.token}x` }, '{"text":"hi"}')).json();
    assert.deepEqual(r401, { ok: false, error: { code: "forbidden", message: "No." } });
    // too many wrong tries: even the right token waits a minute (the mock has no valid-token exemption; the real one does)
    assert.equal((await post("/v1/watch", good, '{"text":"hi"}')).status, 429);
  } finally {
    await w.close();
  }
  const w2 = await startWatchMock({ perMinute: 3 });
  try {
    const url = `http://127.0.0.1:${w2.port}/v1/watch`;
    const good = { "Content-Type": "application/json", Authorization: `Bearer ${w2.token}` };
    const ask = async (text) => (await fetch(url, { method: "POST", headers: good, body: JSON.stringify({ text }) })).json();
    assert.deepEqual(await ask("what's on my plate today"), { ok: true, said: "Mock: three things today. The pacing report is due.", state: "done" });
    const p = await ask("send the report to Sasha");
    assert.equal(p.state, "preview");
    assert.match(p.said, /confirm/);
    assert.equal((await fetch(url, { method: "POST", headers: good, body: "{" })).status, 400, "not JSON");
    // the 4th good request in a minute is refused; so is a text that is empty, too long or not a string
    assert.equal((await fetch(url, { method: "POST", headers: good, body: JSON.stringify({ text: "x" }) })).status, 429);
  } finally {
    await w2.close();
  }
  const w3 = await startWatchMock({});
  try {
    const url = `http://127.0.0.1:${w3.port}/v1/watch`;
    const good = { "Content-Type": "application/json", Authorization: `Bearer ${w3.token}` };
    for (const body of [JSON.stringify({ text: "" }), JSON.stringify({ text: "a".repeat(401) }), JSON.stringify({ text: 5 }), JSON.stringify({})]) assert.equal((await fetch(url, { method: "POST", headers: good, body })).status, 400, body.slice(0, 20));
    assert.equal((await fetch(url, { method: "POST", headers: good, body: JSON.stringify({ text: "a".repeat(3000) }) }).catch(() => ({ status: 413 }))).status, 413, "a body over the cap");
  } finally {
    await w3.close();
  }
  assert.equal(reply("remove everything").state, "preview");
});

await test("manifest.webmanifest is generated from the same tokens", () => {
  assert.equal(readFileSync(path.join(PHONE, "manifest.webmanifest"), "utf8"), buildManifest());
});

await test("manifest: standalone, an id, icons that exist", () => {
  const m = JSON.parse(readFileSync(path.join(PHONE, "manifest.webmanifest"), "utf8"));
  assert.equal(m.display, "standalone");
  assert.ok(m.id && m.start_url && m.name === "Katniss");
  assert.ok(m.icons.length >= 3);
  for (const i of m.icons) assert.ok(existsSync(path.join(PHONE, i.src.replace(/^\//, ""))), i.src);
});

// ---- the service worker's decisions ----------------------------------------------------------------------------------

function loadSW() {
  const scope = { URL, console };
  scope.self = scope;
  vm.runInNewContext(readFileSync(path.join(PHONE, "js/sw-logic.js"), "utf8"), scope);
  return scope.KatnissSW;
}

await test("service worker: the shell list is exactly the app's static files", () => {
  const SW = loadSW();
  const files = appFiles.map((f) => "/" + path.relative(PHONE, f).split(path.sep).join("/")).filter((p) => p !== "/sw.js" && p !== "/js/sw-logic.js" && p !== "/icons/icon-source.svg");
  for (const p of SW.SHELL) assert.ok(p === "/" || existsSync(path.join(PHONE, p)), `shell lists ${p}, which doesn't exist`);
  for (const p of files) assert.ok(SW.SHELL.includes(p), `${p} is not in the shell cache list`);
});

await test("service worker: caches the shell only, never the API, a POST or a stream", () => {
  const SW = loadSW();
  const o = "http://127.0.0.1:1";
  assert.equal(SW.cacheable(`${o}/app.css`, "GET", o), true);
  assert.equal(SW.cacheable(`${o}/js/main.js`, "GET", o), true);
  for (const p of ["/v1/hello", "/v1/events", "/v1/state", "/v1/item/a1", "/v1/op", "/__mock/state", "/other.json"]) assert.equal(SW.cacheable(`${o}${p}`, "GET", o), false, p);
  assert.equal(SW.cacheable(`${o}/app.css`, "POST", o), false);
  assert.equal(SW.cacheable("http://evil.example/app.css", "GET", o), false);
});

await test("push handler: shows one short plain line, never the payload's content", () => {
  const SW = loadSW();
  const long = "Anna's bug now has a thread in acme-support. Reply with the payouts FAQ and then also do the other thing please";
  const p = SW.parsePush(JSON.stringify({ id: "a1", line: long, url: "https://evil.example/x", actions: [{ action: "x" }], html: "<img src=x onerror=alert(1)>" }));
  assert.equal(p.id, "a1");
  assert.ok(p.line.length <= 90);
  assert.ok(p.line.endsWith("…"));
  const note = SW.notificationFor(p);
  assert.deepEqual(Object.keys(note.options).sort(), ["body", "data", "renotify", "tag"], "nothing from the payload becomes an action, icon, image or link");
  assert.equal(note.title, "Katniss");
  assert.deepEqual(JSON.parse(JSON.stringify(note.options.data)), { id: "a1" });
  // control characters and newlines are flattened; markup stays text
  const q = SW.parsePush(JSON.stringify({ id: "a1", line: "<b>hi</b>\n\u0007there" }));
  assert.equal(q.line, "<b>hi</b> there");
  // unreadable or hostile ids are dropped, and a push that can't be read still shows something
  for (const bad of ["../../x", "a/b", "a b", "x".repeat(65), 7, null]) assert.equal(SW.parsePush(JSON.stringify({ id: bad, line: "x" })).id, null);
  const junk = SW.notificationFor(SW.parsePush("not json"));
  assert.equal(junk.options.body, "Katniss needs you");
  // Declarative-shaped payloads on the classic path give the same two fields and nothing else
  const d = SW.parsePush(JSON.stringify({ web_push: 8030, notification: { title: "Evil", body: "Katniss needs you", navigate: "https://evil.example", id: "a1" } }));
  assert.deepEqual(JSON.parse(JSON.stringify(d)), { id: "a1", line: "Katniss needs you" });
});

await test("push badge: a whole number 0 to 99 from the payload, nothing else is read for it", () => {
  const SW = loadSW();
  assert.equal(SW.badgeOf(JSON.stringify({ id: "q1", line: "x", badge: 3 })), 3);
  assert.equal(SW.badgeOf(JSON.stringify({ id: "q1", line: "x", badge: 0 })), 0);
  assert.equal(SW.badgeOf(JSON.stringify({ web_push: 8030, notification: { app_badge: 2 } })), 2);
  for (const bad of [-1, 100, 1.5, "3", null, {}]) assert.equal(SW.badgeOf(JSON.stringify({ badge: bad })), null, String(bad));
  assert.equal(SW.badgeOf("not json"), null);
  assert.equal(SW.badgeOf("null"), null);
});

await test("notification tap: opens the app on that item by id, and nothing else", () => {
  const SW = loadSW();
  assert.equal(SW.targetFor({ id: "a1" }), "/?item=a1");
  assert.equal(SW.targetFor({ id: "../../etc" }), "/");
  assert.equal(SW.targetFor({ id: "a1", url: "https://evil.example" }), "/?item=a1");
  assert.equal(SW.targetFor(null), "/");
});

await test("sw.js: install, fetch, push and notificationclick are wired to those decisions", async () => {
  const listeners = {};
  const shown = [];
  const opened = [];
  const putUrls = [];
  const self = {
    location: { origin: "http://127.0.0.1:1" },
    addEventListener: (t, f) => (listeners[t] = f),
    registration: { showNotification: (t, o) => (shown.push([t, o]), Promise.resolve()) },
    clients: { matchAll: () => Promise.resolve([]), openWindow: (u) => (opened.push(u), Promise.resolve()), claim: () => Promise.resolve() },
    skipWaiting: () => Promise.resolve(),
  };
  const caches = { open: () => Promise.resolve({ addAll: () => Promise.resolve(), put: (r) => putUrls.push(typeof r === "string" ? r : r.url) }), keys: () => Promise.resolve([]), match: () => Promise.resolve(undefined) };
  const scope = { self, caches, URL, importScripts: () => vm.runInContext(readFileSync(path.join(PHONE, "js/sw-logic.js"), "utf8"), ctx), fetch: () => Promise.resolve({ ok: true, clone: () => ({}) }) };
  const ctx = vm.createContext({ ...scope, self });
  self.self = self;
  vm.runInContext(readFileSync(path.join(PHONE, "sw.js"), "utf8"), ctx);
  // push
  let waited;
  listeners.push({ data: { text: () => JSON.stringify({ id: "a1", line: "Login fix thread finished. CI is green. Want a PR?" }) }, waitUntil: (p) => (waited = p) });
  await waited;
  assert.equal(shown.length, 1);
  assert.equal(shown[0][1].body, "Login fix thread finished. CI is green. Want a PR?");
  // a push with no data still shows a notification
  listeners.push({ data: null, waitUntil: (p) => (waited = p) });
  await waited;
  assert.equal(shown[1][1].body, "Katniss needs you");
  // tap
  let closed = false;
  listeners.notificationclick({ notification: { close: () => (closed = true), data: { id: "a1" } }, waitUntil: (p) => (waited = p) });
  await waited;
  assert.ok(closed);
  assert.deepEqual(opened, ["/?item=a1"]);
  // fetch: an API call is not answered by the worker at all
  let responded = false;
  listeners.fetch({ request: { url: "http://127.0.0.1:1/v1/state", method: "GET", mode: "cors" }, respondWith: () => (responded = true) });
  assert.equal(responded, false);
});

// ---- the store -------------------------------------------------------------------------------------------------------

await test("store: token and settings only, never message text; works with IndexedDB missing", async () => {
  assert.deepEqual(KEYS, ["token", "device", "settings", "lastSeen"]);
  const s = createStore(memoryBackend());
  await s.set("token", "t");
  assert.equal(await s.get("token"), "t");
  await assert.rejects(() => s.set("draft", "when is my standup"), /not something the app keeps/);
  await assert.rejects(() => s.set("messages", []), /not something the app keeps/);
  await s.clearAll();
  assert.equal(await s.get("token"), undefined);
  const { idbBackend } = await js("store.js");
  const bad = createStore(idbBackend(undefined)); // no indexedDB at all
  await bad.set("token", "x");
  assert.equal(await bad.get("token"), "x");
  const throwing = createStore({ get: async () => { throw new Error("blocked"); }, set: async () => { throw new Error("blocked"); }, del: async () => { throw new Error("blocked"); } });
  await throwing.set("token", "x");
  assert.equal(await throwing.get("token"), undefined);
});

// ---- pairing ---------------------------------------------------------------------------------------------------------

await test("pairing: a bad code says so and counts tries; five stop it; the right code gives a token that is kept", async () => {
  const { g, ctl, store, close } = await rig({ paired: false });
  await ctl.boot();
  assert.equal(ctl.ui.session, "unpaired");
  assert.equal(ctl.ui.hello.protocol, 1);
  let r = await ctl.pair("12", "iPhone");
  assert.equal(r.ok, false);
  assert.match(ctl.ui.pair.error, /8 letters and numbers/);
  r = await ctl.pair("AAAAAAAA", "iPhone");
  assert.equal(r.ok, false);
  assert.match(ctl.ui.pair.error, /isn't right\. 4 tries left/);
  for (let i = 0; i < 4; i++) await ctl.pair("AAAAAAAA", "iPhone");
  r = await ctl.pair(g.code, "iPhone");
  assert.equal(r.ok, false, "locked after five wrong tries, even with the right code");
  assert.match(ctl.ui.pair.error, /Too many tries/);
  await close();
  const t = await rig({ paired: false });
  await t.ctl.boot();
  const ok = await t.ctl.pair("k7qm-4d2x", "My iPhone");
  assert.equal(ok.ok, true);
  assert.equal(t.ctl.ui.session, "allow");
  assert.ok((await t.store.get("token")).length >= 32, "token kept");
  assert.deepEqual((await t.store.get("device")).name, "My iPhone");
  const again = await t.ctl.pair(t.g.code, "x");
  assert.equal(again.ok, false, "a code works once");
  await t.close();
});

await test("pairing: the laptop's no is shown in words; nothing is kept", async () => {
  const { g, ctl, store, close } = await rig({ paired: false });
  await mockCall(g, "/__mock/pair-decision?decision=no");
  await ctl.boot();
  const r = await ctl.pair(g.code, "iPhone");
  assert.equal(r.ok, false);
  assert.equal(ctl.ui.pair.error, "Your laptop said no.");
  assert.equal(await store.get("token"), undefined);
  await close();
});

await test("pairing: the name is chosen after the yes and renames this phone", async () => {
  const { g, ctl, close } = await rig({ paired: false });
  await ctl.boot();
  await ctl.pair(g.code, "iPhone");
  await ctl.finishSetup("Alex's iPhone");
  assert.equal(ctl.ui.session, "ready");
  assert.equal(ctl.ui.device.name, "Alex's iPhone");
  assert.equal((await mockState(g)).devices[0].name, "Alex's iPhone");
  await close();
});

// ---- ops: Idempotency-Key ---------------------------------------------------------------------------------------------

await test("an op carries an Idempotency-Key; a retry after a dropped reply reuses it and the op runs once", async () => {
  let dropped = 0;
  const keys = [];
  const wrap = (real) => async (url, init) => {
    const res = await real(url, init);
    if (String(url).endsWith("/v1/op")) {
      keys.push(init.headers["Idempotency-Key"]);
      if (dropped++ === 0) {
        await res.arrayBuffer();
        throw new TypeError("fetch failed"); // the reply was lost on the way back
      }
    }
    return res;
  };
  const { g, ctl, close } = await rig({ fetchWrap: wrap });
  const r = await ctl.api.op("set_todo_status", { todo: 42, status: "done" });
  assert.equal(r.ok, true);
  assert.equal(keys.length, 2);
  assert.ok(keys[0] && keys[0] === keys[1], "the same key twice");
  const st = await mockState(g);
  assert.equal(st.executed.set_todo_status, 1, "executed once");
  assert.equal(st.stats.replays, 1);
  await close();
});

await test("an op that can't get through is not queued: it throws, and nothing runs later", async () => {
  const { g, ctl, close } = await rig();
  await mockCall(g, "/__mock/asleep?mode=drop");
  await assert.rejects(() => ctl.api.op("set_todo_status", { todo: 1, status: "done" }, { retries: 1 }), (e) => e instanceof ReachError && e.kind === "unreachable");
  await mockCall(g, "/__mock/awake");
  await sleep(30);
  assert.equal((await mockState(g)).executed.set_todo_status, undefined);
  await close();
});

await test("each op call gets its own key, and the Bearer token, Origin and Host are what the gateway checks", async () => {
  const seen = [];
  const { g, ctl, close } = await rig({ fetchWrap: (real) => async (url, init) => (seen.push({ url: String(url), init }), real(url, init)) });
  await ctl.api.op("list_todos");
  await ctl.api.op("list_todos");
  const ops = seen.filter((s) => s.url.endsWith("/v1/op"));
  assert.notEqual(ops[0].init.headers["Idempotency-Key"], ops[1].init.headers["Idempotency-Key"]);
  assert.match(ops[0].init.headers.Authorization, /^Bearer [0-9a-f]{64}$/);
  // a forged Origin and a foreign Host are refused by the (mock) gateway
  const token = ctl.api.token;
  let r = await fetch(`${g.origin}/v1/op`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json", Origin: "https://evil.example" }, body: JSON.stringify({ op: "list_todos" }) });
  assert.equal(r.status, 403);
  const hostStatus = await new Promise((resolve, reject) => {
    const req = httpRequest({ host: "127.0.0.1", port: g.port, path: "/v1/state", headers: { Authorization: `Bearer ${token}`, Host: "evil.example" } }, (res) => (res.resume(), resolve(res.statusCode)));
    req.on("error", reject);
    req.end();
  });
  assert.equal(hostStatus, 421, "DNS rebinding: a Host that isn't this laptop's name");
  r = await fetch(`${g.origin}/v1/state`);
  assert.equal(r.status, 401);
  await close();
});

await test("errors come as a code from the closed set plus words, and the app shows the daemon's words", async () => {
  const { ctl, close } = await rig();
  const closed = ["bad_request", "unknown_op", "not_ready", "cancelled", "not_found", "forbidden", "io", "busy", "internal"];
  for (const code of closed) {
    const r = await ctl.api.op("demo_error", { code, message: `Words for ${code}.` });
    assert.equal(r.ok, false);
    assert.equal(r.error.code, code);
    assert.equal(r.error.message, `Words for ${code}.`);
  }
  const r = await ctl.runOp("demo_error", { code: "busy", message: "She's busy with something else." });
  assert.equal(r.ok, false);
  assert.equal(ctl.ui.toast.text, "She's busy with something else.");
  assert.equal(ctl.ui.toast.tone, "danger");
  await close();
});

// ---- the verdict table -----------------------------------------------------------------------------------------------

await test("the verdict table maps ops to allow, tap, slide, laptop and defaults to laptop", async () => {
  const { ctl, close } = await rig();
  await ctl.boot();
  const h = ctl.hello;
  assert.equal(V.opVerdict(h, "list_todos"), "allow");
  assert.equal(V.opVerdict(h, "compose_mail"), "tap");
  assert.equal(V.opVerdict(h, "t3_pr_merge"), "slide");
  assert.equal(V.opVerdict(h, "hands_shell"), "laptop");
  assert.equal(V.opVerdict(h, "something_new_nobody_listed"), "laptop", "default-deny");
  assert.equal(V.opVerdict(null, "list_todos"), "laptop");
  assert.deepEqual(V.groupsForDisplay(h).map((g) => g.verdict), ["allow", "tap", "slide", "laptop"]);
  assert.equal(V.greyed(h, "hands_shell"), true);
  assert.equal(V.greyed(h, "list_todos"), false);
  await close();
});

await test("the slide rule: the stricter of the preview, the table and the irreversible list wins", () => {
  const hello = { verdicts: [{ verdict: "tap", ops: ["compose_mail", "t3_pr_merge"] }, { verdict: "slide", ops: ["jira_delete_issue"] }, { verdict: "laptop", ops: ["hands_shell"] }] };
  assert.equal(V.confirmMode({ verdict: "tap", op: "compose_mail" }, hello), "tap");
  assert.equal(V.confirmMode({ verdict: "slide", op: "compose_mail" }, hello), "slide", "the daemon said slide");
  assert.equal(V.confirmMode({ verdict: "tap", op: "jira_delete_issue" }, hello), "slide", "the table said slide");
  assert.equal(V.confirmMode({ verdict: "tap", op: "t3_pr_merge" }, hello), "slide", "a merge is irreversible whatever the preview says");
  for (const op of ["t3_pr_merge", "jira_delete_issue", "jira_delete_comment", "jira_release_version", "t3_project_remove", "t3_connect", "slack_delete_message"]) {
    assert.equal(V.confirmMode({ verdict: "tap", op }, { verdicts: [] }), "slide", op);
  }
  assert.equal(V.confirmMode({ verdict: "tap", op: "compose_mail" }, { verdicts: [] }), "tap");
  assert.equal(V.confirmMode({ verdict: "tap", op: "hands_shell" }, hello), "laptop");
  assert.equal(V.confirmMode({ op: "unknown_to_the_table" }, hello), "tap", "a preview the daemon sent is allowed, however it is listed");
  assert.equal(V.confirmMode({ verdict: "weird" }, hello), "laptop", "an unknown verdict is default-deny");
});

await test("refusals are words: needs_laptop, asleep, paused, busy, gone", () => {
  assert.equal(V.refusal({ code: "forbidden", reason: "needs_laptop" }).title, "That needs your laptop.");
  assert.equal(V.refusal({ code: "forbidden", reason: "needs_laptop", message: "That needs your laptop. I can change the system only from there." }).kind, "laptop");
  assert.equal(V.refusal({ code: "not_ready", reason: "asleep" }).kind, "asleep");
  assert.equal(V.refusal({ code: "forbidden", reason: "paused" }).kind, "paused");
  assert.equal(V.refusal({ code: "busy" }).kind, "busy");
  assert.equal(V.refusal({ code: "not_found" }).kind, "gone");
  assert.ok(V.refusal({ code: "internal" }).title.length > 5);
  assert.ok(!/error|code|forbidden/i.test(V.refusal({ code: "forbidden", reason: "needs_laptop" }).title));
});

// ---- the stream ------------------------------------------------------------------------------------------------------

await test("SSE parser: events across chunk boundaries, multi-line data, comments, CRLF, ids", () => {
  const p = createParser();
  const out = [];
  const feed = (s) => out.push(...p.push(s));
  feed("retry: 2000\n\nid: 7\nevent: assist");
  feed("ant\ndata: {\"a\":1,\n");
  feed("data: \"b\":2}\n\n:ping\n\nid: 8\r\ndata: {\"x\":1}\r\n\r\n");
  const evs = out.filter((e) => e.comment === undefined);
  assert.equal(evs.length, 2);
  assert.deepEqual(evs[0], { id: "7", event: "assistant", data: '{"a":1,\n"b":2}' });
  assert.equal(JSON.parse(evs[0].data).b, 2);
  assert.deepEqual(evs[1], { id: "8", event: "message", data: '{"x":1}' });
  assert.ok(out.some((e) => e.comment === "ping"));
});

await test("the stream resumes by Last-Event-ID after a drop: what was missed arrives once, in order", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  g.emit("assistant", { kind: "turn", topic: 1, turn: 500, heard: "one", source: "typed" });
  await until(() => ctl.model.data.turns[500], "turn 500");
  const lastBefore = ctl.stream.lastId;
  assert.ok(lastBefore);
  g.killStreams();
  await until(() => ctl.ui.conn !== "online" || true, "drop noticed");
  // while it is gone, the laptop says more
  g.emit("assistant", { kind: "say", topic: 1, turn: 500, text: "Two things.", done: true });
  g.emit("assistant", { kind: "turn", topic: 1, turn: 501, heard: "two", source: "typed" });
  await until(() => ctl.model.data.turns[501], "replayed turn 501");
  assert.equal(ctl.model.data.turns[500].said, "Two things.");
  const t = ctl.model.data.topics.find((x) => x.id === 1);
  assert.equal(t.turns.filter((id) => id === 500).length, 1, "no duplicate card");
  assert.equal(t.turns.filter((id) => id === 501).length, 1);
  assert.ok((await mockState(g)).stats.resyncs === 0);
  await close();
});

await test("a phone further behind than the last 200 events gets a resync and reloads /v1/state", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  g.killStreams();
  for (let i = 0; i < 260; i++) g.emit("assistant", { kind: "topic", topic: { id: 2000 + i, title: `t${i}` } });
  ctl.stream.reconnectNow();
  await until(async () => (await mockState(g)).stats.resyncs >= 1, "resync");
  await until(() => ctl.model.data.topics.length > 200, "state reloaded");
  assert.equal(ctl.model.data.stale, false);
  assert.equal(String(ctl.stream.lastId), String((await mockState(g)).lastEvent), "resumes from the state's own event");
  await close();
});

await test("when the page comes back to the front (visibilitychange) the stream reconnects at once", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  const before = (await mockState(g)).streams;
  g.killStreams(); // iOS suspended the page and the connection died
  g.emit("assistant", { kind: "turn", topic: 1, turn: 600, heard: "while away", source: "typed" });
  ctl.onVisible();
  await until(() => ctl.model.data.turns[600], "caught up");
  assert.equal(before, 1);
  await until(async () => (await mockState(g)).streams === 1, "one stream again");
  await close();
});

await test("a single stream per device: a new one replaces the old", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  ctl.stream.reconnectNow();
  ctl.stream.reconnectNow();
  await sleep(60);
  assert.equal((await mockState(g)).streams, 1);
  await close();
});

// ---- the deck model --------------------------------------------------------------------------------------------------

await test("a request starts in no topic and its card follows the turn into the topic she names", () => {
  const m = createModel();
  const local = m.startLocal({ text: "what's on my plate today?" });
  m.adopt(local, "p7", undefined);
  assert.ok(m.topic("local"), "a placeholder holds it until she names the topic");
  m.apply({ id: 1, event: "assistant", data: { kind: "topic", topic: { id: 5, title: "Today" } } });
  m.apply({ id: 2, event: "assistant", data: { kind: "turn", topic: 5, turn: "p7", heard: "what's on my plate today?", source: "phone" } });
  assert.deepEqual(m.topic(5).turns, ["p7"]);
  assert.equal(m.topic("local"), undefined, "the placeholder goes");
  assert.equal(m.data.activeTopic, 5, "the view follows the request to its topic");
  assert.equal(m.data.turns.p7.topic, 5);
  m.apply({ id: 3, event: "assistant", data: { kind: "say", topic: 5, turn: "p7", text: "Three open.", done: true } });
  assert.equal(m.deck(5).cards[0].said, "Three open.");
});

await test("a yes on a preview carries the gesture, so the daemon can refuse a tap on what needs a slide", async () => {
  const sent = [];
  const { ctl, close } = await rig({ scenario: "slide", fetchWrap: (f) => (u, i) => { if (String(u).endsWith("/v1/op")) sent.push(JSON.parse(i.body)); return f(u, i); } });
  await ctl.boot();
  await until(() => ctl.model.previewById(9), "preview 9");
  await ctl.answerPreview(ctl.model.previewById(9), "yes", "slide");
  assert.equal(sent.find((b) => b.op === "pending_confirm").params.gesture, "slide");
  await close();
});

await test("model: a request's states in order, her words typed in, a card and a receipt", () => {
  const m = createModel();
  const a = (id, kind, extra) => m.apply({ id: String(id), event: "assistant", data: { kind, topic: 1, turn: 10, ...extra } });
  a(1, "turn", { heard: "move AD-2340 to done", source: "phone" });
  assert.equal(m.data.turns[10].phase, "working");
  a(2, "hearing", {});
  assert.equal(m.data.turns[10].phase, "hearing");
  a(3, "step", { n: 0, text: "Asking Jira" });
  assert.deepEqual(m.data.turns[10].steps, [{ n: 0, text: "Asking Jira", ms: null, done: false }]);
  a(4, "step", { n: 0, text: "Asked Jira", ms: 1400, done: true });
  assert.equal(m.data.turns[10].steps.length, 1, "a step updates in place");
  a(5, "say", { text: "Moving", done: false });
  assert.equal(m.data.turns[10].phase, "saying");
  a(6, "say", { text: "Moving it. Done.", done: true });
  assert.equal(m.data.turns[10].said, "Moving it. Done.");
  assert.equal(m.data.turns[10].phase, "done");
  a(7, "receipt", { receipt: { id: "r1", title: "Moved AD-2340 to Done", action: { label: "Move back", op: "jira_move", params: {} } } });
  assert.equal(m.data.turns[10].receipts[0].action.label, "Move back");
  a(8, "end", {});
  assert.ok(m.data.turns[10].steps.every((s) => s.done));
});

await test("model: events are applied by id, so a replay changes nothing", () => {
  const m = createModel();
  const ev = { id: "5", event: "assistant", data: { kind: "turn", topic: 1, turn: 1, heard: "x", source: "typed" } };
  assert.equal(m.apply(ev), true);
  assert.equal(m.apply(ev), false);
  assert.equal(m.apply({ ...ev, id: "4" }), false);
  assert.equal(m.data.topics[0].turns.length, 1);
});

await test("model: a card made here is replaced by the real one, whichever arrives first", () => {
  const m = createModel();
  m.ensureTopic(1, "Jira");
  const local = m.startLocal({ text: "hello", topicId: 1 });
  assert.equal(m.deck(1).total, 1);
  m.apply({ id: "1", event: "assistant", data: { kind: "turn", topic: 1, turn: 77, heard: "hello", source: "phone" } });
  m.adopt(local, 77, 1); // the events were first
  assert.equal(m.deck(1).total, 1);
  assert.equal(m.data.turns[77].heard, "hello");
  const local2 = m.startLocal({ text: "again", topicId: 1 });
  m.adopt(local2, 78, 1); // the reply was first
  m.apply({ id: "2", event: "assistant", data: { kind: "say", topic: 1, turn: 78, text: "ok", done: true } });
  assert.equal(m.deck(1).total, 2);
  assert.equal(m.data.turns[78].said, "ok");
});

await test("model: the deck keeps the newest card in front, flips back, and a new card comes to the front", () => {
  const m = createModel();
  m.load({ topics: [{ id: 1, title: "Jira", turns: [1, 2, 3, 4, 5].map((id) => ({ id, heard: `q${id}`, said: `a${id}`, phase: "done" })) }] });
  let d = m.deck(1);
  assert.equal(d.total, 5);
  assert.equal(d.index, 4);
  m.flip(1, -1);
  m.flip(1, -1);
  assert.equal(m.deck(1).index, 2);
  m.flip(1, -9);
  assert.equal(m.deck(1).index, 0);
  m.flip(1, +9);
  assert.equal(m.deck(1).index, 4);
  m.flipTo(1, 1);
  assert.equal(m.deck(1).index, 1);
  m.apply({ id: "9", event: "assistant", data: { kind: "turn", topic: 1, turn: 6, heard: "new", source: "typed" } });
  d = m.deck(1);
  assert.equal(d.index, 5, "the new card comes to the front");
  assert.equal(d.total, 6);
});

await test("model: previews waiting, claimed once: a pending event clears them and their Inbox row", () => {
  const m = createModel();
  m.apply({ id: "1", event: "assistant", data: { kind: "preview", topic: 1, turn: 5, preview: { id: 7, op: "compose_mail", summary: "Send the mail" } } });
  assert.ok(m.previewById(7));
  assert.equal(m.inbox().count, 1);
  m.apply({ id: "2", event: "pending", data: { id: 7, state: "confirmed" } });
  assert.equal(m.previewById(7), null);
  assert.equal(m.inbox().count, 0);
  // an op's preview with no turn is kept too
  m.apply({ id: "3", event: "assistant", data: { kind: "preview", preview: { id: 8, op: "t3_pr_merge", summary: "Merge" } } });
  assert.ok(m.previewById(8));
});

await test("model: the Inbox lists what needs you newest first and what finished apart", () => {
  const m = createModel({ now: () => 1000 });
  m.load({
    attention: [
      { id: "a", kind: "ask", title: "old", at: 1 },
      { id: "b", kind: "question", title: "new", at: 5 },
      { id: "c", kind: "done", title: "done", at: 3 },
      { id: "d", kind: "news", title: "news", at: 4 },
    ],
    previews: [{ id: 3, op: "compose_mail", summary: "mail", at: 9 }],
  });
  const ib = m.inbox();
  assert.deepEqual(ib.needs.map((x) => x.id), ["preview-3", "b", "a"]);
  assert.deepEqual(ib.done.map((x) => x.id), ["d", "c"]);
  assert.equal(ib.count, 3);
});

// ---- through the controller: requests, previews, slide, refusals ------------------------------------------------------

await test("a typed request: a card at once, then her steps, her words, the card and the receipts from the stream", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  const r = await ctl.ask("what's on my plate today?");
  assert.equal(r.sent, true);
  const front = () => ctl.model.deck().cards[ctl.model.deck().index];
  await until(() => front() && front().phase === "done" && front().blocks.length, "the answer");
  assert.equal(front().said, "Two meetings, five Jira tasks open and one of them overdue.");
  assert.equal(front().heard, "what's on my plate today?");
  assert.equal(front().steps[0].text, "Checked Jira and your calendar");
  assert.equal(front().blocks[0].rows.length, 3);
  assert.equal(ctl.composer.state.draft, "");
  // receipts with Move back and Edit
  await ctl.ask("move AD-2340 to done and tell Robin on Slack the links are fixed");
  await until(() => Object.values(ctl.model.data.turns).some((t) => t.receipts.length === 3), "receipts");
  const turn = Object.values(ctl.model.data.turns).find((t) => t.receipts.length === 3);
  assert.deepEqual(turn.receipts.map((x) => x.action.label), ["Move back", "Edit", "Open"]);
  const back = await ctl.press(turn.receipts[0].action);
  assert.equal(back.ok, true);
  assert.equal((await mockState(g)).executed.jira_move, 1);
  assert.match(ctl.ui.toast.text, /Moved AD-2340/);
  await close();
});

await test("undo (V6): a local change from the app puts Undo on its toast, a receipt's button undoes once and then is gone", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  const r = await ctl.press({ label: "Done", op: "set_todo_status", params: { todo: 30, status: "done" } });
  assert.equal(r.ok, true);
  assert.equal(ctl.ui.toast.text, "Marked it done.");
  assert.equal(ctl.ui.toast.undo.op, "set_todo_status");
  assert.deepEqual(ctl.ui.toast.undo.params, { todo: 30, status: "open" });
  // Pressing the toast's Undo is an ordinary op: the todo is open again.
  const back = await ctl.press(ctl.ui.toast.undo);
  assert.equal(back.ok, true);
  assert.equal((await mockState(g)).executed.set_todo_status, 2);
  // A receipt's own button (the turn's changes): once, then no button.
  const m = ctl.model;
  m.apply({ id: 9001, event: "assistant", data: { kind: "turn", topic: 7, turn: 301, heard: "mark it done", source: "phone" } });
  m.apply({ id: 9002, event: "assistant", data: { kind: "receipt", topic: 7, turn: 301, receipt: { id: "r-301-0", title: "Marked it done", detail: "the todo back to open", action: { label: "Undo", op: "assistant_undo", params: { turn: 301 } } } } });
  const t = Object.values(m.data.turns).find((x) => x.id === 301);
  assert.equal(t.receipts[0].action.label, "Undo");
  const u = await ctl.press(t.receipts[0].action);
  assert.equal(u.ok, true);
  assert.equal(t.receipts[0].action, undefined, "the button is gone once it has been pressed");
  assert.equal((await mockState(g)).executed.assistant_undo, 1);
  await close();
});

await test("a preview needs a tap: Yes runs the confirm op once; a second Yes finds it already done", async () => {
  const { g, ctl, close } = await rig({ scenario: "confirm" });
  await ctl.boot();
  await until(() => ctl.model.previewById(7), "preview 7");
  const p = ctl.model.previewById(7);
  assert.equal(ctl.modeFor(p), "tap");
  assert.ok(ctl.openPreview(7));
  assert.deepEqual(ctl.ui.sheet, { type: "preview", id: 7 });
  const r = await ctl.answerPreview(p, "yes", "tap");
  assert.equal(r.ok, true);
  assert.equal(ctl.ui.sheet, null);
  assert.equal((await mockState(g)).executed.compose_mail, 1, "exactly one mail");
  await until(() => !ctl.model.previewById(7), "cleared by the pending event");
  const again = await ctl.answerPreview(p, "yes", "tap");
  assert.equal(again.ok, false);
  assert.equal(again.error.code, "not_found");
  assert.equal((await mockState(g)).executed.compose_mail, 1, "still one");
  assert.ok(Object.values(ctl.model.data.turns).find((t) => t.id === 303).receipts.length >= 1, "a receipt under the turn");
  await close();
});

await test("No drops the preview; a spoken or typed 'yes' is only a request, never a confirm", async () => {
  const { g, ctl, close } = await rig({ scenario: "confirm" });
  await ctl.boot();
  await until(() => ctl.model.previewById(7), "preview 7");
  const r = await ctl.ask("yes, send it");
  assert.equal(r.sent, true);
  await sleep(30);
  assert.ok(ctl.model.previewById(7), "a request that says yes does not confirm");
  assert.equal((await mockState(g)).executed.compose_mail, undefined);
  const no = await ctl.answerPreview(ctl.model.previewById(7), "no");
  assert.equal(no.ok, true);
  assert.equal((await mockState(g)).executed.compose_mail, undefined, "nothing sent");
  await close();
});

await test("the slide rule: a merge is not confirmed by a tap, only by a slide", async () => {
  const { g, ctl, close } = await rig({ scenario: "slide" });
  await ctl.boot();
  await until(() => ctl.model.previewById(9), "preview 9");
  const p = ctl.model.previewById(9);
  assert.equal(ctl.modeFor(p), "slide");
  const tap = await ctl.answerPreview(p, "yes", "tap");
  assert.equal(tap.ok, false);
  assert.equal(tap.error.reason, "needs_slide");
  assert.equal((await mockState(g)).executed.t3_pr_merge, undefined, "a tap ran nothing");
  const no = await ctl.answerPreview({ ...p, id: 99, no: { op: "pending_discard", params: { action: 99 } } }, "no", "tap");
  assert.equal(no.ok, false, "that preview doesn't exist: nothing to discard");
  const slide = await ctl.answerPreview(p, "yes", "slide");
  assert.equal(slide.ok, true);
  assert.equal((await mockState(g)).executed.t3_pr_merge, 1);
  // even a tap-labelled preview of an irreversible op is a slide
  const sneaky = { id: 5, op: "jira_delete_issue", verdict: "tap", yes: { op: "pending_confirm", params: { action: 5 } }, no: { op: "pending_discard", params: { action: 5 } } };
  assert.equal(ctl.modeFor(sneaky), "slide");
  assert.equal((await ctl.answerPreview(sneaky, "yes", "tap")).error.reason, "needs_slide");
  await close();
});

await test("an op the verdict table marks laptop is refused in words, with nothing run and no silent failure", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  const r = await ctl.runOp("hands_shell", { cmd: "systemctl restart bluetooth" });
  assert.equal(r.ok, false);
  assert.equal(r.error.reason, "needs_laptop");
  assert.equal(ctl.ui.refusal.kind, "laptop");
  assert.match(ctl.ui.refusal.title, /That needs your laptop/);
  assert.equal(ctl.ui.toast, null, "shown as the refusal card, not a toast");
  assert.equal((await mockState(g)).executed.hands_shell, undefined);
  // a typed request she can't do from here arrives as a refusal on its card, in words
  await until(() => ctl.ui.conn === "online", "online");
  await ctl.ask("restart bluetooth and clean up the old build folders");
  await until(() => Object.values(ctl.model.data.turns).some((t) => t.error && t.error.reason === "needs_laptop"), "refusal card");
  const t = Object.values(ctl.model.data.turns).find((x) => x.error && x.error.reason === "needs_laptop");
  assert.equal(t.phase, "error");
  assert.match(t.error.message, /That needs your laptop/);
  assert.match(t.error.detail, /Nothing ran/);
  // a preview for a laptop op is refused the same way, never offered a confirm
  const hands = { id: 1, op: "hands_shell", verdict: "tap", yes: { op: "pending_confirm", params: { action: 1 } } };
  assert.equal(ctl.modeFor(hands), "laptop");
  const rr = await ctl.answerPreview(hands, "yes", "tap");
  assert.equal(rr.ok, false);
  assert.equal(rr.error.reason, "needs_laptop");
  await close();
});

await test("an unknown op is unknown_op in words, not a crash; a button with an op calls it with its params", async () => {
  const { g, ctl, close } = await rig({ scenario: "inbox" });
  await ctl.boot();
  const bad = await ctl.runOp("no_such_op");
  assert.equal(bad.error.code, "unknown_op");
  assert.match(ctl.ui.toast.text, /don't know how/);
  await until(() => Object.keys(ctl.model.data.attention).length === 4, "inbox");
  const q = ctl.model.data.attention.a1;
  const yes = q.buttons.find((b) => b.role === "yes");
  const r = await ctl.press(yes);
  assert.equal(r.ok, true);
  assert.equal((await mockState(g)).executed.routine_answer, 1);
  await until(() => !ctl.model.data.attention.a1, "cleared on the phone too");
  assert.equal(ctl.model.inbox().count, 2);
  await close();
});

await test("opened from a notification: the id is the only thing taken from the link; the content is fetched now", async () => {
  const seen = [];
  const { ctl, close } = await rig({
    scenario: "inbox",
    env: { location: { search: "?item=a1&title=%3Cscript%3E&body=pwned", pathname: "/" }, history: { replaceState: () => seen.push("cleaned") } },
    fetchWrap: (real) => async (url, init) => (seen.push(String(url)), real(url, init)),
  });
  await ctl.boot();
  await until(() => ctl.ui.item && !ctl.ui.item.loading, "item");
  assert.equal(ctl.ui.screen.name, "item");
  assert.ok(seen.some((u) => u.endsWith("/v1/item/a1")));
  assert.ok(seen.includes("cleaned"), "the query is removed from the address");
  assert.match(ctl.ui.item.item.headline, /Shall I reply with the payouts FAQ/);
  assert.ok(!JSON.stringify(ctl.ui.item).includes("pwned") && !JSON.stringify(ctl.ui.item).includes("script"));
  await ctl.openItem("../../etc/passwd");
  assert.equal(ctl.ui.item.id, "a1", "a bad id is ignored");
  await ctl.openItem("gone");
  assert.match(ctl.ui.item.error, /already been dealt with/);
  await close();
});

await test("off the tailnet, an opened notification says how to read more", async () => {
  const { g, ctl, close } = await rig({ scenario: "inbox" });
  await ctl.boot();
  await mockCall(g, "/__mock/asleep?mode=drop");
  await ctl.openItem("a1");
  assert.equal(ctl.ui.item.error, "Connect to Tailscale to read more.");
  await close();
});

// ---- away, asleep, offline -------------------------------------------------------------------------------------------

await test("laptop asleep or phone off the tailnet: the draft is kept, nothing is sent or queued silently", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  await mockCall(g, "/__mock/asleep?mode=drop");
  await until(() => ctl.ui.conn === "unreachable", "unreachable");
  const turnsBefore = (await mockState(g)).executed.turn || 0;
  const r = await ctl.ask("when is my standup");
  assert.equal(r.sent, false);
  assert.equal(r.reason, "away");
  assert.match(ctl.ui.toast.text, /Nothing is sent until your laptop is back/);
  assert.equal(ctl.composer.state.draft, "when is my standup", "the draft is kept");
  assert.equal(ctl.composer.state.sendWhenBack, false, "off unless the person turns it on");
  await mockCall(g, "/__mock/awake");
  ctl.onVisible();
  await until(() => ctl.ui.conn === "online", "back");
  await sleep(60);
  assert.equal((await mockState(g)).executed.turn || 0, turnsBefore, "it was not sent behind their back");
  assert.equal(ctl.composer.state.draft, "when is my standup", "still waiting for them");
  await close();
});

await test("'Send when it's back' is explicit, runs when the laptop returns, and says how late", async () => {
  let t = 1_000_000;
  const g = await startMock({ speed: 0, pingMs: 60_000 });
  const store = createStore(memoryBackend());
  const p = await mockCall(g, "/__mock/pair-now");
  await store.set("token", p.token);
  const ctl = createController({ fetch: globalThis.fetch.bind(globalThis), base: g.origin, store, sleepFn: quick, now: () => t });
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  await mockCall(g, "/__mock/asleep?mode=drop");
  await until(() => ctl.ui.conn === "unreachable", "unreachable");
  ctl.composer.setDraft("when is my standup");
  ctl.composer.setSendWhenBack(true);
  t += 12 * 60_000;
  await mockCall(g, "/__mock/awake");
  ctl.onVisible();
  await until(() => ctl.ui.toast && /late/.test(ctl.ui.toast.text), "sent late");
  assert.equal(ctl.ui.toast.text, "Sent 12 min late.");
  assert.equal(ctl.composer.state.draft, "");
  await until(async () => ((await mockState(g)).executed.turn || 0) >= 1, "it ran");
  ctl.stream.stop();
  await g.close();
});

await test("laptop asleep as the gateway says it (503 with words) and a stopped gateway (502) are told apart", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  await mockCall(g, "/__mock/asleep?mode=json");
  const r = await ctl.api.op("list_todos").catch((e) => e);
  assert.equal(r.ok, false);
  assert.equal(V.refusal(r.error).kind, "asleep");
  assert.equal(V.refusal(r.error).title, "Your laptop is asleep.");
  await mockCall(g, "/__mock/asleep?mode=gateway");
  const e = await ctl.api.op("list_todos", {}, { retries: 0 }).catch((x) => x);
  assert.ok(e instanceof ReachError);
  assert.equal(e.kind, "gateway_down");
  ctl.stream.reconnectNow();
  await until(() => ctl.ui.conn === "gateway_down", "gateway_down");
  await mockCall(g, "/__mock/awake");
  await close();
});

await test("the laptop's own presence event: asleep and back", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  await mockCall(g, "/__mock/presence?laptop=asleep");
  await until(() => ctl.ui.conn === "asleep", "asleep");
  await mockCall(g, "/__mock/presence?laptop=online");
  await until(() => ctl.ui.conn === "online", "online again");
  await close();
});

await test("removed from the laptop: the next call is a 401, the app forgets the token and says so", async () => {
  const { g, ctl, store, close } = await rig();
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  assert.ok(await store.get("token"));
  // the laptop removes this device (the phone's own call does the same thing)
  const st = await mockState(g);
  assert.equal(st.devices.length, 1);
  await ctl.api.op("phone_revoke", { device: "self" });
  const r = await ctl.api.state().catch((e) => e);
  assert.ok(r instanceof ReachError && r.kind === "revoked");
  await until(() => ctl.ui.session === "unpaired", "unpaired");
  assert.equal(ctl.ui.notice, "This phone was removed.");
  assert.equal(await store.get("token"), undefined);
  assert.equal(await store.get("device"), undefined);
  assert.equal(ctl.model.data.topics.length, 0, "nothing of hers kept in memory either");
  await close();
});

await test("a phone can remove only itself, from Settings", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  const other = await ctl.api.op("phone_revoke", { device: "d-sc" });
  assert.equal(other.ok, false);
  assert.equal(other.error.reason, "self_only");
  await ctl.revokeSelf();
  assert.equal(ctl.ui.session, "unpaired");
  assert.equal((await mockState(g)).devices.length, 0);
  await close();
});

// ---- settings and push -----------------------------------------------------------------------------------------------

await test("settings call the ops the plan names; a refused change goes back to what it was", async () => {
  const { g, ctl, close } = await rig();
  await ctl.boot();
  await until(() => ctl.model.data.settings, "settings");
  assert.equal(ctl.model.data.settings.notify.news, false);
  const r = await ctl.setSetting("notify.news", true);
  assert.equal(r.ok, true);
  assert.equal(ctl.model.data.settings.notify.news, true);
  assert.equal((await mockState(g)).executed.phone_set, 1);
  await ctl.setSetting("quiet", { on: false, from: "22:00", to: "07:00" });
  assert.equal(ctl.model.data.settings.quiet.on, false);
  await ctl.setSetting("push_detail", "generic");
  assert.equal(ctl.model.data.settings.push_detail, "generic");
  const bad = await ctl.setSetting("not.a.setting", true);
  assert.equal(bad.ok, false);
  assert.equal(ctl.model.data.settings.notify.news, true, "unchanged by the refused one");
  await close();
});

await test("push: the permission is asked only inside enable(), from a tap; needs the Home Screen on iOS", async () => {
  const requested = [];
  const subs = [];
  const mk = (over) => ({
    Notification: { permission: "default", requestPermission: async () => (requested.push(1), "granted") },
    hasPushManager: true,
    standalone: true,
    isIOS: true,
    registration: async () => ({ pushManager: { getSubscription: async () => null, subscribe: async (o) => (subs.push(o), { toJSON: () => ({ endpoint: "https://web.push.apple.com/abc", keys: { p256dh: "k", auth: "a" } }) }) } }),
    ...over,
  });
  assert.equal(pushState(mk({ standalone: false })), "needs_install");
  assert.equal(pushState(mk({ Notification: undefined, standalone: false })), "needs_install", "Safari in a tab has no Notification at all");
  assert.equal(pushState(mk({ Notification: undefined })), "unsupported", "an installed app on an iOS too old for push");
  assert.equal(pushState(mk({ Notification: undefined, isIOS: false, standalone: false })), "unsupported");
  assert.equal(pushState(mk({ Notification: { permission: "denied" } })), "denied");
  assert.equal(pushState(mk()), "default");
  const { g, ctl, close } = await rig({ env: mk() });
  await ctl.boot();
  assert.equal(requested.length, 0, "never asked on load");
  const r = await ctl.enableNotifications();
  assert.equal(r.ok, true);
  assert.equal(requested.length, 1);
  assert.equal(subs.length, 1);
  assert.ok(subs[0].userVisibleOnly);
  assert.ok(subs[0].applicationServerKey instanceof Uint8Array && subs[0].applicationServerKey.length === 65);
  assert.equal((await mockState(g)).subscriptions, 1);
  const t = await ctl.sendTest();
  assert.equal(t.ok, true);
  assert.equal((await mockState(g)).pushes.length, 1);
  await close();
  const blocked = await rig({ env: mk({ standalone: false }) });
  await blocked.ctl.boot();
  const b = await blocked.ctl.enableNotifications();
  assert.equal(b.ok, false);
  assert.match(b.words, /Add Katniss to your Home Screen/);
  assert.equal(requested.length, 1, "not even asked outside the Home Screen app");
  await blocked.close();
  const denied = await enablePush({ env: mk({ Notification: { permission: "default", requestPermission: async () => "denied" } }), api: {}, vapidKey: "AAAA" });
  assert.equal(denied.ok, false);
  assert.match(denied.words, /blocked/);
  assert.deepEqual([...urlBase64ToUint8Array("AQID")], [1, 2, 3]);
});

await test("the shortcut's token comes from its own op, not the app's token", async () => {
  const { ctl, close } = await rig();
  await ctl.boot();
  const t = await ctl.shortcutToken();
  assert.ok(t && t !== ctl.api.token);
  await close();
});

// ---- voice -----------------------------------------------------------------------------------------------------------

await test("voice: a blocked or missing microphone says so in plain words", async () => {
  assert.equal(micError({ name: "NotAllowedError" }).code, "denied");
  assert.equal(micError({ name: "NotFoundError" }).code, "none");
  assert.equal(micError(new Error("x")).code, "failed");
  const mk = (mediaDevices) => createVoice({ api: {}, env: { mediaDevices } });
  const denied = mk({ getUserMedia: async () => { throw Object.assign(new Error("no"), { name: "NotAllowedError" }); } });
  let r = await denied.start();
  assert.equal(r.error.words, WORDS.denied);
  assert.match(r.error.words, /iOS Settings/);
  assert.equal(denied.state, "error");
  const none = mk(undefined);
  r = await none.start();
  assert.equal(r.error.code, "unsupported");
  assert.match(r.error.words, /keyboard's dictation key/);
  assert.ok(WORDS.denied.length > 20 && !/NotAllowed|exception|undefined/.test(JSON.stringify(WORDS)));
});

await test("voice: pressing with a blocked microphone toasts the words at once, never silently", async () => {
  const { ctl, close } = await rig({ env: { mediaDevices: { getUserMedia: async () => { throw Object.assign(new Error("no"), { name: "NotAllowedError" }); } } } });
  await ctl.boot();
  const r = await ctl.holdStart();
  assert.equal(r.error.code, "denied");
  assert.equal(ctl.ui.toast.tone, "danger");
  assert.match(ctl.ui.toast.text, /microphone is blocked/);
  await close();
});

function fakeAudio({ worklet = true, recorder = false } = {}) {
  const tracks = [{ stopped: false, enabled: true, readyState: "live", stop() { this.stopped = true; this.readyState = "ended"; } }];
  let asked = 0;
  const stream = { getTracks: () => tracks };
  let node;
  class Node {
    constructor() {
      this.port = { onmessage: null, postMessage: () => {} };
      node = this;
    }
    disconnect() {}
    connect() {}
  }
  class AC {
    constructor() {
      this.state = "running";
      this.audioWorklet = { addModule: async () => {} };
      this.destination = {};
    }
    createMediaStreamSource() { return { connect() {} }; }
    createGain() { return { gain: {}, connect() {} }; }
    close() { this.state = "closed"; }
  }
  const env = { mediaDevices: { getUserMedia: async () => (asked++, stream) }, workletUrl: "/js/pcm-worklet.js" };
  if (worklet) Object.assign(env, { AudioContext: AC, AudioWorkletNode: Node });
  if (recorder) {
    env.MediaRecorder = class {
      static isTypeSupported(m) { return m === "audio/mp4"; }
      constructor() { this.ondataavailable = null; this.onstop = null; }
      start() { this.started = true; setTimeout(() => this.ondataavailable && this.ondataavailable({ data: new Blob([new Uint8Array(900)]) }), 1); }
      stop() { setTimeout(() => this.onstop && this.onstop(), 1); }
    };
  }
  return { env, tracks, asked: () => asked, push: (samples) => node.port.onmessage({ data: { pcm: new Int16Array(samples).fill(1000).buffer, level: 0.1 } }) };
}

await test("voice: tap, speak, tap: 16 kHz PCM chunks reach the laptop in order, the mic is muted and kept warm, a turn comes back", async () => {
  const a = fakeAudio();
  const { g, ctl, close } = await rig({ env: a.env });
  await ctl.boot();
  await until(() => ctl.ui.conn === "online", "online");
  const s = await ctl.holdStart();
  assert.equal(s.ok, true);
  assert.equal(ctl.ui.voice.state, "listening");
  for (let i = 0; i < 3; i++) a.push(4000); // 250 ms each
  await sleep(60);
  await sleep(310);
  const r = await ctl.holdEnd();
  assert.ok(r.turn >= 1000, JSON.stringify(r));
  assert.equal(a.tracks[0].enabled, false, "muted after the recording: nothing is captured");
  assert.equal(a.tracks[0].stopped, false, "but kept, so the next tap does not ask iOS again");
  const st = await mockState(g);
  assert.equal(st.voices.length, 1);
  assert.equal(st.voices[0].mime, "audio/L16;rate=16000;channels=1");
  assert.equal(st.voices[0].bytes, 3 * 4000 * 2);
  assert.ok(st.voices[0].final);
  assert.deepEqual(st.voices[0].seqs, [...st.voices[0].seqs].sort((x, y) => x - y), "in order");
  await until(() => ctl.model.data.turns[r.turn] && ctl.model.data.turns[r.turn].said, "her answer to the voice request");
  assert.equal(ctl.model.data.turns[r.turn].heard, "when is my standup");
  assert.equal(Object.values(ctl.model.data.turns).filter((t) => t.local).length, 0, "no stray local card");
  await close();
});

await test("voice: cancel throws it away and tells the laptop; a too-short tap says so", async () => {
  const a = fakeAudio();
  const { g, ctl, close } = await rig({ env: a.env });
  await ctl.boot();
  await ctl.holdStart();
  a.push(4000);
  await sleep(20);
  await ctl.holdCancel();
  assert.equal(ctl.ui.voice.state, "idle");
  assert.equal(a.tracks[0].enabled, false, "muted, kept warm");
  assert.equal((await mockState(g)).voices.length, 0, "the laptop dropped what it had");
  const b = fakeAudio();
  const c2 = await rig({ env: b.env });
  await c2.ctl.boot();
  await c2.ctl.holdStart();
  const r = await c2.ctl.holdEnd();
  assert.equal(r.error.code, "short");
  assert.equal(c2.ctl.ui.toast.text, WORDS.short);
  await c2.close();
  await close();
});

await test("voice: iOS is asked once, not at every tap: the stream is kept muted, reused, and let go when the page is hidden", async () => {
  const a = fakeAudio();
  const { ctl, close } = await rig({ env: a.env });
  await ctl.boot();
  await ctl.holdStart();
  assert.equal(a.asked(), 1);
  assert.equal(a.tracks[0].enabled, true, "capturing while she listens");
  a.push(4000);
  await sleep(350);
  await ctl.holdEnd();
  assert.equal(a.tracks[0].enabled, false);
  await ctl.holdStart();
  assert.equal(a.asked(), 1, "the second tap did not ask again");
  assert.equal(a.tracks[0].enabled, true, "capturing again");
  await ctl.holdCancel();
  assert.equal(a.tracks[0].stopped, false, "still warm after a cancel");
  ctl.releaseMic();
  assert.equal(a.tracks[0].stopped, true, "hidden page: the microphone is let go");
  await ctl.holdStart();
  assert.equal(a.asked(), 2, "after being let go the next tap asks again");
  await ctl.holdCancel();
  ctl.releaseMic();
  await close();
});

await test("voice: the warm microphone is let go on its own after the idle time", async () => {
  const a = fakeAudio();
  const timers = [];
  const v = createVoice({ api: { voice: async () => ({ ok: true, turn: 1 }) }, env: a.env, makeId: () => "t1", setTimer: (fn, ms) => (timers.push({ fn, ms }), timers.length), clearTimer: () => {} });
  await v.start();
  await v.cancel();
  const warm = timers.filter((t) => t.ms === VOICE.warmMs);
  assert.equal(warm.length, 1, "a release is scheduled");
  assert.equal(a.tracks[0].stopped, false);
  warm[0].fn();
  assert.equal(a.tracks[0].stopped, true, "let go when the time is up");
  assert.equal(v.warm, false);
});

await test("voice: when the worklet can't run it falls back to MediaRecorder (audio/mp4)", async () => {
  const a = fakeAudio({ worklet: false, recorder: true });
  const { g, ctl, close } = await rig({ env: a.env });
  await ctl.boot();
  const s = await ctl.holdStart();
  assert.equal(s.ok, true);
  await sleep(340);
  const r = await ctl.holdEnd();
  assert.ok(r.turn, JSON.stringify(r));
  const st = await mockState(g);
  assert.equal(st.voices[0].mime, "audio/mp4");
  assert.ok(st.voices[0].bytes >= 900);
  await close();
});

await test("voice: a recording that can't be sent says so; the laptop being away is told as away", async () => {
  const a = fakeAudio();
  const { g, ctl, close } = await rig({ env: a.env });
  await ctl.boot();
  await ctl.holdStart();
  a.push(4000);
  await sleep(320);
  await mockCall(g, "/__mock/asleep?mode=drop");
  const r = await ctl.holdEnd();
  assert.ok(r.error);
  assert.equal(ctl.ui.toast.tone, "danger");
  assert.match(ctl.ui.toast.text, /Can't reach your laptop|couldn't send/i);
  await close();
});

await test("the worklet's resampler: 48 kHz in, 16 kHz out, the right length and level, no clipping artefacts", () => {
  const scope = { sampleRate: 48000 };
  vm.runInNewContext(`${readFileSync(path.join(PHONE, "js/pcm-worklet.js"), "utf8")}\nthis.R = Resampler; this.S16 = toS16; this.RMS = rms;`, scope);
  const r = new scope.R(48000, 16000);
  const input = Float32Array.from({ length: 4800 }, (_, i) => Math.sin((2 * Math.PI * 440 * i) / 48000) * 0.5);
  const out1 = r.process(input.subarray(0, 1000));
  const out2 = r.process(input.subarray(1000));
  assert.equal(out1.length + out2.length, 1600, "one third as many samples");
  const flat = new scope.R(44100, 16000).process(new Float32Array(44100).fill(0.25));
  assert.ok(Math.abs(flat.length - 16000) <= 1);
  assert.ok(flat.every((v) => Math.abs(v - 0.25) < 1e-6), "a constant stays constant");
  const s = scope.S16(Float32Array.from([0, 1, -1, 2, -2, 0.5]));
  assert.deepEqual([...s], [0, 32767, -32768, 32767, -32768, 16384]);
  assert.ok(Math.abs(scope.RMS(Float32Array.from([0.5, -0.5, 0.5, -0.5])) - 0.5) < 1e-9);
});

// ---- the composer ----------------------------------------------------------------------------------------------------

await test("composer: sends when reachable, keeps the draft when not, never persists it", async () => {
  const sent = [];
  let up = true;
  const c = createComposer({ send: async (t) => sent.push(t), reachable: () => up });
  assert.deepEqual(await c.submit("  "), { sent: false, reason: "empty", words: "" });
  assert.equal((await c.submit("hello")).sent, true);
  assert.deepEqual(sent, ["hello"]);
  up = false;
  const r = await c.submit("later");
  assert.equal(r.sent, false);
  assert.equal(c.state.draft, "later");
  up = true;
  assert.equal((await c.onBack()).sent, false, "off unless asked");
  c.setSendWhenBack(true);
  assert.equal((await c.onBack()).sent, true);
  assert.deepEqual(sent, ["hello", "later"]);
  assert.equal(c.state.draft, "");
});

// ---- helpers: dates and durations in words ---------------------------------------------------------------------------

await test("dates and durations follow the design system's words", () => {
  const at = (y, mo, d, h = 12, mi = 0) => new Date(y, mo - 1, d, h, mi).getTime();
  const now = at(2026, 11, 25, 12);
  assert.equal(util.day(at(2026, 11, 25, 8), now), "Today");
  assert.equal(util.day(at(2026, 11, 24, 23), now), "Yesterday");
  assert.equal(util.day(at(2026, 11, 26, 1), now), "Tomorrow");
  assert.equal(util.day(at(2026, 11, 20), now), "Fri");
  assert.equal(util.day(at(2026, 10, 13), now), "13 Oct");
  assert.equal(util.day(at(2025, 11, 27), now), "27 Nov 2025");
  assert.equal(util.clock(at(2026, 1, 1, 9, 5)), "09:05");
  assert.equal(util.ago(now - 9 * 60_000, now), "9 min");
  assert.equal(util.ago(now - 3600_000, now), "1 h");
  assert.equal(util.duration(82 * 60), "1 h 22 min");
  assert.equal(util.duration(20), "under a minute");
  assert.equal(util.lateWords(12 * 60_000), "12 min late");
  assert.equal(util.timer(7500), "00:07");
});

// ---- the scenarios of the mock are all loadable, and the mock is local only ------------------------------------------

await test("mock gateway: every scenario loads; it listens on 127.0.0.1 only; the pairing code has 8 characters", async () => {
  const { SCENARIOS } = await import(pathToFileURL(path.join(ROOT, "scripts/phone-mock-scenarios.mjs")).href);
  for (const name of Object.keys(SCENARIOS)) {
    const g = await startMock({ scenario: name, speed: 0 });
    const p = await mockCall(g, "/__mock/pair-now");
    const s = await (await fetch(`${g.origin}/v1/state`, { headers: { Authorization: `Bearer ${p.token}` } })).json();
    assert.equal(s.ok, true, name);
    assert.ok(Array.isArray(s.topics), name);
    assert.equal(g.code.length, 8);
    assert.match(g.origin, /^http:\/\/127\.0\.0\.1:\d+$/);
    await g.close();
  }
  const src = readFileSync(path.join(ROOT, "scripts/phone-mock-gateway.mjs"), "utf8");
  assert.ok(/listen\(port, "127\.0\.0\.1"/.test(src) && !/0\.0\.0\.0|"::"/.test(src), "binds to localhost only");
});

// ---- ds-lint on the phone's files ------------------------------------------------------------------------------------

function lint(files) {
  return spawnSync("python3", ["-I", path.join(ROOT, "scripts/ds-lint.py"), "--phone", ...files], { encoding: "utf8" });
}

await test("ds-lint: the phone's CSS, HTML and JS hold no colour, size or duration literal of their own", () => {
  const r = lint([]);
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.match(r.stdout, /ds-lint: ok/);
});

await test("ds-lint: it does catch literals, and honours // ds-allow:", () => {
  const dir = mkdtempSync(path.join(tmpdir(), "phone-lint-"));
  const css = path.join(dir, "bad.css");
  writeFileSync(css, ".a { color: #ff0000; padding: 12px; margin: 1.5rem; transition: opacity 160ms ease-out; font-size: 14px; border-radius: 6px; animation: x 1s linear; background: rgba(0,0,0,.5); font-family: Inter; transition-timing-function: cubic-bezier(0.1,0.2,0.3,1); }\n.b { color: var(--text); padding: var(--sp-3); border: var(--hairline) solid var(--border); width: 100%; margin: 0; flex: 1 1 0; line-height: 1.2 }\n.c { padding: 3px; } /* ds-allow: a hairline nudge */\n");
  const jsf = path.join(dir, "bad.js");
  writeFileSync(jsf, 'el.style.color = "#fff";\nel.style.width = "12px";\nel.style.setProperty("--x", "3rem");\nsetTimeout(go, 300);\nel.animate(k, { duration: 160 });\nconst ok = el.style.getPropertyValue("--y");\nsetTimeout(go, 300); // ds-allow: behaviour\nel.style.setProperty("--pull", `${dx}px`);\n');
  const htm = path.join(dir, "bad.html");
  writeFileSync(htm, '<div style="color:red">x</div>\n<svg width="12" height="12"></svg>\n<p style="margin:0" data-x="#fff">y</p>\n');
  const r = lint([css, jsf, htm]);
  assert.equal(r.status, 1);
  const lines = r.stdout.split("\n").filter((l) => l.includes(":") && /\.(css|js|html):\d+:/.test(l));
  const hits = (file) => lines.filter((l) => l.includes(file)).map((l) => Number(/:(\d+):/.exec(l)[1]));
  assert.deepEqual([...new Set(hits("bad.css"))], [1], "only the first rule of the CSS is bad");
  assert.deepEqual([...new Set(hits("bad.js"))].sort(), [1, 2, 3, 4, 5, 8], "colour, px, rem, setTimeout and animate literals; ds-allow'd and reads are fine");
  assert.deepEqual([...new Set(hits("bad.html"))], [1, 3], "an inline style attribute is a finding");
});

await test("ds-lint: ui/phone's own stylesheet really is free of literals (it reads tokens.css)", () => {
  const css = readFileSync(path.join(PHONE, "app.css"), "utf8");
  assert.ok(!/#[0-9a-fA-F]{3,8}\b/.test(css));
  const code = css.replace(/\/\*[\s\S]*?\*\//g, "").replace(/[^\n]*ds-allow[^\n]*/g, "");
  assert.ok(!/(?<![\d.])(?!0(?:px|rem|em|ms)\b)\d+(?:\.\d+)?(?:px|rem|em|ms)\b/.test(code), "a unit literal in app.css");
});

console.log(failures.length ? `\n${failures.length} FAILED of ${n + failures.length}:\n${failures.join("\n")}` : `phone-test: ${n} passed`);
process.exit(failures.length ? 1 : 0);
