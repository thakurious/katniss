#!/usr/bin/env node
// A stand-in for the watch endpoint (PLAN A33.11), to try the Apple Watch Shortcut before the real one exists. Node built-ins
// only. It answers ONE route, `POST /v1/watch`, with canned words: no daemon, no real data, nothing it can do. It is its own
// small server on purpose: it is the only thing meant to be put behind `tailscale funnel` (a public address), so even a
// mistake in the funnel command exposes canned strings and a bearer check, not the phone app's mock or anything else.
//
//   node scripts/phone-mock-watch.mjs [--port 8788] [--token <token>] [--per-minute 30]
//   tailscale funnel --bg --https=10000 http://127.0.0.1:8788        (run by you; `tailscale funnel reset` takes it down)
//
// The shapes are the real endpoint's (PLAN A33.11): request `{text}` with `Authorization: Bearer <token>`; reply
// `{ok, said, state: "done" | "preview"}` or `{ok: false, error: {code, message}}` with a code from the closed set.
import { createServer } from "node:http";
import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { pathToFileURL } from "node:url";

const BODY_MAX = 2048;
const TEXT_MAX = 400;
const SAID_MAX = 240;
const sha = (s) => createHash("sha256").update(String(s)).digest();

export function reply(text) {
  const t = String(text).trim();
  if (/\b(send|delete|merge|post|remove|pay|transfer)\b/i.test(t)) return { said: "I've put that in Katniss for you to confirm.", state: "preview" };
  if (/stand ?up/i.test(t)) return { said: "Mock: yesterday you merged the phone app; today the gateway and the watch.", state: "done" };
  if (/todo|plate|today/i.test(t)) return { said: "Mock: three things today. The pacing report is due.", state: "done" };
  if (/timer|minutes?/i.test(t)) return { said: "Mock: timer set.", state: "done" };
  return { said: `Mock: I heard ${t.slice(0, 120)}.`.slice(0, SAID_MAX), state: "done" };
}

export async function startWatchMock({ port = 0, token = randomBytes(32).toString("base64url"), perMinute = 30, failuresPerMinute = 20, log = () => {} } = {}) {
  const want = sha(token);
  let okTimes = [];
  let badTimes = [];
  const within = (arr, now) => arr.filter((t) => now - t < 60_000);
  const send = (res, status, body) => {
    const text = JSON.stringify(body);
    res.writeHead(status, { "Content-Type": "application/json", "Content-Length": Buffer.byteLength(text), "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" });
    res.end(text);
  };
  const fail = (res, status, code, message) => send(res, status, { ok: false, error: { code, message } });

  const server = createServer((req, res) => {
    const now = Date.now();
    // one route; nothing else exists here, and nothing says what else might
    if (req.method !== "POST" || !req.url || req.url.split("?")[0] !== "/v1/watch") {
      res.writeHead(404, { "Content-Type": "text/plain", "Cache-Control": "no-store" });
      return res.end("Not found");
    }
    badTimes = within(badTimes, now);
    if (badTimes.length >= failuresPerMinute) return fail(res, 429, "busy", "Too many tries. Wait a minute.");
    const auth = String(req.headers.authorization || "");
    const given = auth.startsWith("Bearer ") ? auth.slice(7) : "";
    if (!given || !timingSafeEqual(sha(given), want)) {
      badTimes.push(now);
      log(`401 (${badTimes.length} in the last minute)`);
      return fail(res, 401, "forbidden", "No.");
    }
    okTimes = within(okTimes, now);
    if (okTimes.length >= perMinute) return fail(res, 429, "busy", "That's a lot at once. Try again in a minute.");
    okTimes.push(now);
    let size = 0;
    const chunks = [];
    req.on("data", (c) => {
      size += c.length;
      if (size > BODY_MAX) {
        fail(res, 413, "bad_request", "That is too long for the watch.");
        req.destroy();
      } else chunks.push(c);
    });
    req.on("end", () => {
      if (res.writableEnded) return;
      let body;
      try {
        body = JSON.parse(Buffer.concat(chunks).toString("utf8"));
      } catch {
        return fail(res, 400, "bad_request", "Send {\"text\": \"…\"}.");
      }
      const text = body && typeof body.text === "string" ? body.text.trim() : "";
      if (!text || text.length > TEXT_MAX) return fail(res, 400, "bad_request", `Say something up to ${TEXT_MAX} characters.`);
      const r = reply(text);
      log(`200 ${r.state} (${text.length} characters)`);
      send(res, 200, { ok: true, said: r.said, state: r.state });
    });
  });
  server.requestTimeout = 10_000;
  server.headersTimeout = 10_000;
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });
  return { port: server.address().port, token, close: () => new Promise((r) => (server.closeAllConnections(), server.close(r))) };
}

if (import.meta.url === pathToFileURL(process.argv[1] || "").href) {
  const arg = (name, dflt) => {
    const i = process.argv.indexOf(`--${name}`);
    return i > 0 ? process.argv[i + 1] : dflt;
  };
  const m = await startWatchMock({ port: Number(arg("port", 8788)), token: arg("token", undefined), perMinute: Number(arg("per-minute", 30)), log: (s) => console.error(`${new Date().toTimeString().slice(0, 8)} ${s}`) });
  console.log(`watch mock on http://127.0.0.1:${m.port}/v1/watch  (127.0.0.1 only; one route; canned answers; no real data)`);
  console.log(`token: ${m.token}`);
  console.log(`public (you run it):  tailscale funnel --bg --https=10000 http://127.0.0.1:${m.port}`);
  console.log(`take it down:         tailscale funnel reset`);
}
