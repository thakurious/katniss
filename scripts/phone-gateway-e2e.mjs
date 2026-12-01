#!/usr/bin/env node
// The phone web app (ui/phone/) against the REAL gateway (crates/katniss-gateway) over its unix socket, with a fake daemon
// behind it (a node server speaking katnissd.sock's lines, no model, no real data, no network beyond 127.0.0.1) and a small
// TCP bridge in front so node's fetch and Chromium can reach the socket. It checks that the shapes the mock gateway
// implements (design/system/08-views-phone.md) are the ones the real gateway speaks: the app's own api, event stream and
// controller run unchanged against it, then Chromium does the first run (a wrong code, the right one, the laptop's yes) and a
// text request that comes back as a card, and a revocation that the page shows in words.
//   node scripts/phone-gateway-e2e.mjs            (builds nothing; set KATNISS_GATEWAY_BIN or build -p katniss-gateway first)
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";
import { VERDICTS } from "./phone-mock-scenarios.mjs";

const PW = process.env.PLAYWRIGHT_DIR || `${process.env.HOME}/.local/share/mise/installs/playwright/latest/node_modules/`;
const { chromium } = createRequire(PW)("playwright");
const ROOT = fileURLToPath(new URL("../", import.meta.url));
const js = (name) => import(pathToFileURL(path.join(ROOT, "ui/phone/js", name)).href);
const target = process.env.CARGO_TARGET_DIR || path.join(ROOT, "target");
const BIN = process.env.KATNISS_GATEWAY_BIN || path.join(target, "debug/katniss-gateway");
if (!existsSync(BIN)) {
  console.error(`phone-gateway-e2e: no gateway at ${BIN}; cargo build -p katniss-gateway (or set KATNISS_GATEWAY_BIN)`);
  process.exit(2);
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (cond, what, ms = 5000) => {
  const t0 = Date.now();
  for (;;) {
    const v = await cond();
    if (v) return v;
    if (Date.now() - t0 > ms) throw new Error(`timed out waiting for ${what}`);
    await sleep(10);
  }
};

// ---- the fake daemon --------------------------------------------------------------------------------------------------------
const CODE = "K7QM4D2X";
// Today as the daemon draws it (no calendar): next is what is going on or waits, due is todos, a tile is a count.
const TODAY = {
  headline: "Two todos due or late, one overdue and one needs you.",
  ts: Date.now(),
  tiles: [{ value: "1 h 45", label: "logged today" }, { value: "2", label: "todos due", note: { text: "1 overdue", tone: "warning" } }],
  next: [{ id: "timer", kind: "timer", icon: "clock", title: "Timer on Send the payout file", note: "30 min so far" }, { id: "q41", kind: "question", icon: "inbox", title: "Anna asks when payouts land. Reply with the FAQ?", note: "Slack desk", open: "q41" }],
  due: [{ id: "t1", title: "Fix the SSO return URL", status: "overdue", key: "AD-2320" }, { id: "t2", title: "Send the payout file", status: "running" }],
};
function fakeDaemon(sock) {
  const subs = new Set();
  const devices = new Map(); // token -> {id, name}
  const seen = { ops: [], keys: [], turns: 0, push: [], shortcut: [], listeners: [] };
  const shortcuts = new Map(); // token -> {id, name}
  const history = []; // the turns of topic 7 this laptop has taken, as phone_state gives them back after a restart
  const conns = new Set();
  let claimed = null;
  const push = (name, data) => subs.forEach((c) => c.write(`${JSON.stringify({ event: "phone", name, data })}\n`));
  const gate = (g) => subs.forEach((c) => c.write(`${JSON.stringify({ event: "phone_gate", gate: g })}\n`));
  const server = net.createServer((c) => {
    conns.add(c);
    c.on("close", () => conns.delete(c));
    let scope = null;
    let device = null;
    const send = (id, o) => c.write(`${JSON.stringify({ id, ...o })}\n`);
    const ok = (id, o = {}) => send(id, { ok: true, ...o });
    const fail = (id, code, reason, message) => send(id, { ok: false, error: { code, reason, message } });
    readline.createInterface({ input: c }).on("line", (line) => {
      const { id, op, ...p } = JSON.parse(line);
      if (op === "hello") {
        scope = p.scope;
        device = p.device;
        return ok(id, { daemon: "fake" });
      }
      if (scope === "gateway") {
        if (op === "phone_info") return ok(id, { laptop: "test-laptop", server_time: Date.now(), verdicts: VERDICTS, vapid: "BFakeVapidKeyForTheGatewayTest" });
        if (op === "phone_auth") {
          // Each kind of token opens its own door (A33.12): the Shortcut's on "shortcut", the app's on "phone".
          seen.listeners.push(p.listener);
          const d = devices.get(p.token);
          const sc = shortcuts.get(p.token);
          if (sc) return p.listener === "shortcut" ? ok(id, { device: sc, kind: "shortcut", rotated: null }) : fail(id, "forbidden", "wrong_token", "That token belongs to another door.");
          if (d && p.listener === "shortcut") return fail(id, "forbidden", "wrong_token", "That token belongs to another door.");
          return d ? ok(id, { device: d, kind: "app", rotated: p.token === "rotate-me" ? "rotated-token" : null }) : fail(id, "forbidden", "revoked", "This phone was removed.");
        }
        if (op === "phone_claim") {
          if (String(p.code).toUpperCase() !== CODE) return fail(id, "forbidden", "bad_code", "That code isn't right. 4 tries left.");
          claimed = { at: Date.now() + 300, name: p.name };
          return ok(id, { pairing: 1, state: "asking" });
        }
        if (op === "phone_pair_state") {
          if (claimed && Date.now() >= claimed.at) {
            const token = `tok-${devices.size + 1}-${Math.random().toString(16).slice(2)}`;
            const dev = { id: `d-${devices.size + 1}`, name: claimed.name };
            devices.set(token, dev);
            claimed = null;
            return ok(id, { state: "approved", device: dev, token });
          }
          return ok(id, { state: "asking" });
        }
        if (op === "phone_subscribe") {
          subs.add(c);
          c.on("close", () => subs.delete(c));
          return ok(id, {});
        }
      }
      if (scope === "phone" && op === "phone_shortcut") {
        seen.shortcut.push(p);
        if (String(p.text).includes("firefox")) return ok(id, { state: "needs_laptop", said: "That needs your laptop." });
        if (String(p.text).includes("mail")) return ok(id, { state: "preview", said: "I wrote it. I've put it in Katniss for you to confirm." });
        return ok(id, { state: "done", said: "Your standup is at ten.", turn: "s1" });
      }
      if (scope === "phone" && op === "phone_push") {
        seen.push.push(p);
        if (p.subscription && !String(p.subscription.endpoint || "").startsWith("https://web.push.apple.com/")) return fail(id, "bad_request", "", "That notification address isn't a push service I send to.");
        return ok(id, p.subscription ? { subscribed: true, said: "Notifications are on for this phone." } : { subscribed: false, said: "Notifications are off." });
      }
      if (scope === "phone") {
        seen.ops.push(op);
        if (p.idempotency_key) seen.keys.push(p.idempotency_key);
        if (op === "assistant_turn") {
          const turn = `p${++seen.turns}`;
          ok(id, { turn, said: "Sent." });
          history.push({ id: turn, heard: p.text, said: "Three open and one overdue.", phase: "done", saidDone: true, steps: [{ n: 0, text: "Asked Jira", ms: 5, done: true }], blocks: [{ type: "rows", title: "3 open", rows: [{ key: "AD-2320", title: "Fix login redirect after SSO", status: "progress" }, { key: "AD-2342", title: "Mandate retry backoff", status: "overdue" }] }], receipts: [], previews: [], at: Date.now() });
          const ev = (kind, extra = {}) => push("assistant", { kind, topic: 7, turn, ...extra });
          setTimeout(() => {
            push("assistant", { kind: "topic", topic: { id: 7, title: "Today" } });
            ev("turn", { heard: p.text, source: "phone" });
            ev("step", { n: 0, text: "Asked Jira", done: true });
            ev("say", { text: "Three open and one overdue.", done: true });
            ev("card", { blocks: [{ type: "rows", title: "3 open", rows: [{ key: "AD-2320", title: "Fix login redirect after SSO", status: "progress" }, { key: "AD-2342", title: "Mandate retry backoff", status: "overdue" }] }] });
            ev("end");
          }, 30);
          return;
        }
        if (op === "todo_list") return ok(id, { said: "Two todos.", todos: [] });
        if (op === "busy_demo") return fail(id, "busy", "rate_limited", "Slow down a little. Try again in a moment.");
        if (op === "hands") return fail(id, "forbidden", "needs_laptop", "That needs your laptop.");
        if (op === "phone_state") return ok(id, { topics: history.length ? [{ id: 7, title: "Today", turns: history }] : [], previews: [], attention: [], today: TODAY, presence: { laptop: "online", seen: Date.now() }, settings: { notify: { ask: true, done: true, news: false, brief: false }, away_only: true, push_detail: "line", quiet: { on: false, from: "22:00", to: "07:00" }, speak_replies: false }, devices: [{ id: device, name: "phone", kind: "app", self: true }], activity: [], routines: null });
        if (op === "phone_rename") return ok(id, { said: "Named it." });
        return fail(id, "forbidden", "needs_laptop", "That needs your laptop.");
      }
      return fail(id, "forbidden", "gateway", "no");
    });
  });
  return {
    seen,
    push,
    revokeAll() {
      for (const d of devices.values()) gate({ kind: "revoked", device: d.id });
      devices.clear();
    },
    devices,
    shortcuts,
    // The laptop goes to sleep and wakes: everything open is cut, the phones' tokens are still good (a database), the same socket is back.
    down: () => new Promise((r) => (conns.forEach((c) => c.destroy()), server.close(() => r()))),
    up: () => new Promise((r) => server.listen(sock, r)),
    listen: () => new Promise((r) => server.listen(sock, r)),
    close: () => new Promise((r) => (subs.forEach((c) => c.destroy()), server.close(r))),
  };
}

// ---- the rig ------------------------------------------------------------------------------------------------------------------
const dir = mkdtempSync(path.join(tmpdir(), "phone-gw-"));
const runtime = path.join(dir, "run/katniss");
mkdirSync(runtime, { recursive: true, mode: 0o700 });
mkdirSync(path.join(dir, "config/katniss"), { recursive: true });
mkdirSync(path.join(dir, "home"), { recursive: true });
writeFileSync(path.join(dir, "config/katniss/config.toml"), `[phone]\nenabled = true\nstatic_dir = "${path.join(ROOT, "ui/phone")}"\n`);
const daemon = fakeDaemon(path.join(runtime, "katnissd.sock"));
await daemon.listen();
const gwProc = spawn(BIN, [], { env: { HOME: path.join(dir, "home"), XDG_CONFIG_HOME: path.join(dir, "config"), XDG_DATA_HOME: path.join(dir, "data"), XDG_CACHE_HOME: path.join(dir, "cache"), XDG_RUNTIME_DIR: path.join(dir, "run"), PATH: process.env.PATH }, stdio: ["ignore", "ignore", "inherit"] });
const gwSock = path.join(runtime, "gateway.sock");
await until(() => existsSync(gwSock), "the gateway's socket");
const bridge = net.createServer((c) => {
  const u = net.connect(gwSock);
  c.pipe(u);
  u.pipe(c);
  c.on("error", () => u.destroy());
  u.on("error", () => c.destroy());
  c.on("close", () => u.destroy());
});
await new Promise((r) => bridge.listen(0, "127.0.0.1", r));
const origin = `http://127.0.0.1:${bridge.address().port}`;

let n = 0;
const failures = [];
const test = async (name, f) => {
  try {
    await f();
    n++;
  } catch (e) {
    failures.push(`${name}\n    ${String(e && e.stack).split("\n").slice(0, 5).join("\n    ")}`);
  }
};

const { createStore, memoryBackend } = await js("store.js");
const { createApi, ReachError } = await js("api.js");
const { createEventStream } = await js("events.js");
const { createController } = await js("controller.js");

const mode = (await import("node:fs")).statSync(gwSock).mode & 0o777;
await test("the gateway's socket is private (0600)", () => assert.equal(mode, 0o600));

await test("hello: the shape the app reads (protocol, origin, laptop, the daemon's verdict table, server time in ms)", async () => {
  const api = createApi({ base: origin, store: createStore(memoryBackend()) });
  const h = await api.hello();
  assert.equal(h.ok, true);
  assert.equal(h.protocol, 1);
  assert.equal(h.origin, origin);
  assert.equal(h.laptop, "test-laptop");
  assert.ok(Math.abs(h.server_time - Date.now()) < 5000);
  assert.deepEqual(h.verdicts.map((g) => g.verdict), VERDICTS.map((g) => g.verdict));
});

await test("hello carries the laptop's push key (the daemon's `vapid`), for the app's applicationServerKey", async () => {
  const h = await fetch(`${origin}/v1/hello`).then((r) => r.json());
  assert.equal(h.vapid, "BFakeVapidKeyForTheGatewayTest");
});

await test("QR pairing handoff: staged under the caller's address, given once to the same address, never to another; a client-written first X-Forwarded-For counts for nothing", async () => {
  const post = (headers, body) => fetch(`${origin}/v1/pair/stage`, { method: "POST", headers: { "Content-Type": "application/json", ...headers }, body: JSON.stringify(body) });
  const get = (headers) => fetch(`${origin}/v1/pair/staged`, { headers }).then((r) => r.json());
  assert.equal((await post({ "X-Forwarded-For": "100.64.0.7" }, { code: "k7qm4d2x" })).status, 200);
  assert.equal((await post({ "X-Forwarded-For": "100.64.0.7" }, { code: "bad" })).status, 400);
  assert.equal((await get({ "X-Forwarded-For": "100.64.0.8" })).code, null, "another address gets nothing");
  assert.equal((await get({ "X-Forwarded-For": "100.64.0.8, 100.64.0.9" })).code, null);
  assert.equal((await get({ "X-Forwarded-For": "6.6.6.6, 100.64.0.7" })).code, "K7QM4D2X", "the last entry is the address");
  assert.equal((await get({ "X-Forwarded-For": "100.64.0.7" })).code, null, "given once");
});

let token;
await test("pairing through the real gateway: wrong code in words, the right one waits for the laptop's yes and keeps the token", async () => {
  const store = createStore(memoryBackend());
  const ctl = createController({ base: origin, store, env: {}, sleepFn: () => sleep(1) });
  await ctl.boot();
  assert.equal(ctl.ui.session, "unpaired");
  let r = await ctl.pair("AAAAAAAA", "iPhone");
  assert.equal(r.ok, false);
  assert.match(ctl.ui.pair.error, /isn't right/);
  r = await ctl.pair(CODE, "iPhone");
  assert.equal(r.ok, true, JSON.stringify(r));
  token = await store.get("token");
  assert.ok(token.startsWith("tok-"));
  ctl.stream.stop();
});

await test("an op: the reply is the daemon's, the Idempotency-Key reaches it, errors keep their code, reason and HTTP status", async () => {
  const store = createStore(memoryBackend());
  await store.set("token", token);
  const api = createApi({ base: origin, store });
  const r = await api.op("todo_list", {}, { key: "k-1" });
  assert.equal(r.ok, true);
  assert.equal(r.said, "Two todos.");
  assert.ok(daemon.seen.keys.includes("k-1"), "the key was passed on");
  assert.equal(r.id, undefined, "the daemon's request id is not the phone's business");
  const busy = await fetch(`${origin}/v1/op`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }, body: JSON.stringify({ op: "busy_demo" }) });
  assert.equal(busy.status, 429);
  assert.equal((await busy.json()).error.reason, "rate_limited");
  const laptop = await api.op("hands", { action: "shell" });
  assert.equal(laptop.error.reason, "needs_laptop");
  const V = await js("verdict.js");
  assert.equal(V.refusal(laptop.error).kind, "laptop");
  const none = await fetch(`${origin}/v1/op`, { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
  assert.equal(none.status, 401);
  const wrong = await fetch(`${origin}/v1/op`, { method: "POST", headers: { Authorization: "Bearer nope", "Content-Type": "application/json" }, body: "{}" });
  assert.equal(wrong.status, 401);
  assert.equal((await wrong.json()).error.reason, "revoked");
});

await test("push: the app's own api signs the phone up and out through /v1/push; a bad address is refused in words", async () => {
  const store = createStore(memoryBackend());
  await store.set("token", token);
  const api = createApi({ base: origin, store });
  const sub = { endpoint: "https://web.push.apple.com/abc", expirationTime: null, keys: { p256dh: "BPk", auth: "Au" } };
  const on = await api.subscribePush(sub);
  assert.equal(on.ok, true);
  assert.deepEqual(daemon.seen.push.at(-1).subscription, sub, "the subscription reached the daemon as the browser made it");
  const bad = await fetch(`${origin}/v1/push`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }, body: JSON.stringify({ subscription: { endpoint: "https://evil.example/x", keys: {} } }) });
  assert.equal(bad.status, 400);
  assert.match((await bad.json()).error.message, /push service/);
  const off = await api.unsubscribePush();
  assert.equal(off.ok, true);
  assert.deepEqual(daemon.seen.push.at(-1), { on: false });
  const big = await fetch(`${origin}/v1/push`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }, body: JSON.stringify({ subscription: { endpoint: `https://web.push.apple.com/${"a".repeat(5000)}` } }) });
  assert.equal(big.status, 413, "a subscription is a few hundred bytes");
});

