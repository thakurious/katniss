// The app's brain, with no DOM in it: pairing, the stream, the model, requests, previews, away states, settings,
// push, voice. The screens (screens.js) read `ctl.ui` and the model and call the methods here; nothing is computed
// only in a view (V1), and what a phone may do is the daemon's decision, shown here, never made here (A33.4).
import { createApi, ReachError } from "./api.js";
import { createComposer } from "./composer.js";
import { ITEM_ID, STATE_SHARE_MS, TOAST } from "./config.js";
import { createEventStream } from "./events.js";
import { createModel } from "./model.js";
import { disablePush, enablePush, pushState, PUSH_WORDS } from "./push.js";
import { createStore } from "./store.js";
import { confirmMode, NEEDS_LAPTOP, refusal } from "./verdict.js";
import { createVoice, micError } from "./voice.js";

const REVOKED_WORDS = "This phone was removed.";

export function createController({ fetch: f = globalThis.fetch.bind(globalThis), base = "", store = createStore(), env = {}, makeKey, sleepFn, now: clock = () => Date.now() } = {}) {
  let skew = 0;
  const now = () => clock() + skew;
  const model = createModel({ now });
  const listeners = new Set();

  const ui = {
    // unpaired | allow (paired, naming it and asking for permissions) | ready
    session: "booting",
    notice: null, // a line shown on the pairing screen ("This phone was removed.")
    pair: { busy: false, error: "" },
    hello: null,
    conn: "connecting", // connecting | online | asleep | unreachable | gateway_down
    lastSeen: null,
    screen: { name: "console", arg: null }, // console | inbox | today | settings | may | siri | item | activity | watch
    item: null, // {id, loading, item, error}
    sheet: null, // {type: "preview", id} | {type: "quiet"} | ...
    toast: null, // {text, tone, undo, until}
    voice: { state: "idle", level: 0, error: null, startedAt: 0, latched: false },
    push: { state: "unsupported", words: "", registered: null }, // registered: the laptop has this phone's subscription (null: not known yet)
    device: null, // {id, name}
    shortcut: { token: null, busy: false },
    mic: "unknown", // unknown | granted | denied | unsupported (what the person answered, not what iOS remembers)
    draftLate: null,
  };

  const change = () => listeners.forEach((fn) => fn());
  model.subscribe(change);

  let toastTimer = null;
  function toast(text, { tone = "info", undo = null, ms } = {}) {
    if (toastTimer) clearTimeout(toastTimer);
    const long = tone === "danger" || !!undo;
    ui.toast = { text, tone, undo };
    toastTimer = setTimeout(() => {
      ui.toast = null;
      change();
    }, ms ?? (long ? TOAST.longMs : TOAST.okMs));
    change();
  }

  // ---- the pieces -------------------------------------------------------------------------------------------

  const api = createApi({
    fetch: f,
    base,
    store,
    makeKey,
    sleepFn,
    onRevoked: () => {
      if (ui.session === "ready" || ui.session === "allow") toUnpaired(REVOKED_WORDS);
    },
    onReach: (reached) => {
      if (reached && ui.conn !== "online" && stream.running && streamStatus === "open") setConn();
    },
  });

  let streamStatus = "connecting";
  let lastSeenWrite = 0;
  const stream = createEventStream({
    fetch: f,
    base,
    getToken: async () => {
      await api.hasToken();
      return api.token;
    },
    sleepFn,
    onEvent: (ev) => {
      if (ev.event === "resync") {
        model.apply(ev);
        refreshState({ force: true });
        return;
      }
      model.apply(ev);
      if (ev.event === "presence") setConn();
    },
    onStatus: (s) => {
      streamStatus = s;
      if (s === "revoked") return toUnpaired(REVOKED_WORDS);
      setConn();
    },
    onActivity: (t) => {
      ui.lastSeen = t;
      if (t - lastSeenWrite > 10_000) {
        lastSeenWrite = t;
        store.set("lastSeen", t);
      }
    },
  });

  function setConn() {
    const before = ui.conn;
    let c;
    if (streamStatus === "open") c = model.data.presence.laptop === "asleep" ? "asleep" : "online";
    else if (streamStatus === "gateway_down") c = "gateway_down";
    else if (streamStatus === "connecting" && (before === "connecting" || before === "online")) c = before;
    else c = "unreachable";
    ui.conn = c;
    if (before !== c) {
      change();
      if (c === "online" && before !== "online" && before !== "connecting") onBack();
    }
  }

  const composer = createComposer({
    reachable: () => ui.conn === "online" || ui.conn === "connecting",
    send: (text) => sendTurn(text),
    now,
  });
  composer.subscribe(change);

  async function onBack() {
    try {
      await refreshState({ force: true });
    } catch {}
    const r = await composer.onBack();
    if (r.sent) {
      ui.draftLate = r.words;
      toast(r.words, { tone: "ok" });
    }
  }

  const levelListeners = new Set();
  const voice = createVoice({
    api,
    env: {
      mediaDevices: env.mediaDevices,
      AudioContext: env.AudioContext,
      AudioWorkletNode: env.AudioWorkletNode,
      MediaRecorder: env.MediaRecorder,
      workletUrl: env.workletUrl || "/js/pcm-worklet.js",
    },
    now,
    onState: (state, error) => {
      ui.voice.state = state;
      ui.voice.error = error;
      if (state === "listening") ui.voice.startedAt = now();
      if (state === "idle" || state === "error") {
        ui.voice.level = 0;
        ui.voice.latched = false;
      }
      change();
    },
    onLevel: (l) => {
      ui.voice.level = l;
      levelListeners.forEach((fn) => fn(l)); // her light moves without redrawing the screen
    },
  });

  // ---- session ----------------------------------------------------------------------------------------------

  async function toUnpaired(notice = null) {
    stream.stop();
    await api.setToken(null);
    await store.clearAll();
    model.reset();
    ui.session = "unpaired";
    ui.notice = notice;
    ui.device = null;
    ui.sheet = null;
    ui.screen = { name: "console", arg: null };
    change();
  }

  // Allowed on this phone but unknown to the laptop: try to sign up quietly, once a launch (iOS may want a tap: the Settings row then says so).
  let reconciled = false;
  async function reconcilePush() {
    if (reconciled || ui.push.registered !== false) return;
    if (!ui.hello || !ui.hello.vapid || !env.Notification || env.Notification.permission !== "granted") return;
    reconciled = true;
    try {
      const r = await enablePush({ env: { Notification: env.Notification, hasPushManager: !!env.hasPushManager, standalone: env.standalone, isIOS: env.isIOS, registration: env.registration }, api, vapidKey: ui.hello.vapid });
      if (r && r.ok) await refreshState({ force: true });
    } catch {
      /* the row offers it */
    }
  }

  function refreshPush() {
    ui.push.state = pushState({
      Notification: env.Notification,
      hasPushManager: !!env.hasPushManager,
      standalone: env.standalone,
      isIOS: env.isIOS,
    });
    ui.push.words = PUSH_WORDS[ui.push.state] || "";
  }

  // One picture of the laptop at a time: a tab tap, a resync and a redraw asking within a second share the answer (the first version
  // asked 5 times in a second); what follows an action of the person's own asks fresh (`force`).
  let stateFlight = null;
  function refreshState({ force = false } = {}) {
    if (stateFlight && !force) return stateFlight;
    const run = (async () => {
      const s = await api.state();
      if (s && s.ok) {
        model.load(s);
        stream.setLastId(s.last_event);
        const me = (s.devices || []).find((d) => d.self);
        if (me) {
          ui.device = { id: me.id, name: me.name };
          ui.push.registered = !!me.push;
        }
      }
      return s;
    })();
    stateFlight = run;
    const done = () => setTimeout(() => stateFlight === run && (stateFlight = null), STATE_SHARE_MS);
    run.then(done, done);
    return run;
  }

  // What iOS already knows about the microphone, where it will say (the Permissions API); otherwise it stays unknown
  // until the person taps Allow or holds the mic.
  async function refreshMic() {
    try {
      const q = env.permissions && (await env.permissions.query({ name: "microphone" }));
      if (q && (q.state === "granted" || q.state === "denied")) ui.mic = q.state;
    } catch {}
  }

  async function boot() {
    refreshPush();
    refreshMic();
    ui.lastSeen = (await store.get("lastSeen")) || null;
    try {
      const hello = await api.hello();
      ui.hello = hello;
      if (hello && hello.server_time) skew = hello.server_time - clock();
    } catch (e) {
      ui.hello = null;
      if (!(e instanceof ReachError)) throw e;
    }
    if (!(await api.hasToken())) {
      ui.session = "unpaired";
      change();
      return;
    }
    ui.device = (await store.get("device")) || null;
    ui.session = "ready";
    change();
    try {
      await refreshState();
    } catch (e) {
      if (!(e instanceof ReachError)) throw e;
    }
    reconcilePush();
    stream.start();
    openFromLocation();
  }

  // ---- pairing ----------------------------------------------------------------------------------------------

  const CODE = /^[A-Z0-9]{8}$/;
  const normCode = (s) => String(s || "").toUpperCase().replace(/[^A-Z0-9]/g, "");

  async function pair(codeRaw, name = "iPhone") {
    const code = normCode(codeRaw);
    if (!CODE.test(code)) {
      ui.pair.error = "The code is 8 letters and numbers. Check your laptop's screen.";
      change();
      return { ok: false };
    }
    ui.pair = { busy: true, error: "" };
    change();
    try {
      const r = await api.pair({ code, name });
      if (r && r.ok) {
        ui.device = r.device;
        await store.set("device", r.device);
        ui.session = "allow";
        ui.notice = null;
        ui.pair = { busy: false, error: "" };
        change();
        return { ok: true };
      }
      ui.pair = { busy: false, error: (r && r.error && r.error.message) || "That didn't work. Ask her for a new code." };
    } catch (e) {
      ui.pair = {
        busy: false,
        error: e instanceof ReachError ? (e.kind === "gateway_down" ? "The phone gateway is stopped on your laptop." : "Can't reach your laptop. Open Tailscale and try again.") : "That didn't work. Try again.",
      };
    }
    change();
    return { ok: false };
  }

  // The "Almost done" step: the name, then in.
  async function finishSetup(name) {
    const n = (name || "").trim();
    if (n && ui.device && n !== ui.device.name) {
      const r = await api.op("phone_rename", { name: n }).catch(() => null);
      if (r && r.ok) {
        ui.device = { ...ui.device, name: n };
        await store.set("device", ui.device);
      }
    }
    ui.session = "ready";
    change();
    try {
      await refreshState();
    } catch {}
    stream.start();
    openFromLocation();
  }

  // ---- requests ---------------------------------------------------------------------------------------------

  // A typed request, a chip or a voice transcript: a card at once, then the laptop's own.
  async function sendTurn(text) {
    const topicId = model.data.activeTopic;
    const local = model.startLocal({ text, topicId });
    try {
      const r = await api.op("assistant_turn", { text, topic: topicId ?? undefined, source: "phone" });
      if (r.ok) {
        model.adopt(local, r.turn, r.topic);
        if (r.topic !== undefined) model.setActive(r.topic);
        return { ok: true, turn: r.turn };
      }
      const why = refusal(r.error);
      model.failLocal(local, r.error);
      if (why.kind === "laptop") return { ok: false, refused: true };
      toast(why.title, { tone: "danger" });
      return { ok: false };
    } catch (e) {
      model.dropTurn(local);
      throw e;
    }
  }

  async function ask(text) {
    ui.screen = { name: "console", arg: null };
    const r = await composer.submit(text).catch((e) => {
      if (e instanceof ReachError) return { sent: false, reason: "away", words: awayWords(e) };
      throw e;
    });
    if (!r.sent && r.reason === "away") {
      composer.setDraft(text);
      toast(r.words, { tone: "danger" });
    }
    return r;
  }

  const awayWords = (e) => (e.kind === "gateway_down" ? "The phone gateway is stopped." : "Can't reach your laptop. Nothing was sent.");

  // Any button that is an op: a receipt's Move back, an Inbox answer, a chip that names an op.
  async function runOp(op, params = {}, { quiet = false } = {}) {
    try {
      const r = await api.op(op, params);
      if (r.ok) {
        // A local change says how to take it back (V6): the toast carries it, and a receipt keeps its button.
        if (!quiet && r.said) toast(r.said, { tone: "ok", undo: r.undo && r.undo.op ? r.undo : null });
        if (r.preview) model.apply({ event: "assistant", data: { kind: "preview", preview: r.preview } });
        return r;
      }
      const why = refusal(r.error);
      ui.notice = null;
      if (why.kind === "laptop") showLaptop(why);
      else toast(why.title, { tone: "danger" });
      return r;
    } catch (e) {
      if (e instanceof ReachError) {
        if (e.kind !== "revoked") toast(awayWords(e), { tone: "danger" });
        return { ok: false, error: { code: "not_ready", reason: e.kind } };
      }
      throw e;
    }
  }

  ui.refusal = null;
  function showLaptop(why) {
    ui.refusal = why;
    ui.sheet = null;
    ui.screen = { name: "console", arg: null };
    change();
  }

  // A button of a card or item: {label, say} asks her; {op, params} runs the op; {review} opens a preview.
  async function press(button, ctx = {}) {
    if (button.review !== undefined) return openPreview(button.review);
    if (button.say && typeof button.say === "string") return ask(button.say);
    if (button.say === true) {
      ui.screen = { name: "console", arg: null };
      change();
      return { focus: true };
    }
    if (button.op) {
      const r = await runOp(button.op, button.params || {}, ctx);
      if (r && r.ok && ui.screen.name === "item") closeItem();
      // An undone change has no button left on its receipt (a second press would only say there is nothing to undo).
      if (r && r.ok && button.op === "assistant_undo") model.dropActions(button.op, button.params);
      return r;
    }
    return null;
  }

  // ---- previews: a tap or a slide is the person's yes (D31), by id, once -------------------------------------

  function modeFor(preview) {
    return confirmMode(preview, ui.hello);
  }

  function openPreview(id) {
    const p = model.previewById(id);
    if (!p) {
      toast("That's already been dealt with.");
      return null;
    }
    if (modeFor(p) === "laptop") {
      showLaptop(refusal({ code: "forbidden", reason: "needs_laptop", message: NEEDS_LAPTOP }));
      return null;
    }
    ui.sheet = { type: "preview", id };
    change();
    return p;
  }

  // gesture: "tap" | "slide". A slide-only preview is refused if it didn't come with a slide, here as well as in the view.
  async function answerPreview(preview, answer, gesture = "tap") {
    const mode = modeFor(preview);
    if (mode === "laptop") {
      const why = refusal({ code: "forbidden", reason: "needs_laptop", message: NEEDS_LAPTOP });
      showLaptop(why);
      return { ok: false, error: { code: "forbidden", reason: "needs_laptop" } };
    }
    const step = answer === "yes" ? preview.yes : preview.no;
    if (!step || !step.op) return { ok: false, error: { code: "bad_request", message: "That preview has nothing to answer." } };
    if (answer === "yes" && mode === "slide" && gesture !== "slide") {
      return { ok: false, error: { code: "forbidden", reason: "needs_slide", message: "Slide to confirm this one." } };
    }
    // The daemon decides what a tap may confirm: it is told which gesture this was (a slide-only preview refuses a tap there too).
    const params = answer === "yes" ? { ...(step.params || {}), gesture } : step.params || {};
    const r = await runOp(step.op, params, { quiet: true });
    if (r && r.ok) {
      ui.sheet = null;
      toast(r.said || (answer === "yes" ? "Done." : "Dropped it."), { tone: "ok", undo: r.undo || null });
      change();
    } else if (r && r.error && r.error.code === "not_found") {
      ui.sheet = null; // answered somewhere else already: it clears here too
      change();
    }
    return r;
  }

  function closeSheet() {
    ui.sheet = null;
    change();
  }

  // ---- items opened from the Inbox or a notification --------------------------------------------------------

  async function openItem(id, { fromNotification = false } = {}) {
    if (!ITEM_ID.test(String(id))) return;
    ui.screen = { name: "item", arg: id };
    ui.item = { id, loading: true, item: null, error: null, fromNotification };
    change();
    try {
      const r = await api.item(id);
      ui.item = r && r.ok ? { id, loading: false, item: r.item, error: null, fromNotification } : { id, loading: false, item: null, error: (r && r.error && r.error.message) || "That has already been dealt with.", fromNotification };
    } catch (e) {
      ui.item = { id, loading: false, item: null, error: e instanceof ReachError ? "Connect to Tailscale to read more." : "I couldn't open that.", fromNotification };
    }
    change();
  }

  function closeItem() {
    ui.item = null;
    ui.screen = { name: "inbox", arg: null };
    change();
  }

  // ?item=<id> (a tapped notification that opened the app) or a message from the service worker.
  function openFromLocation() {
    const search = (env.location && env.location.search) || "";
    const id = new URLSearchParams(search).get("item");
    if (id && ITEM_ID.test(id)) {
      if (env.history) env.history.replaceState(null, "", env.location.pathname);
      openItem(id, { fromNotification: true });
    }
  }

  // ---- navigation -------------------------------------------------------------------------------------------

  function go(name, arg = null) {
    ui.screen = { name, arg };
    ui.sheet = null;
    if (name === "inbox" || name === "today" || name === "settings" || name === "activity") refreshState().catch(() => {});
    change();
  }

  // ---- voice ------------------------------------------------------------------------------------------------

  async function holdStart() {
    ui.refusal = null;
    const r = await voice.start();
    // a microphone that is blocked or missing says so, in words, at once (never a silent failure)
    if (r && r.error && r.error.words) toast(r.error.words, { tone: "danger" });
    return r;
  }

  async function holdEnd() {
    const local = model.startLocal({ text: "", topicId: model.data.activeTopic, phase: "hearing" });
    const r = await voice.finish();
    if (r.error) {
      model.dropTurn(local);
      if (r.error.reach) toast(awayWords({ kind: r.error.reach }), { tone: "danger" });
      else if (r.error.words) toast(r.error.words, { tone: "danger" });
      return r;
    }
    model.adopt(local, r.turn, r.topic);
    if (r.topic !== undefined) model.setActive(r.topic);
    return r;
  }

  // ---- tabs: deleting one with everything said in it ----------------------------------------------------------------

  function askDeleteTopic(id) {
    const t = model.topic(id);
    ui.sheet = { type: "deleteTopic", topic: id, title: (t && t.title) || "" };
    change();
  }

  async function deleteTopic(id) {
    const r = await runOp("topic_delete", { topic: id }, { quiet: true });
    if (r && r.ok) {
      closeSheet();
      model.removeTopic(id);
      try {
        await refreshState({ force: true });
      } catch {
        /* the next state catches up */
      }
      toast(r.said || "Deleted.", { tone: "ok" });
    }
    return r;
  }

  async function holdCancel() {
    await voice.cancel();
  }

  // ---- settings ---------------------------------------------------------------------------------------------

  async function setSetting(key, value) {
    const s = model.data.settings;
    const before = JSON.stringify(s);
    if (s) {
      const [a, b] = key.split(".");
      if (b && s[a] && typeof s[a] === "object" && b in s[a]) s[a][b] = value;
      else if (!b && a in s) s[a] = value;
      change();
    }
    const r = await runOp("phone_set", { key, value }, { quiet: true });
    if (!r || !r.ok) {
      if (s) Object.assign(s, JSON.parse(before));
      change();
    } else if (r.settings) model.data.settings = r.settings;
    change();
    return r;
  }

  // "Send a test": when the laptop has no subscription for this phone (iOS was allowed before the laptop could take one, or the sign-up
  // was lost), sign up now, from this tap, and test again; never "turn it on in Settings" for something that already is on.
  async function sendTest() {
    const r = await runOp("phone_test", {}, { quiet: true });
    if (r && r.ok) {
      if (r.said) toast(r.said, { tone: "ok" });
      return r;
    }
    if (r && r.error && r.error.reason === "no_subscription" && pushState({ Notification: env.Notification, hasPushManager: !!env.hasPushManager, standalone: env.standalone, isIOS: env.isIOS }) !== "denied") {
      const e = await enableNotifications();
      if (e && e.ok) {
        await refreshState({ force: true });
        return runOp("phone_test", {});
      }
      return r;
    }
    toast((r && r.error && r.error.message) || "I couldn't send the test. Try again.", { tone: "danger" });
    return r;
  }

  async function enableNotifications() {
    const r = await enablePush({
      env: { Notification: env.Notification, hasPushManager: !!env.hasPushManager, standalone: env.standalone, isIOS: env.isIOS, registration: env.registration },
      api,
      vapidKey: ui.hello && ui.hello.vapid,
    });
    refreshPush();
    toast(r.words, { tone: r.ok ? "ok" : "danger" });
    return r;
  }

  async function disableNotifications() {
    await disablePush({ env: { registration: env.registration }, api });
    refreshPush();
  }

  async function revokeSelf() {
    const r = await api.op("phone_revoke", { device: "self" }).catch((e) => ({ ok: false, error: { message: e.message } }));
    if (r && r.ok) await toUnpaired(REVOKED_WORDS);
    else toast((r && r.error && r.error.message) || "I couldn't remove this phone. Try again.", { tone: "danger" });
    return r;
  }

  // The "Allow the microphone" tap on the first-run page: open it once, stop it at once.
  async function allowMic() {
    if (!env.mediaDevices || !env.mediaDevices.getUserMedia) ui.mic = "unsupported";
    else {
      try {
        const stream = await env.mediaDevices.getUserMedia({ audio: true });
        for (const t of stream.getTracks()) t.stop();
        ui.mic = "granted";
      } catch (e) {
        ui.mic = micError(e).code === "denied" ? "denied" : "unsupported";
      }
    }
    change();
    return ui.mic;
  }

  // Stop the request in front (the Stop button while she works).
  async function stop() {
    const d = model.deck();
    const turn = d.cards[d.index];
    if (!turn || turn.local) return null;
    return runOp("assistant_stop", { turn: turn.id }, { quiet: true });
  }

  function newTopic() {
    model.setActive(null);
    go("console");
  }

  // "Leave a note on the laptop": a plain note, nothing runs.
  async function leaveNote(text) {
    return runOp("leave_note", { text });
  }

  async function shortcutToken() {
    ui.shortcut.busy = true;
    change();
    try {
      const r = await api.op("phone_token", { kind: "shortcut" });
      return r && r.ok ? r.token : null;
    } finally {
      ui.shortcut.busy = false;
      change();
    }
  }

  // ---- lifecycle --------------------------------------------------------------------------------------------

  // The page came back to the front (iOS suspends it): resume the stream by id; the model skips what it has seen.
  function onVisible() {
    if (ui.session !== "ready") return;
    stream.reconnectNow();
  }
  function onOnline() {
    onVisible();
  }

  return {
    ui,
    model,
    api,
    stream,
    composer,
    voice,
    now,
    store,
    get hello() {
      return ui.hello;
    },
    subscribe(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    change,
    toast,
    boot,
    pair,
    stagePair: (code) => api.stagePair(code),
    stagedPair: () => api.stagedPair(),
    finishSetup,
    ask,
    runOp,
    press,
    modeFor,
    openPreview,
    answerPreview,
    closeSheet,
    openItem,
    closeItem,
    openFromLocation,
    go,
    holdStart,
    holdEnd,
    holdCancel,
    setSetting,
    sendTest,
    enableNotifications,
    disableNotifications,
    revokeSelf,
    shortcutToken,
    allowMic,
    stop,
    newTopic,
    leaveNote,
    onLevel(fn) {
      levelListeners.add(fn);
      return () => levelListeners.delete(fn);
    },
    refreshState,
    refreshPush,
    onVisible,
    askDeleteTopic,
    deleteTopic,
    releaseMic: () => voice.release(),
    appVersion: () => (env.appVersion && env.appVersion()) || null,
    onOnline,
    dismissRefusal() {
      ui.refusal = null;
      change();
    },
  };
}
