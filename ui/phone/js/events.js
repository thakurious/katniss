// GET /v1/events: Server-Sent Events read with fetch, because EventSource can't send the Authorization header
// (A33.3: Bearer, not cookies). `Last-Event-ID` makes a resume replay what was missed (A33.5); iOS suspends a
// backgrounded web app, so the page reconnects on `visibilitychange` (app.js calls reconnectNow()).
import { STREAM } from "./config.js";

// Incremental SSE parser: feed text, get complete events. {id, event, data (string), retry}
export function createParser() {
  let buf = "";
  let cur = { id: undefined, event: "message", data: [] };
  return {
    push(text) {
      buf += text;
      const out = [];
      for (;;) {
        const m = /\r\n|\n|\r/.exec(buf);
        if (!m) break;
        // a lone \r at the very end might be half of \r\n: wait for more
        if (m[0] === "\r" && m.index === buf.length - 1) break;
        const line = buf.slice(0, m.index);
        buf = buf.slice(m.index + m[0].length);
        if (line === "") {
          if (cur.data.length) out.push({ id: cur.id, event: cur.event, data: cur.data.join("\n") });
          cur = { id: cur.id, event: "message", data: [] };
          continue;
        }
        if (line.startsWith(":")) {
          out.push({ comment: line.slice(1).trim() });
          continue;
        }
        const i = line.indexOf(":");
        const field = i < 0 ? line : line.slice(0, i);
        let value = i < 0 ? "" : line.slice(i + 1);
        if (value.startsWith(" ")) value = value.slice(1);
        if (field === "data") cur.data.push(value);
        else if (field === "event") cur.event = value;
        else if (field === "id") cur.id = value;
      }
      return out;
    },
  };
}

// status: "connecting" | "open" | "closed" | "revoked" | "unreachable" | "gateway_down"
export function createEventStream({ fetch: f = globalThis.fetch.bind(globalThis), base = "", getToken, onEvent, onStatus = () => {}, onActivity = () => {}, sleepFn, now = () => Date.now() }) {
  let lastId = null;
  let running = false;
  let ctl = null;
  let loop = 0; // bumped on every (re)start so an old loop notices it was replaced
  let failures = 0;
  let watchdog = null;
  const wait = sleepFn || ((ms) => new Promise((r) => setTimeout(r, ms)));

  const stopWatchdog = () => {
    if (watchdog) clearTimeout(watchdog);
    watchdog = null;
  };
  const kick = (c) => {
    stopWatchdog();
    watchdog = setTimeout(() => c.abort(), STREAM.deadAfterMs);
  };

  async function once(myLoop) {
    ctl = new AbortController();
    const c = ctl;
    onStatus("connecting");
    const headers = { Accept: "text/event-stream" };
    const token = await getToken();
    if (token) headers.Authorization = `Bearer ${token}`;
    if (lastId !== null) headers["Last-Event-ID"] = lastId;
    let res;
    try {
      res = await f(`${base}/v1/events`, { headers, signal: c.signal });
    } catch {
      if (myLoop !== loop) return "replaced";
      onStatus("unreachable");
      return "retry";
    }
    if (res.status === 401) {
      onStatus("revoked");
      return "stop";
    }
    if (!res.ok || !res.body) {
      onStatus(res.status >= 502 && res.status <= 504 ? "gateway_down" : "unreachable");
      return "retry";
    }
    failures = 0;
    onStatus("open");
    kick(c);
    const parser = createParser();
    const dec = new TextDecoder();
    const reader = res.body.getReader();
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        kick(c);
        onActivity(now());
        for (const ev of parser.push(dec.decode(value, { stream: true }))) {
          if (ev.comment !== undefined) continue;
          if (ev.id !== undefined && ev.id !== "") lastId = ev.id;
          let data = null;
          try {
            data = JSON.parse(ev.data);
          } catch {
            continue;
          }
          onEvent({ id: ev.id, event: ev.event, data });
        }
      }
    } catch {
      /* aborted or dropped */
    } finally {
      stopWatchdog();
      try {
        reader.releaseLock();
      } catch {}
    }
    if (myLoop !== loop) return "replaced";
    onStatus("unreachable");
    return "retry";
  }

  async function run(myLoop) {
    while (running && myLoop === loop) {
      const r = await once(myLoop);
      if (r === "stop" || r === "replaced" || !running || myLoop !== loop) return;
      const wait_ms = STREAM.backoffMs[Math.min(failures, STREAM.backoffMs.length - 1)];
      failures++;
      await wait(wait_ms);
    }
  }

  return {
    get lastId() {
      return lastId;
    },
    get running() {
      return running;
    },
    start() {
      if (running) return;
      running = true;
      failures = 0;
      run(++loop);
    },
    // The page came back to the front, or the network changed: drop the old stream and resume by id at once.
    reconnectNow() {
      if (!running) return this.start();
      if (ctl) ctl.abort();
      stopWatchdog();
      failures = 0;
      run(++loop);
    },
    stop() {
      running = false;
      loop++;
      if (ctl) ctl.abort();
      stopWatchdog();
      onStatus("closed");
    },
    forget() {
      lastId = null;
    },
    // After /v1/state: resume from the event the picture was taken at.
    setLastId(id) {
      lastId = id === null || id === undefined ? null : String(id);
    },
  };
}