await test("the Shortcut: one request, one answer {said, state}; its token opens /v1/shortcut and nothing else; the app's token doesn't open it", async () => {
  daemon.shortcuts.set("sc-token-1", { id: "s-1", name: "iPhone" });
  // The refused ones come from another address (the last X-Forwarded-For is the source): five failures from one lock it out.
  const post = (path, tok, body, method = "POST", from = null) => fetch(`${origin}${path}`, { method, headers: { ...(tok ? { Authorization: `Bearer ${tok}` } : {}), ...(from ? { "X-Forwarded-For": from } : {}), "Content-Type": "application/json" }, body: method === "GET" ? undefined : JSON.stringify(body ?? {}) });
  let r = await post("/v1/shortcut", "sc-token-1", { text: "when is my standup" });
  assert.equal(r.status, 200);
  assert.deepEqual(await r.json(), { ok: true, state: "done", said: "Your standup is at ten.", turn: "s1" });
  assert.deepEqual(daemon.seen.shortcut.at(-1), { text: "when is my standup" }, "only text (and speak) go through");
  await post("/v1/shortcut", "sc-token-1", { text: "x", speak: "audio", op: "hands", params: { a: 1 } });
  assert.deepEqual(daemon.seen.shortcut.at(-1), { text: "x", speak: "audio" }, "nothing else of the body is passed on");
  r = await post("/v1/shortcut", "sc-token-1", { text: "open firefox" });
  assert.equal((await r.json()).state, "needs_laptop");
  r = await post("/v1/shortcut", "sc-token-1", { text: "send a mail" });
  assert.equal((await r.json()).state, "preview");
  assert.equal(daemon.seen.listeners.at(-1), "shortcut", "the gateway asked the daemon about the token on the Shortcut's own door");
  // The Shortcut's token is no good anywhere else.
  for (const [m, path] of [["POST", "/v1/op"], ["GET", "/v1/state"], ["GET", "/v1/events"], ["GET", "/v1/item/q1"], ["POST", "/v1/push"], ["DELETE", "/v1/push"]]) {
    r = await post(path, "sc-token-1", { op: "todo_list" }, m);
    assert.equal(r.status, 403, `${m} ${path}`);
    assert.equal((await r.json()).error.reason, "wrong_token", `${m} ${path}`);
  }
  // The app's token is no good for the Shortcut; nor is none or a wrong one.
  r = await post("/v1/shortcut", token, { text: "hi" });
  assert.equal(r.status, 403);
  assert.equal((await r.json()).error.reason, "wrong_token");
  assert.equal((await post("/v1/shortcut", null, { text: "hi" }, "POST", "100.64.9.1")).status, 401);
  assert.equal((await post("/v1/shortcut", "nope", { text: "hi" }, "POST", "100.64.9.1")).status, 401);
  // A body that can't be read, and one that is too big, are refused before she is asked.
  const before = daemon.seen.shortcut.length;
  const junk = await fetch(`${origin}/v1/shortcut`, { method: "POST", headers: { Authorization: "Bearer sc-token-1", "Content-Type": "application/json" }, body: "not json" });
  assert.equal(junk.status, 400);
  const huge = await fetch(`${origin}/v1/shortcut`, { method: "POST", headers: { Authorization: "Bearer sc-token-1", "Content-Type": "application/json" }, body: JSON.stringify({ text: "x".repeat(9000) }) });
  assert.equal(huge.status, 413);
  assert.equal(daemon.seen.shortcut.length, before);
});

