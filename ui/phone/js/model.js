// The phone's picture of what the laptop is doing, built only from the gateway's events and /v1/state: the topics
// and the deck of cards in each, the previews waiting for a yes, what needs you (the Inbox), Today. It holds no
// logic about what is allowed (the daemon decides) and no text beyond what the stream carried, and none of it is
// written to storage. Events are applied by id, so a replay after a resume changes nothing twice.

const num = (v) => (v === undefined || v === null || v === "" ? NaN : Number(v));

export function createModel({ now = () => Date.now() } = {}) {
  const m = {
    topics: [], // [{id, title, turns: [id]}]
    turns: {}, // id -> turn
    front: {}, // topic id -> index in topic.turns of the card in front (absent = the newest)
    activeTopic: null,
    previews: {}, // id -> preview waiting for the person
    attention: {}, // id -> item the Inbox lists
    presence: { laptop: "online", seen: null },
    today: null,
    settings: null,
    devices: [],
    activity: [],
    routines: null,
    stale: false,
    lastId: NaN,
    localN: 0,
    listeners: new Set(),
  };

  const emit = () => m.listeners.forEach((f) => f());

  const topic = (id) => m.topics.find((t) => String(t.id) === String(id));
  function ensureTopic(id, title) {
    let t = topic(id);
    if (!t) {
      t = { id, title: title || "", turns: [] };
      m.topics.push(t);
      if (m.activeTopic === null) m.activeTopic = id;
    } else if (title) t.title = title;
    return t;
  }

  function ensureTurn(id, topicId, extra = {}) {
    let t = m.turns[id];
    if (!t) {
      t = { id, topic: topicId, heard: "", source: "", phase: "working", steps: [], said: "", saidDone: false, blocks: [], receipts: [], previews: [], error: null, at: now(), local: false };
      m.turns[id] = t;
      const tp = ensureTopic(topicId);
      tp.turns.push(id);
      delete m.front[topicId]; // a new card comes to the front
    }
    Object.assign(t, extra);
    return t;
  }

  const upsert = (list, item, key = "id") => {
    const i = list.findIndex((x) => String(x[key]) === String(item[key]));
    if (i < 0) list.push(item);
    else list[i] = { ...list[i], ...item };
  };

  function applyAssistant(d) {
    const kind = d.kind;
    if (kind === "topic") {
      ensureTopic(d.topic.id, d.topic.title);
      return;
    }
    if (kind === "topic_closed") {
      m.topics = m.topics.filter((t) => String(t.id) !== String(d.topic));
      if (String(m.activeTopic) === String(d.topic)) m.activeTopic = m.topics.length ? m.topics[m.topics.length - 1].id : null;
      return;
    }
    if (kind === "attention" || kind === "news") {
      if (d.item) m.attention[d.item.id] = { ...d.item, kind: d.item.kind || kind, at: d.item.at || now() };
      return;
    }
    if (kind === "preview" && d.preview && d.turn === undefined) {
      m.previews[d.preview.id] = { ...d.preview }; // a preview made by an op, not by a turn
      return;
    }
    if (d.turn === undefined) return;
    const t = ensureTurn(d.turn, d.topic);
    switch (kind) {
      case "turn":
        // Her turn starts in no topic and moves into the one she names: the card follows it.
        if (d.topic !== undefined && String(t.topic) !== String(d.topic)) {
          const from = topic(t.topic);
          if (from) from.turns = from.turns.filter((x) => String(x) !== String(t.id));
          t.topic = d.topic;
          const to = ensureTopic(d.topic);
          if (!to.turns.includes(t.id)) to.turns.push(t.id);
          delete m.front[d.topic];
          // The person was looking at the topic the request started in: they follow it to where it landed.
          if (String(m.activeTopic) === String(from ? from.id : "local")) m.activeTopic = d.topic;
          const ph = topic("local");
          if (ph && !ph.turns.length) m.topics = m.topics.filter((x) => x !== ph);
        }
        t.heard = d.heard ?? t.heard;
        t.source = d.source ?? t.source;
        if (t.phase === "listening" || t.phase === "hearing" || t.phase === "sending") t.phase = "working";
        break;
      case "listening":
        t.phase = "listening";
        break;
      case "hearing":
        t.phase = "hearing";
        break;
      case "step": {
        const s = { n: d.n ?? t.steps.length, text: d.text, ms: d.ms ?? null, done: !!d.done };
        upsert(t.steps, s, "n");
        if (t.phase !== "saying") t.phase = "working";
        break;
      }
      case "say":
        t.said = d.text ?? t.said;
        t.saidDone = !!d.done;
        t.phase = d.done ? "done" : "saying";
        break;
      case "card":
        t.blocks = d.blocks || [];
        break;
      case "preview":
        if (d.preview) {
          m.previews[d.preview.id] = { ...d.preview, turn: d.turn, topic: d.topic };
          if (!t.previews.includes(d.preview.id)) t.previews.push(d.preview.id);
        }
        break;
      case "receipt":
        if (d.receipt) upsert(t.receipts, d.receipt);
        break;
      case "error":
        t.error = d.error || { code: "internal", message: "Something went wrong." };
        t.phase = "error";
        break;
      case "end":
        if (t.phase !== "error") t.phase = "done";
        for (const s of t.steps) s.done = true;
        break;
      default:
        break;
    }
  }

  function applyPending(d) {
    if (d.state && d.state !== "waiting") {
      delete m.previews[d.id];
      delete m.attention[d.id];
      for (const [k, a] of Object.entries(m.attention)) if (String(a.preview) === String(d.id)) delete m.attention[k];
      for (const t of Object.values(m.turns)) t.previews = t.previews.filter((p) => String(p) !== String(d.id));
    }
  }

  const api = {
    get data() {
      return m;
    },
    subscribe(f) {
      m.listeners.add(f);
      return () => m.listeners.delete(f);
    },

    // One event from the stream: {id, event, data}.
    apply(ev) {
      const id = num(ev.id);
      if (!Number.isNaN(id)) {
        if (!Number.isNaN(m.lastId) && id <= m.lastId) return false; // a replay of something already seen
        m.lastId = id;
      }
      const d = ev.data || {};
      switch (ev.event) {
        case "assistant":
          applyAssistant(d);
          break;
        case "pending":
          applyPending(d);
          break;
        case "presence":
          m.presence = { laptop: d.laptop || "online", seen: d.seen ?? m.presence.seen };
          break;
        case "routine":
        case "meeting":
          if (d.routines) m.routines = d.routines;
          break;
        case "resync":
          m.stale = true;
          break;
        default:
          return false;
      }
      emit();
      return true;
    },

    // GET /v1/state: the whole picture, after a cold start or a resync.
    load(s) {
      if (!s) return;
      m.topics = [];
      m.turns = {};
      m.front = {};
      for (const tp of s.topics || []) {
        const t = ensureTopic(tp.id, tp.title);
        for (const turn of tp.turns || []) {
          const full = ensureTurn(turn.id, tp.id, { ...turn, local: false, previews: turn.previews || [] });
          full.steps = turn.steps || [];
          full.receipts = turn.receipts || [];
          full.blocks = turn.blocks || [];
        }
        t.title = tp.title || t.title;
      }
      if (!m.topics.some((t) => String(t.id) === String(m.activeTopic))) m.activeTopic = m.topics.length ? m.topics[m.topics.length - 1].id : null;
      m.previews = {};
      for (const p of s.previews || []) m.previews[p.id] = p;
      m.attention = {};
      for (const a of s.attention || []) m.attention[a.id] = a;
      if (s.presence) m.presence = { laptop: s.presence.laptop || "online", seen: s.presence.seen ?? null };
      if (s.today) m.today = s.today;
      if (s.settings) m.settings = s.settings;
      if (s.devices) m.devices = s.devices;
      if (s.activity) m.activity = s.activity;
      if (s.routines) m.routines = s.routines;
      if (s.last_event !== undefined) m.lastId = num(s.last_event);
      m.stale = false;
      emit();
    },

    // The receipts' buttons that ran `op` with `params`: gone once pressed (an undone change).
    dropActions(op, params) {
      const want = JSON.stringify(params || {});
      let n = 0;
      for (const t of Object.values(m.turns)) {
        for (const r of t.receipts) {
          if (r.action && r.action.op === op && JSON.stringify(r.action.params || {}) === want) {
            delete r.action;
            n++;
          }
        }
      }
      if (n) emit();
      return n;
    },

    // What the person just sent: a card at once, before the laptop has said anything (replaced by the real one).
    startLocal({ text, topicId, phase = "sending" }) {
      const tid = topicId ?? m.activeTopic ?? ensureTopic("local").id;
      const id = `local-${++m.localN}`;
      ensureTurn(id, tid, { heard: text, source: "phone", phase, local: true });
      if (m.activeTopic === null) m.activeTopic = tid;
      emit();
      return id;
    },
    // The laptop answered the request with the turn's real id. Events for it may have arrived first.
    adopt(localId, serverId, topicId) {
      const local = m.turns[localId];
      if (!local) return;
      const tp = topic(local.topic);
      if (m.turns[serverId]) {
        const real = m.turns[serverId];
        if (!real.heard) real.heard = local.heard;
        if (tp) tp.turns = tp.turns.filter((x) => x !== localId);
        delete m.turns[localId];
      } else {
        delete m.turns[localId];
        local.id = serverId;
        local.local = false;
        if (topicId !== undefined) local.topic = topicId;
        m.turns[serverId] = local;
        if (tp) tp.turns = tp.turns.map((x) => (x === localId ? serverId : x));
        if (topicId !== undefined && String(topicId) !== String(tp && tp.id)) {
          if (tp) tp.turns = tp.turns.filter((x) => x !== serverId);
          ensureTopic(topicId).turns.push(serverId);
        }
      }
      // the placeholder topic a first request made here goes once the real one exists
      const ph = topic("local");
      if (ph && !ph.turns.length) m.topics = m.topics.filter((t) => t !== ph);
      if (String(m.activeTopic) === "local" && topicId !== undefined) m.activeTopic = topicId;
      emit();
    },
    failLocal(localId, error) {
      const t = m.turns[localId];
      if (!t) return;
      t.phase = "error";
      t.error = error;
      emit();
    },
    setPhase(turnId, phase) {
      if (m.turns[turnId]) {
        m.turns[turnId].phase = phase;
        emit();
      }
    },
    dropTurn(turnId) {
      const t = m.turns[turnId];
      if (!t) return;
      const tp = topic(t.topic);
      if (tp) tp.turns = tp.turns.filter((x) => x !== turnId);
      delete m.turns[turnId];
      emit();
    },

    setActive(topicId) {
      m.activeTopic = topicId;
      emit();
    },
    // A topic deleted at the laptop (or from here): its turns and its tab are gone, and another tab comes to the front.
    removeTopic(topicId) {
      const t = topic(topicId);
      if (!t) return;
      for (const id of t.turns) delete m.turns[id];
      m.topics = m.topics.filter((x) => x !== t);
      if (String(m.activeTopic) === String(topicId)) m.activeTopic = m.topics.length ? m.topics[m.topics.length - 1].id : null;
      emit();
    },
    ensureTopic(id, title) {
      const t = ensureTopic(id, title);
      emit();
      return t;
    },
    topic,

    // The deck of one topic: the cards, which one is in front (an index; default the newest).
    deck(topicId = m.activeTopic) {
      const t = topic(topicId);
      if (!t) return { cards: [], index: -1, total: 0 };
      const cards = t.turns.map((id) => m.turns[id]).filter(Boolean);
      const idx = m.front[topicId] ?? cards.length - 1;
      return { cards, index: Math.min(Math.max(idx, 0), cards.length - 1), total: cards.length, topic: t };
    },
    flip(topicId, delta) {
      const d = api.deck(topicId);
      if (!d.total) return;
      const i = Math.min(Math.max(d.index + delta, 0), d.total - 1);
      if (i === d.total - 1) delete m.front[topicId];
      else m.front[topicId] = i;
      emit();
    },
    flipTo(topicId, i) {
      const d = api.deck(topicId);
      if (!d.total) return;
      const j = Math.min(Math.max(i, 0), d.total - 1);
      if (j === d.total - 1) delete m.front[topicId];
      else m.front[topicId] = j;
      emit();
    },

    // The Inbox: what needs the person (newest first) and what finished while they were away.
    inbox() {
      const items = Object.values(m.attention).map((a) => ({ ...a }));
      const referenced = new Set(items.map((a) => String(a.preview ?? "")));
      for (const p of Object.values(m.previews)) {
        if (referenced.has(String(p.id))) continue;
        items.push({ id: `preview-${p.id}`, kind: "preview", preview: p.id, source: "Waiting for your yes", title: p.summary || p.title, at: p.at || now(), buttons: [{ label: "Review", review: p.id }] });
      }
      const byNew = (a, b) => (b.at || 0) - (a.at || 0);
      const needs = items.filter((a) => a.kind !== "done" && a.kind !== "news").sort(byNew);
      const done = items.filter((a) => a.kind === "done" || a.kind === "news").sort(byNew);
      return { needs, done, count: needs.length };
    },
    previewById: (id) => m.previews[id] || null,
    reset() {
      m.topics = [];
      m.turns = {};
      m.front = {};
      m.previews = {};
      m.attention = {};
      m.today = null;
      m.lastId = NaN;
      m.activeTopic = null;
      emit();
    },
  };
  return api;
}
