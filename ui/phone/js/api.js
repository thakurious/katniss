// The gateway's HTTP, as the phone speaks it (PLAN A33.5). No logic about what a phone may do lives here: the daemon
// decides, and this only carries requests, the Authorization token and the Idempotency-Key (V7), and sorts the
// failures into what the person is told (A33.9).
import { REQUEST } from "./config.js";
import { sleep, uuid } from "./util.js";

// What went wrong reaching the laptop, in the closed set the away screens use.
//   unreachable  the request never got an answer: the laptop is asleep or this phone is off the tailnet
//   gateway_down tailscale answered for a gateway that isn't running (a 502/503/504 that isn't ours)
//   revoked      401: this phone was removed
export class ReachError extends Error {
  constructor(kind, detail = "") {
    super(`${kind}${detail ? `: ${detail}` : ""}`);
    this.kind = kind;
  }
}

const jsonOrNull = async (res) => {
  const text = await res.text();
  if (!text) return null;
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
};

export function createApi({ fetch: f = globalThis.fetch.bind(globalThis), base = "", store, onRevoked = () => {}, onReach = () => {}, onToken = () => {}, sleepFn = sleep, makeKey = uuid } = {}) {
  let token = null;
  const tokenReady = store ? store.get("token").then((t) => (token = t || null)) : Promise.resolve();

  async function headers(extra = {}, auth = true) {
    await tokenReady;
    const h = { Accept: "application/json", ...extra };
    if (auth && token) h.Authorization = `Bearer ${token}`;
    return h;
  }

  async function rotate(res) {
    const next = res.headers.get("katniss-token");
    if (next && next !== token) {
      token = next;
      if (store) await store.set("token", next);
      onToken(next);
    }
  }

  // One request; returns {status, body}. Throws ReachError for what isn't an answer from the gateway.
  async function send(path, { method = "GET", body, headers: extra, auth = true, signal, timeoutMs = REQUEST.timeoutMs, raw = false } = {}) {
    const h = await headers(extra, auth);
    const init = { method, headers: h, signal };
    if (body !== undefined) {
      if (raw) init.body = body;
      else {
        init.body = JSON.stringify(body);
        h["Content-Type"] = "application/json";
      }
    }
    const ctl = !signal && typeof AbortController !== "undefined" ? new AbortController() : null;
    if (ctl) init.signal = ctl.signal;
    const timer = ctl ? setTimeout(() => ctl.abort(), timeoutMs) : null;
    let res;
    try {
      res = await f(base + path, init);
    } catch (e) {
      onReach(false);
      throw new ReachError("unreachable", e && e.name);
    } finally {
      if (timer) clearTimeout(timer);
    }
    const data = await jsonOrNull(res);
    if (res.status === 401) {
      token = null;
      if (store) await store.del("token");
      const reason = data && data.error && data.error.reason;
      onRevoked(reason || "revoked");
      throw new ReachError("revoked", reason || "");
    }
    if ([502, 503, 504].includes(res.status) && !(data && data.error)) {
      onReach(false);
      throw new ReachError("gateway_down", String(res.status));
    }
    onReach(true);
    await rotate(res);
    return { status: res.status, body: data };
  }

  return {
    get token() {
      return token;
    },
    async setToken(t) {
      token = t;
      if (store) await (t ? store.set("token", t) : store.del("token"));
    },
    async hasToken() {
      await tokenReady;
      return !!token;
    },

    hello: () => send("/v1/hello", { auth: false }).then((r) => r.body),
    state: () => send("/v1/state").then((r) => r.body),
    item: (id) => send(`/v1/item/${encodeURIComponent(id)}`).then((r) => r.body),

    // QR pairing: Safari leaves the scanned code with the gateway for this phone's Home Screen app (iOS keeps their storage apart and
    // does not hand the app the address it was added from); the app asks once on its first launch. Neither call pairs anything.
    async stagePair(code) {
      try {
        await send("/v1/pair/stage", { method: "POST", body: { code }, auth: false, timeoutMs: 8000 });
      } catch {
        /* the typed code still works */
      }
    },
    async stagedPair() {
      try {
        const { body } = await send("/v1/pair/staged", { auth: false, timeoutMs: 8000 });
        return body && body.ok && typeof body.code === "string" ? body.code : null;
      } catch {
        return null;
      }
    },
    // POST /v1/pair {code, name} → {device, token}; the laptop's own yes is waited for inside this call.
    async pair({ code, name }) {
      const { body } = await send("/v1/pair", { method: "POST", body: { code, name }, auth: false, timeoutMs: 300_000 });
      if (body && body.ok && body.token) await this.setToken(body.token);
      return body;
    },

    // POST /v1/op {op, params} with an Idempotency-Key. A dropped connection is retried once with the same key, so
    // the op runs once. The reply is the socket's: {ok, said, …} or {ok:false, error:{code, message, reason?}}.
    async op(op, params = {}, { key = makeKey(), retries = REQUEST.retries } = {}) {
      let attempt = 0;
      for (;;) {
        try {
          const { body } = await send("/v1/op", { method: "POST", body: { op, params }, headers: { "Idempotency-Key": key } });
          return body || { ok: false, error: { code: "internal", message: "The laptop sent nothing back. Try again." } };
        } catch (e) {
          if (!(e instanceof ReachError) || e.kind !== "unreachable" || attempt >= retries) throw e;
          attempt++;
          await sleepFn(REQUEST.retryDelayMs);
        }
      }
    },

    // One piece of hold-to-talk audio (A33.8). The same turn id and a rising seq make a retry harmless.
    async voice({ turn, seq, final = false, cancel = false, mime, body }) {
      const h = {
        "Content-Type": mime,
        "X-Voice-Turn": turn,
        "X-Voice-Seq": String(seq),
        "X-Voice-Final": final ? "1" : "0",
      };
      if (cancel) h["X-Voice-Cancel"] = "1";
      const { body: out } = await send("/v1/voice", { method: "POST", body, raw: true, headers: h, timeoutMs: 60_000 });
      return out;
    },

    subscribePush: (subscription) => send("/v1/push", { method: "POST", body: { subscription } }).then((r) => r.body),
    unsubscribePush: () => send("/v1/push", { method: "DELETE" }).then((r) => r.body),
  };
}