await test("the token the daemon rotates arrives in Katniss-Token and the app keeps it", async () => {
  daemon.devices.set("rotate-me", { id: "d-r", name: "r" });
  const store = createStore(memoryBackend());
  await store.set("token", "rotate-me");
  let kept = null;
  const api = createApi({ base: origin, store, onToken: (t) => (kept = t) });
  await api.op("todo_list", {});
  assert.equal(kept, "rotated-token");
  assert.equal(await store.get("token"), "rotated-token");
  daemon.devices.delete("rotate-me");
});

await test("the stream: numbered events in order through the app's own reader, and a resume by Last-Event-ID gets what it missed once", async () => {
  const got = [];
  const es = createEventStream({ base: origin, getToken: async () => token, onEvent: (e) => got.push(e), sleepFn: () => sleep(5) });
  es.start();
  await until(() => es.running, "started");
  await sleep(150);
  daemon.push("assistant", { kind: "topic", topic: { id: 1, title: "One" } });
  await until(() => got.length >= 1, "the first event");
  assert.equal(got[0].event, "assistant");
  assert.ok(Number(got[0].id) >= 1);
  const lastSeen = es.lastId;
  es.stop();
  daemon.push("assistant", { kind: "topic", topic: { id: 2, title: "Two" } });
  daemon.push("assistant", { kind: "topic", topic: { id: 3, title: "Three" } });
  await sleep(100);
  const again = [];
  const es2 = createEventStream({ base: origin, getToken: async () => token, onEvent: (e) => again.push(e), sleepFn: () => sleep(5) });
  es2.setLastId(lastSeen);
  es2.start();
  await until(() => again.length >= 2, "the missed events");
  assert.deepEqual(again.map((e) => e.data.topic.title), ["Two", "Three"]);
  assert.ok(Number(again[0].id) > Number(lastSeen) && Number(again[1].id) > Number(again[0].id));
  es2.stop();
  const far = [];
  const es3 = createEventStream({ base: origin, getToken: async () => token, onEvent: (e) => far.push(e), sleepFn: () => sleep(5) });
  es3.setLastId("99999");
  es3.start();
  await until(() => far.some((e) => e.event === "resync"), "a resync for an id the gateway never issued");
  es3.stop();
});

