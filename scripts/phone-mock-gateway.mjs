#!/usr/bin/env node
// A stand-in for the phone gateway (PLAN A33.5), so the phone web app runs and is tested before the real gateway
// exists. Node built-ins only; it listens on 127.0.0.1 and nowhere else; it serves ui/phone/ and speaks /v1 with
// canned ops and scripted scenarios (scripts/phone-mock-scenarios.mjs, taken from the phone canvas).
//
//   node scripts/phone-mock-gateway.mjs [--port 8787] [--scenario idle|inbox|confirm|slide|working|receipts|laptop|fresh|today]
//                                       [--speed 1] [--pair-delay 1500] [--allow-host name.tailnet.ts.net]
//   open http://127.0.0.1:8787/     (the pairing code is printed; GET /__mock/state shows the mock's insides)
//
// It is NOT the gateway: no auth beyond a token it mints itself, no daemon, no real data, no network beyond localhost.
// Control endpoints (/__mock/*) exist only here: scenario, asleep, kill-streams, emit, reset, state, pair-now.
import { createServer } from "node:http";
import { createHash, randomBytes } from "node:crypto";
import { readFile } from "node:fs/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { DEVICE_NAME, ITEMS, LAPTOP_NAME, NOW, PAIR_CODE, PREVIEW_MAIL, SCENARIOS, SHORTCUT_TOKEN, TURNS, VERDICTS, VOICE_TEXT } from "./phone-mock-scenarios.mjs";

const ROOT = fileURLToPath(new URL("../ui/phone/", import.meta.url));
const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".webmanifest": "application/manifest+json",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};
const CSP = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; media-src 'self' blob:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const STATUS = { bad_request: 400, unknown_op: 404, not_ready: 503, cancelled: 409, not_found: 404, forbidden: 403, io: 500, busy: 429, internal: 500 };
const CODES = Object.keys(STATUS);
const SETTINGS_KEYS = ["notify.ask", "notify.done", "notify.news", "notify.brief", "away_only", "push_detail", "quiet", "speak_replies", "speak_laptop"];

const sha = (s) => createHash("sha256").update(s).digest("hex");
const tick = () => new Promise((r) => setImmediate(r));
const clone = (v) => JSON.parse(JSON.stringify(v));