// ---- Chromium: the first run and a text request through the real gateway ----------------------------------------------------------
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || "/usr/bin/chromium", args: ["--no-sandbox"] });
const problems = [];
await test("away: the laptop goes quiet, the app keeps the last deck read-only with its words, and when it is back the stream resumes with no card twice", async () => {
  const ctx = await browser.newContext({ viewport: { width: 393, height: 852 }, isMobile: true, hasTouch: true, reducedMotion: "reduce" });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
  await page.goto(`${origin}/`);
  await page.waitForSelector("#code");
  await page.locator("#code").focus();
  await page.keyboard.type(CODE);
  await page.locator("button[type=submit]").click();
  await page.waitForSelector("#nm", { timeout: 10000 }).catch(async (e) => { throw new Error(`${e.message.split("\n")[0]}: ${(await page.evaluate(() => document.body.innerText)).replace(/\s+/g, " ").slice(0, 300)}`); });
  await page.locator("button", { hasText: "Skip for now" }).click();
  await page.waitForSelector(".tabbar");
  const input = page.locator(".composer input");
  await input.fill("what's on my plate today?");
  await input.press("Enter");
  await page.waitForFunction(() => document.body.innerText.includes("Fix login redirect after SSO"), null, { timeout: 10000 });
  const cards = () => page.evaluate(() => (document.body.innerText.match(/\d+ of \d+/) || [""])[0]);
  assert.equal(await cards(), "1 of 1");
  // Today from the daemon's own shape: the brief, the tiles, a row with its one accessory, a row that opens something.
  await page.locator('.tab:has-text("Today")').click();
  await page.waitForFunction(() => document.body.innerText.includes("Timer on Send the payout file"), null, { timeout: 5000 });
  const today = await page.evaluate(() => document.body.innerText.replace(/\s+/g, " "));
  for (const w of ["Two todos due or late", "1 h 45", "logged today", "1 overdue", "30 min so far", "Slack desk", "Fix the SSO return URL", "AD-2320"]) assert.ok(today.includes(w), `Today shows ${w}: ${today}`);
  assert.equal(await page.locator("button.today-open").count(), 1, "only the row with something behind it is a button");
  await page.locator('.tab:has-text("Console")').click();
  await daemon.down();
  await page.waitForFunction(() => /Your laptop is asleep|Can't reach your laptop/.test(document.body.innerText), null, { timeout: 15000 });
  const away = await page.evaluate(() => document.body.innerText.replace(/\s+/g, " "));
  assert.match(away, /Nothing you type is sent until it is back/);
  assert.match(away, /What you had before it went quiet/);
  assert.match(away, /Fix login redirect after SSO/, "the last card is still there");
  assert.equal(await page.locator(".deck-readonly .btn:not([disabled]), .deck-readonly .suggest .chip:not([disabled])").count(), 0, "nothing in it can be pressed");
  // A draft is kept, not sent.
  await page.locator(".composer input").fill("when is my standup");
  await page.locator(".composer input").press("Enter");
  await page.waitForTimeout(300);
  assert.equal(daemon.seen.turns, 1, "nothing was queued silently");
  await daemon.up();
  await page.waitForFunction(() => !/Your laptop is asleep|Can't reach your laptop/.test(document.body.innerText), null, { timeout: 30000 });
  assert.equal(await cards(), "1 of 1", "the same card, not a second");
  await page.locator(".composer input").fill("and the overdue one");
  await page.locator(".composer input").press("Enter");
  await page.waitForFunction(() => /2 of 2/.test(document.body.innerText), null, { timeout: 10000 });
  assert.equal(daemon.seen.turns, 2, "one request after it was back, none from the time it was away");
  await ctx.close();
});

await test("in Chromium through the gateway: the app loads under its CSP, pairs (a wrong code, then the right one), takes a typed request and draws her card", async () => {
  const ctx = await browser.newContext({ viewport: { width: 393, height: 852 }, isMobile: true, hasTouch: true, reducedMotion: "reduce" });
  const page = await ctx.newPage();
  page.on("console", (m) => m.type() === "error" && !/favicon/.test(m.location().url || "") && !/status of 40[13] /.test(m.text()) && problems.push(`console: ${m.text()}`));
  page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
  await ctx.addInitScript(() => {
    window.__csp = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__csp.push(`${e.violatedDirective} ${e.blockedURI}`));
  });
  await page.goto(`${origin}/`);
  await page.waitForSelector("#code");
  await page.locator("#code").focus();
  await page.keyboard.type("AAAAAAAA");
  await page.locator("button[type=submit]").click();
  await page.waitForSelector(".errline");
  assert.match(await page.locator(".errline").innerText(), /isn't right/);
  await page.locator("#code").fill("");
  await page.locator("#code").focus();
  await page.keyboard.type(CODE);
  await page.locator("button[type=submit]").click();
  await page.waitForSelector("#nm", { timeout: 10000 });
  await page.locator("#nm").fill("Alex's iPhone");
  await page.locator("button", { hasText: "Skip for now" }).click();
  await page.waitForSelector(".tabbar");
  const input = page.locator(".composer input");
  await input.fill("what's on my plate today?");
  await input.press("Enter");
  await page.waitForFunction(() => document.body.innerText.includes("Three open and one overdue."), null, { timeout: 10000 }).catch(async (e) => {
    throw new Error(`${e.message.split("\n")[0]}; the daemon saw ${daemon.seen.ops.join(",")}; the page says: ${(await page.evaluate(() => document.body.innerText)).replace(/\s+/g, " ").slice(0, 300)}`);
  });
  await page.waitForFunction(() => document.body.innerText.includes("AD-2320") && document.body.innerText.includes("Fix login redirect after SSO"), null, { timeout: 5000 });
  assert.ok(daemon.seen.ops.includes("assistant_turn"));
  assert.deepEqual(await page.evaluate(() => window.__csp), [], "no CSP violation");
  // The laptop removes the phone: the stream drops and the page says so in words (the next call is a 401).
  daemon.revokeAll();
  await page.waitForFunction(() => document.body.innerText.includes("This phone was removed"), null, { timeout: 15000 }).catch(async () => {
    await page.locator(".composer input").fill("hello").catch(() => {});
    await page.locator(".composer input").press("Enter").catch(() => {});
    await page.waitForFunction(() => document.body.innerText.includes("This phone was removed"), null, { timeout: 10000 });
  });
  await ctx.close();
});

await browser.close();
await daemon.close();
await test("the laptop asleep (nothing answers): a Shortcut still gets {said, state: \"asleep\"} in words, the app gets the closed-set error", async () => {
  const r = await fetch(`${origin}/v1/shortcut`, { method: "POST", headers: { Authorization: "Bearer sc-token-1", "X-Forwarded-For": "100.64.9.2", "Content-Type": "application/json" }, body: JSON.stringify({ text: "hi" }) });
  assert.equal(r.status, 503);
  const j = await r.json();
  assert.equal(j.state, "asleep");
  assert.equal(j.said, "Your laptop is asleep.");
  assert.equal(j.error.code, "not_ready");
  assert.equal(j.error.reason, "asleep");
});
bridge.close();
gwProc.kill();
rmSync(dir, { recursive: true, force: true });
console.log(failures.length ? `\n${failures.length} FAILED of ${n + failures.length}:\n${failures.join("\n")}` : `phone-gateway-e2e: ${n} passed`);
if (problems.length) console.log(`\nconsole problems:\n  ${[...new Set(problems)].join("\n  ")}`);
process.exit(failures.length || problems.length ? 1 : 0);