export async function startMock({ port = 0, scenario = "idle", speed = 1, pairDelayMs = 0, pingMs = 20_000, pairDecision = "yes", allowHosts = [], log = () => {} } = {}) {
  let SC = SCENARIOS[scenario] ? scenario : "idle";
  let staged = null; // the QR pairing handoff: outlives a scenario switch, like the real gateway's
  let S; // the laptop's picture: topics, previews, attention, today, presence, settings, devices, activity
  let events; // the last 200 events
  let nextEvent;
  let nextTurn;
  let nextTopic;
  const devices = new Map(); // token hash -> {id, name, kind, token}
  const streams = new Map(); // device id -> {res}
  const seen = new Map(); // idempotency: `${device}:${key}` -> {at, status, body}
  const voices = new Map(); // turn -> {bytes, chunks, mime}
  const executed = {}; // op -> times it really ran
  const pushes = []; // pushes the mock "sent"
  const subs = new Map(); // device id -> push subscription
  const stats = { replays: 0, resyncs: 0, requests: 0, badOrigin: 0, badHost: 0, rate: 0 };
  const tries = { n: 0 };
  let pairCode = PAIR_CODE;
  let pairUsed = false;
  let away = "off"; // off | drop (connection dies: asleep or off the tailnet) | json (503 asleep) | gateway (502)
  const calls = new Map(); // device id -> [timestamps] for the 60 a minute limit
  const stopped = new Set(); // turns the person stopped

  function reset(name = SC) {
    SC = SCENARIOS[name] ? name : "idle";
    S = SCENARIOS[SC].state();
    events = [];
    nextEvent = 1;
    nextTurn = 1000;
    nextTopic = 100;
    pairCode = PAIR_CODE;
    pairUsed = false;
    tries.n = 0;
    for (const x of Object.keys(executed)) delete executed[x];
    pushes.length = 0;
    seen.clear();
    voices.clear();
    away = "off";
    closeStreams();
  }

  function closeStreams() {
    for (const { res } of streams.values()) {
      try {
        res.end();
      } catch {}
    }
    streams.clear();
  }

  // ---- events ------------------------------------------------------------------------------------------------

  function emit(event, data, { toState = true } = {}) {
    const ev = { id: nextEvent++, event, data };
    events.push(ev);
    if (events.length > 200) events.shift();
    if (toState) mutate(ev);
    for (const { res } of streams.values()) write(res, ev);
    return ev;
  }
  const write = (res, ev) => res.write(`id: ${ev.id}\nevent: ${ev.event}\ndata: ${JSON.stringify(ev.data)}\n\n`);

  // Keeps /v1/state in step with what was streamed (independently of the app's own model).
  function mutate({ event, data }) {
    if (event === "pending") {
      S.previews = S.previews.filter((p) => String(p.id) !== String(data.id));
      S.attention = S.attention.filter((a) => String(a.id) !== String(data.id) && String(a.preview) !== String(data.id));
      return;
    }
    if (event === "presence") {
      S.presence = { laptop: data.laptop, seen: data.seen };
      return;
    }
    if (event !== "assistant") return;
    const topic = (id) => S.topics.find((t) => t.id === id);
    if (data.kind === "topic") {
      if (!topic(data.topic.id)) S.topics.push({ id: data.topic.id, title: data.topic.title, turns: [] });
      return;
    }
    if (data.kind === "attention") {
      S.attention = [...S.attention.filter((a) => a.id !== data.item.id), data.item];
      return;
    }
    if (data.kind === "preview" && !data.turn) {
      S.previews.push(data.preview);
      return;
    }
    const tp = topic(data.topic);
    if (!tp) return;
    let t = tp.turns.find((x) => x.id === data.turn);
    if (!t) {
      t = { id: data.turn, heard: "", said: "", phase: "working", saidDone: false, steps: [], blocks: [], receipts: [], previews: [], at: NOW };
      tp.turns.push(t);
    }
    switch (data.kind) {
      case "turn":
        t.heard = data.heard;
        break;
      case "step": {
        const i = t.steps.findIndex((s) => s.n === data.n);
        const s = { n: data.n, text: data.text, ms: data.ms ?? null, done: !!data.done };
        if (i < 0) t.steps.push(s);
        else t.steps[i] = s;
        break;
      }
      case "say":
        t.said = data.text;
        t.saidDone = !!data.done;
        t.phase = data.done ? "done" : "saying";
        break;
      case "card":
        t.blocks = data.blocks;
        break;
      case "preview":
        S.previews.push({ ...data.preview, turn: data.turn, topic: data.topic });
        t.previews.push(data.preview.id);
        S.attention = [...S.attention, { id: `preview-${data.preview.id}`, kind: "preview", preview: data.preview.id, source: "Waiting for your yes", title: data.preview.summary, at: NOW, buttons: [{ label: "Review", review: data.preview.id }] }];
        break;
      case "receipt":
        t.receipts.push(data.receipt);
        break;
      case "error":
        t.error = data.error;
        t.phase = "error";
        break;
      case "end":
        if (t.phase !== "error") t.phase = "done";
        break;
      default:
    }
  }

  // ---- turns -------------------------------------------------------------------------------------------------

  const pace = async (ms) => {
    if (speed === 0 || ms === 0) return tick();
    await new Promise((r) => setTimeout(r, ms * speed));
  };

  function topicFor(title, preferred) {
    if (preferred !== undefined && preferred !== null) {
      const t = S.topics.find((x) => String(x.id) === String(preferred));
      if (t) return t;
    }
    let t = S.topics.find((x) => x.title === title);
    if (!t) {
      t = { id: nextTopic++, title, turns: [] };
      emit("assistant", { kind: "topic", topic: { id: t.id, title: t.title } });
      t = S.topics.find((x) => x.id === t.id);
    }
    return t;
  }

  function startTurn(text, { source = "phone", topic: preferred, voice = false } = {}) {
    const script = TURNS.find((t) => t.match.test(text));
    const topic = topicFor(script.topic, preferred);
    const turn = nextTurn++;
    // The reply comes first; everything else arrives on the stream, as with the real daemon.
    const run = (async () => {
      await tick();
      if (voice) emit("assistant", { kind: "hearing", topic: topic.id, turn });
      if (voice) await pace(120);
      emit("assistant", { kind: "turn", topic: topic.id, turn, heard: text, source });
      for (const [after, kind, data] of script.steps) {
        await pace(after);
        if (stopped.has(turn)) {
          emit("assistant", { kind: "say", topic: topic.id, turn, text: "Stopped.", done: true });
          break;
        }
        emit("assistant", { kind, topic: topic.id, turn, ...data });
      }
      await pace(0);
      emit("assistant", { kind: "end", topic: topic.id, turn });
      executed.turn = (executed.turn || 0) + 1;
    })();
    return { turn, topic: topic.id, done: run };
  }

  // ---- ops ---------------------------------------------------------------------------------------------------

  const verdictOf = (op) => {
    for (const g of VERDICTS) if (g.ops.includes(op)) return g.verdict;
    return null;
  };
  const ok = (extra = {}) => ({ status: 200, body: { ok: true, ...extra } });
  const fail = (code, message, extra = {}) => ({ status: STATUS[code] || 400, body: { ok: false, error: { code, message, ...extra } } });
  const undoable = new Set(["301"]); // the turns whose receipts still have their Undo (the scenario's)
  const ran = (op) => {
    executed[op] = (executed[op] || 0) + 1;
  };

  function claimPreview(id) {
    const p = S.previews.find((x) => String(x.id) === String(id));
    if (p) S.previews = S.previews.filter((x) => x !== p);
    return p || null;
  }

  async function runOp(op, params, device) {
    const verdict = verdictOf(op);
    if (verdict === "laptop") {
      return fail("forbidden", "That needs your laptop. I can change the system only from there.", { reason: "needs_laptop", detail: "Nothing ran. Hands-on work stays at the laptop." });
    }
    if (!verdict) return fail("unknown_op", `I don't know how to do "${op}" from the phone.`);
    switch (op) {
      case "assistant_turn": {
        const text = String(params.text || "").trim();
        if (!text) return fail("bad_request", "Say or type something first.");
        if (text.length > 8000) return fail("bad_request", "That's too long for the phone. Keep it under eight thousand characters.");
        const t = startTurn(text, { topic: params.topic });
        return ok({ turn: t.turn, topic: t.topic });
      }
      case "assistant_stop": {
        stopped.add(params.turn);
        ran(op);
        return ok({ said: "Stopped." });
      }
      case "leave_note":
        ran(op);
        return ok({ said: "I left a note on your laptop." });
      case "list_todos":
        ran(op);
        return ok({ said: "You have five open tasks, one of them overdue.", todos: S.today.due });
      case "get_day":
        return ok({ said: S.today.headline, today: S.today });
      // A local change from the app says how to take it back (V6), as the real daemon does.
      case "set_todo_status":
        ran(op);
        return ok({ said: "Marked it done.", undo: { label: "Undo", op: "set_todo_status", params: { todo: params.todo, status: "open" }, until: Date.now() + 30_000 } });
      case "assistant_undo":
        if (!undoable.has(String(params.turn))) return fail("not_found", "There's nothing I can undo now.");
        undoable.delete(String(params.turn));
        ran(op);
        return ok({ said: "Undone: the todo back to open." });
      case "jira_move":
        ran(op);
        return ok({ said: `Moved ${params.issue || "it"} to ${params.to || "that"}.` });
      case "jira_comment":
      case "t3_send":
        ran(op);
        return ok({ said: "Sent." });
      case "routine_answer": {
        const item = S.attention.find((a) => a.buttons && a.buttons.some((b) => b.params && b.params.event === params.event));
        if (!item) return fail("not_found", "That question has already been answered.");
        ran(op);
        emit("pending", { id: item.id, state: "answered" });
        return ok({ said: params.answer === "yes" ? "Sent it." : "Left it." });
      }
      case "compose_mail":
      case "slack_post_message": {
        const preview = clone({ ...PREVIEW_MAIL, id: nextTurn++ });
        preview.yes.params.action = preview.id;
        preview.no.params.action = preview.id;
        emit("assistant", { kind: "preview", preview });
        return ok({ said: "I wrote it. Look it over, then say yes.", preview });
      }
      case "start_recording":
      case "routine_draft_send":
        return ok({ said: "I've put that where you can confirm it." });
      case "t3_pr_merge":
      case "jira_delete_issue":
      case "jira_release_version":
      case "t3_project_remove":
      case "t3_connect": {
        const preview = { id: nextTurn++, op, verdict: "slide", title: "Are you sure?", danger: "Can't be undone", summary: op, blocks: [], yes: { label: "Slide to confirm", op: "pending_confirm", params: {} }, no: { label: "Cancel", op: "pending_discard", params: {} } };
        preview.yes.params.action = preview.id;
        preview.no.params.action = preview.id;
        emit("assistant", { kind: "preview", preview });
        return ok({ said: "That can't be taken back, so I need your slide.", preview });
      }
      case "pending_confirm": {
        const p = claimPreview(params.action);
        if (!p) return fail("not_found", "That's already been dealt with.");
        ran(p.op || "pending_confirm");
        ran("pending_confirm");
        emit("pending", { id: p.id, state: "confirmed" });
        const detail = p.op === "t3_pr_merge" ? "Merged PR 412" : "Sent to Jazer";
        if (p.turn) emit("assistant", { kind: "receipt", topic: p.topic, turn: p.turn, receipt: { id: `r-${p.id}`, title: detail, detail: p.op === "t3_pr_merge" ? "Return URL survives the token swap" : "“Re: payout file”" } });
        return ok({ said: p.op === "t3_pr_merge" ? "Merged." : "Sent.", undo_seconds: p.op === "t3_pr_merge" ? 0 : 0 });
      }
      case "pending_discard": {
        const p = claimPreview(params.action);
        if (!p) return fail("not_found", "That's already been dealt with.");
        emit("pending", { id: p.id, state: "discarded" });
        return ok({ said: "Dropped it." });
      }
      case "phone_state":
        return ok({ said: "Here is what is on your phone.", ...stateBody(device) });
      case "phone_set": {
        if (!SETTINGS_KEYS.includes(params.key)) return fail("bad_request", "I don't know that notification choice.");
        const [a, b] = String(params.key).split(".");
        if (b) S.settings[a][b] = !!params.value;
        else S.settings[a] = params.value;
        ran(op);
        return ok({ said: "Done.", settings: S.settings });
      }
      case "topic_delete": {
        const i = S.topics.findIndex((t) => String(t.id) === String(params.topic));
        if (i < 0) return fail("not_found", "There's no topic with that number.");
        const [gone] = S.topics.splice(i, 1);
        ran(op);
        return ok({ said: `Deleted ${gone.title || "that tab"} and everything said in it.` });
      }
      case "phone_rename": {
        const name = String(params.name || "").trim().slice(0, 40);
        if (!name) return fail("bad_request", "Give the phone a name.");
        device.name = name;
        ran(op);
        return ok({ said: `Named it ${name}.` });
      }
      case "phone_test": {
        if (!subs.has(device.id)) return fail("not_ready", "This phone isn't signed up for notifications yet.", { reason: "no_subscription" });
        pushes.push({ device: device.id, id: "test", line: "Katniss test: this reached your phone." });
        ran(op);
        return ok({ said: "I sent a test notification." });
      }
      case "phone_token":
        return ok({ said: "Here is the shortcut's own token.", token: SHORTCUT_TOKEN });
      case "phone_revoke": {
        if (params.device && params.device !== "self") return fail("forbidden", "A phone can remove only itself.", { reason: "self_only" });
        devices.delete(sha(device.token));
        subs.delete(device.id);
        const s = streams.get(device.id);
        if (s) s.res.end();
        streams.delete(device.id);
        ran(op);
        return ok({ said: "This phone was removed." });
      }
      case "demo_error": {
        const code = CODES.includes(params.code) ? params.code : "internal";
        return fail(code, params.message || `Demo: ${code}.`, params.reason ? { reason: params.reason } : {});
      }
      default:
        return fail("unknown_op", `I don't know how to do "${op}" from the phone.`);
    }
  }

  function stateBody(dev) {
    return clone({
      topics: S.topics,
      previews: S.previews,
      attention: S.attention,
      today: S.today,
      presence: S.presence,
      settings: S.settings,
      devices: S.devices.map((d) => (d.self && dev ? { ...d, id: dev.id, name: dev.name } : d)),
      activity: S.activity,
      routines: S.routines,
      last_event: nextEvent - 1,
    });
  }

  // ---- http --------------------------------------------------------------------------------------------------

  const hostOk = (h) => {
    const p = server.address().port;
    // `--allow-host <name>`: a name a `tailscale serve` in front of the mock answers to (any port), for trying it on a phone.
    return h === `127.0.0.1:${p}` || h === `localhost:${p}` || allowHosts.includes(h.replace(/:\d+$/, ""));
  };
  const originOk = (o) => {
    if (!o) return true;
    const p = server.address().port;
    if (o === `http://127.0.0.1:${p}` || o === `http://localhost:${p}`) return true;
    const m = /^https:\/\/([^/:]+)(?::\d+)?$/.exec(o);
    return !!m && allowHosts.includes(m[1]);
  };

  const json = (res, status, body, headers = {}) => {
    const text = JSON.stringify(body);
    res.writeHead(status, { "Content-Type": "application/json", "Content-Length": Buffer.byteLength(text), "Cache-Control": "no-store", ...headers });
    res.end(text);
  };
  const readBody = (req, limit = 2_100_000) =>
    new Promise((resolve, reject) => {
      const parts = [];
      let n = 0;
      req.on("data", (c) => {
        n += c.length;
        if (n > limit) {
          reject(Object.assign(new Error("too large"), { code: "too_large" }));
          req.destroy();
        } else parts.push(c);
      });
      req.on("end", () => resolve(Buffer.concat(parts)));
      req.on("error", reject);
    });
  const readJson = async (req) => {
    const buf = await readBody(req);
    if (!buf.length) return {};
    return JSON.parse(buf.toString("utf8"));
  };

  function authed(req) {
    const m = /^Bearer (.+)$/.exec(req.headers.authorization || "");
    return m ? devices.get(sha(m[1])) || null : null;
  }

  async function handleApi(req, res, url) {
    stats.requests++;
    if (away === "drop") return req.socket.destroy();
    if (away === "gateway") {
      res.writeHead(502, { "Content-Type": "text/html" });
      return res.end("<h1>502 Bad Gateway</h1>");
    }
    if (away === "json" && url.pathname !== "/v1/hello") return json(res, 503, { ok: false, error: { code: "not_ready", reason: "asleep", message: "Your laptop is asleep." } });

    if (!hostOk(req.headers.host || "")) {
      stats.badHost++;
      return json(res, 421, { ok: false, error: { code: "forbidden", reason: "bad_host", message: "That isn't this laptop's address." } });
    }
    if (req.method !== "GET" && req.method !== "HEAD" && !originOk(req.headers.origin)) {
      stats.badOrigin++;
      return json(res, 403, { ok: false, error: { code: "forbidden", reason: "bad_origin", message: "That request came from somewhere else." } });
    }

    if (req.method === "GET" && url.pathname === "/v1/hello") {
      return json(res, 200, {
        ok: true,
        protocol: 1,
        origin: `http://${req.headers.host}`,
        laptop: LAPTOP_NAME,
        vapid: Buffer.from(randomBytes(65)).toString("base64url"),
        server_time: NOW,
        verdicts: VERDICTS,
        mock: true,
      });
    }

    // QR pairing handoff (PLAN A33.3): Safari stages the scanned code, the Home Screen app asks for it once. The real gateway keys it by
    // the phone's tailnet address; here every caller is the same address.
    if (req.method === "POST" && url.pathname === "/v1/pair/stage") {
      let body;
      try {
        body = await readJson(req);
      } catch {
        return json(res, 400, { ok: false, error: { code: "bad_request", message: "Send {\"code\": \"…\"}." } });
      }
      const c = String((body && body.code) || "").trim().toUpperCase();
      if (!/^[A-Z0-9]{8}$/.test(c)) return json(res, 400, { ok: false, error: { code: "bad_request", message: "The code is 8 letters and numbers." } });
      staged = c;
      return json(res, 200, { ok: true });
    }
    if (req.method === "GET" && url.pathname === "/v1/pair/staged") {
      const c = staged;
      staged = null;
      return json(res, 200, { ok: true, code: c });
    }

    if (req.method === "POST" && url.pathname === "/v1/pair") {
      let body;
      try {
        body = await readJson(req);
      } catch {
        return json(res, 400, { ok: false, error: { code: "bad_request", message: "That wasn't readable." } });
      }
      if (tries.n >= 5) return json(res, 403, { ok: false, error: { code: "forbidden", reason: "locked", message: "Too many tries. Ask her for a new code at the laptop." } });
      const code = String(body.code || "").toUpperCase().replace(/[^A-Z0-9]/g, "");
      if (pairUsed || code !== pairCode) {
        tries.n++;
        return json(res, 403, { ok: false, error: { code: "forbidden", reason: "bad_code", message: `That code isn't right. ${5 - tries.n} tries left.` } });
      }
      pairUsed = true;
      if (pairDelayMs) await new Promise((r) => setTimeout(r, pairDelayMs));
      if (pairDecision !== "yes") return json(res, 403, { ok: false, error: { code: "forbidden", reason: "declined", message: "Your laptop said no." } });
      const token = randomBytes(32).toString("hex");
      const dev = { id: `d-${randomBytes(3).toString("hex")}`, name: String(body.name || DEVICE_NAME).slice(0, 40), kind: "app", token };
      devices.set(sha(token), dev);
      return json(res, 200, { ok: true, device: { id: dev.id, name: dev.name }, token });
    }

    const dev = authed(req);
    if (!dev) return json(res, 401, { ok: false, error: { code: "forbidden", reason: "revoked", message: "This phone was removed." } });

    if (req.method === "GET" && url.pathname === "/v1/state") return json(res, 200, { ok: true, ...stateBody(dev) });

    if (req.method === "GET" && url.pathname.startsWith("/v1/item/")) {
      const item = ITEMS[decodeURIComponent(url.pathname.slice("/v1/item/".length))];
      if (!item) return json(res, 404, { ok: false, error: { code: "not_found", message: "That has already been dealt with." } });
      return json(res, 200, { ok: true, item: { ...clone(item), fetched_at: NOW } });
    }

    if (req.method === "GET" && url.pathname === "/v1/events") return stream(req, res, dev);

    if (req.method === "POST" && url.pathname === "/v1/op") {
      const now = Date.now();
      const list = (calls.get(dev.id) || []).filter((t) => now - t < 60_000);
      list.push(now);
      calls.set(dev.id, list);
      if (list.length > 60) {
        stats.rate++;
        return json(res, 429, { ok: false, error: { code: "busy", reason: "rate_limited", message: "Slow down a little. Try again in a moment." } });
      }
      let body;
      try {
        body = await readJson(req);
      } catch {
        return json(res, 400, { ok: false, error: { code: "bad_request", message: "That wasn't readable." } });
      }
      const key = req.headers["idempotency-key"];
      if (key) {
        const k = `${dev.id}:${key}`;
        const prior = seen.get(k);
        if (prior && Date.now() - prior.at < 600_000) {
          stats.replays++;
          return json(res, prior.status, prior.body, { "Idempotent-Replay": "true" });
        }
      }
      const r = await runOp(String(body.op || ""), body.params || {}, dev);
      if (key) seen.set(`${dev.id}:${key}`, { at: Date.now(), ...r });
      return json(res, r.status, r.body);
    }

    if (req.method === "POST" && url.pathname === "/v1/voice") return voice(req, res, dev);

    if (req.method === "POST" && url.pathname === "/v1/push") {
      let body;
      try {
        body = await readJson(req);
      } catch {
        return json(res, 400, { ok: false, error: { code: "bad_request", message: "That wasn't readable." } });
      }
      const sub = body.subscription;
      if (!sub || typeof sub.endpoint !== "string" || !/^https:\/\//.test(sub.endpoint)) return json(res, 400, { ok: false, error: { code: "bad_request", message: "That isn't a notification subscription." } });
      subs.set(dev.id, { endpoint: "(stored)" });
      return json(res, 200, { ok: true, said: "Notifications are set up." });
    }
    if (req.method === "DELETE" && url.pathname === "/v1/push") {
      subs.delete(dev.id);
      return json(res, 200, { ok: true });
    }

    if (req.method === "POST" && url.pathname === "/v1/shortcut") {
      let body;
      try {
        body = await readJson(req);
      } catch {
        return json(res, 400, { ok: false, error: { code: "bad_request", message: "That wasn't readable." } });
      }
      const text = String(body.text || "");
      const script = TURNS.find((t) => t.match.test(text));
      const say = script.steps.find((s) => s[1] === "say");
      return json(res, 200, { ok: true, said: say ? say[2].text : "Done.", state: "done" });
    }

    return json(res, 404, { ok: false, error: { code: "unknown_op", message: "There's nothing at that address." } });
  }

  function stream(req, res, dev) {
    const old = streams.get(dev.id);
    if (old) {
      try {
        old.res.end();
      } catch {}
    }
    res.writeHead(200, { "Content-Type": "text/event-stream; charset=utf-8", "Cache-Control": "no-cache, no-transform", Connection: "keep-alive", "X-Accel-Buffering": "no" });
    res.write("retry: 2000\n\n");
    const last = req.headers["last-event-id"];
    if (last !== undefined && last !== "") {
      const n = Number(last);
      const first = events.length ? events[0].id : nextEvent;
      if (Number.isNaN(n) || n < first - 1) {
        stats.resyncs++;
        res.write("event: resync\ndata: {}\n\n");
      } else {
        for (const ev of events) if (ev.id > n) write(res, ev);
      }
    }
    streams.set(dev.id, { res });
    req.on("close", () => {
      if (streams.get(dev.id) && streams.get(dev.id).res === res) streams.delete(dev.id);
    });
  }

  async function voice(req, res, dev) {
    const turn = req.headers["x-voice-turn"];
    const seq = Number(req.headers["x-voice-seq"]);
    if (!turn || Number.isNaN(seq)) return json(res, 400, { ok: false, error: { code: "bad_request", message: "That recording had no turn on it." } });
    if (req.headers["x-voice-cancel"] === "1") {
      voices.delete(turn);
      return json(res, 200, { ok: true });
    }
    let buf;
    try {
      buf = await readBody(req);
    } catch {
      voices.delete(turn);
      return json(res, 413, { ok: false, error: { code: "bad_request", message: "That recording is too long. Keep it under a minute." } });
    }
    const v = voices.get(turn) || { bytes: 0, chunks: 0, mime: req.headers["content-type"], seqs: [] };
    v.bytes += buf.length;
    v.chunks += buf.length ? 1 : 0;
    v.seqs.push(seq);
    voices.set(turn, v);
    if (v.bytes > 2_000_000) {
      voices.delete(turn);
      return json(res, 413, { ok: false, error: { code: "bad_request", message: "That recording is too long. Keep it under a minute." } });
    }
    if (req.headers["x-voice-final"] !== "1") return json(res, 200, { ok: true });
    if (!v.bytes) return json(res, 200, { ok: false, error: { code: "bad_request", message: "I didn't hear anything. Hold the mic while you talk." } });
    const t = startTurn(VOICE_TEXT, { source: "phone_voice", voice: true });
    v.final = true;
    return json(res, 200, { ok: true, turn: t.turn, topic: t.topic });
  }

  async function control(req, res, url) {
    const q = url.searchParams;
    const send = (body = {}) => json(res, 200, { ok: true, ...body });
    switch (url.pathname) {
      case "/__mock/scenario":
        reset(q.get("name") || "idle");
        if (q.get("redirect")) {
          res.writeHead(302, { Location: q.get("redirect") });
          return res.end();
        }
        return send({ scenario: SC });
      case "/__mock/reset":
        reset(SC);
        return send({ scenario: SC });
      case "/__mock/asleep":
        away = q.get("mode") || "drop";
        if (away === "drop") closeStreams();
        return send({ away });
      case "/__mock/awake":
        away = "off";
        return send({ away });
      case "/__mock/kill-streams":
        closeStreams();
        return send();
      case "/__mock/emit": {
        const b = await readJson(req);
        const ev = emit(b.event, b.data);
        return send({ id: ev.id });
      }
      case "/__mock/presence": {
        const ev = emit("presence", { laptop: q.get("laptop") || "online", seen: NOW });
        return send({ id: ev.id });
      }
      case "/__mock/pair-code":
        return send({ code: pairCode, tries: tries.n });
      case "/__mock/pair-now": {
        const token = randomBytes(32).toString("hex");
        const dev = { id: `d-${randomBytes(3).toString("hex")}`, name: q.get("name") || DEVICE_NAME, kind: "app", token };
        devices.set(sha(token), dev);
        return send({ device: { id: dev.id, name: dev.name }, token });
      }
      case "/__mock/pair-decision":
        pairDecision = q.get("decision") === "no" ? "no" : "yes";
        return send({ pairDecision });
      case "/__mock/state":
        return send({
          scenario: SC,
          away,
          executed: clone(executed),
          stats: clone(stats),
          pushes: clone(pushes),
          devices: [...devices.values()].map((d) => ({ id: d.id, name: d.name })),
          events: events.length,
          lastEvent: nextEvent - 1,
          streams: streams.size,
          settings: clone(S.settings),
          subscriptions: subs.size,
          voices: [...voices.entries()].map(([k, v]) => ({ turn: k, bytes: v.bytes, chunks: v.chunks, mime: v.mime, seqs: v.seqs, final: !!v.final })),
        });
      default:
        return json(res, 404, { ok: false });
    }
  }

  async function serveStatic(req, res, url) {
    let p = decodeURIComponent(url.pathname);
    if (p === "/") p = "/index.html";
    const file = path.normalize(path.join(ROOT, p));
    if (!file.startsWith(ROOT)) {
      res.writeHead(403);
      return res.end();
    }
    try {
      let data = await readFile(file);
      // `/manifest.webmanifest?p=CODE`: the installed app starts with the code (QR pairing); anything not an 8-character code
      // gets the plain manifest, and nothing else of the query is echoed.
      let cache = "no-cache";
      if (p === "/manifest.webmanifest" && /^[A-Z0-9]{8}$/.test(url.searchParams.get("p") || "")) {
        data = Buffer.from(JSON.stringify({ ...JSON.parse(data.toString("utf8")), start_url: `/#p=${url.searchParams.get("p")}` }));
        cache = "no-store";
      }
      res.writeHead(200, {
        "Content-Type": TYPES[path.extname(file)] || "application/octet-stream",
        "Content-Length": data.length,
        "Cache-Control": cache,
        "Content-Security-Policy": CSP,
        "X-Content-Type-Options": "nosniff",
        "Referrer-Policy": "no-referrer",
        ...(p === "/sw.js" ? { "Service-Worker-Allowed": "/" } : {}),
      });
      res.end(req.method === "HEAD" ? undefined : data);
    } catch {
      res.writeHead(404, { "Content-Type": "text/plain" });
      res.end("Not found");
    }
  }

  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, "http://localhost");
      if (url.pathname.startsWith("/__mock/")) return await control(req, res, url);
      if (url.pathname.startsWith("/v1/")) return await handleApi(req, res, url);
      return await serveStatic(req, res, url);
    } catch (e) {
      log(`mock error: ${e && e.stack}`);
      if (!res.headersSent) json(res, 500, { ok: false, error: { code: "internal", message: "The mock gateway failed." } });
      else res.end();
    }
  });

  reset(SC);
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });
  const ping = setInterval(() => {
    for (const { res } of streams.values()) res.write(":ping\n\n");
  }, pingMs);
  ping.unref();

  const addr = server.address();
  return {
    port: addr.port,
    origin: `http://127.0.0.1:${addr.port}`,
    get code() {
      return pairCode;
    },
    reset,
    emit,
    state: () => ({ S, executed, stats, pushes }),
    setAway: (m) => {
      away = m;
      if (m === "drop") closeStreams();
    },
    killStreams: closeStreams,
    async close() {
      clearInterval(ping);
      closeStreams();
      server.closeAllConnections();
      await new Promise((r) => server.close(r));
    },
  };
}

if (import.meta.url === pathToFileURL(process.argv[1] || "").href) {
  const arg = (name, dflt) => {
    const i = process.argv.indexOf(`--${name}`);
    return i > 0 ? process.argv[i + 1] : dflt;
  };
  const m = await startMock({
    port: Number(arg("port", 8787)),
    scenario: arg("scenario", "idle"),
    speed: Number(arg("speed", 1)),
    pairDelayMs: Number(arg("pair-delay", 1500)),
    allowHosts: arg("allow-host", "") ? arg("allow-host", "").split(",") : [],
    log: (s) => console.error(s),
  });
  console.log(`phone mock gateway on ${m.origin}  (127.0.0.1 only; not the real gateway)`);
  console.log(`pairing code: ${m.code}   scenarios: ${Object.keys(SCENARIOS).join(", ")}`);
  console.log(`switch: ${m.origin}/__mock/scenario?name=inbox&redirect=/`);
}
