// Pieces shared by the screens: status glyphs, the app bar and tabs, the topic chips, the deck of cards with its
// swipe, the composer with hold to talk, toasts. Views read the controller's state and call its methods; nothing
// here decides what is allowed or computes what the laptop knows (V1).
import { SWIPE, VOICE } from "./config.js";
import { cls, h } from "./dom.js";
import { icon, mark } from "./icons.js";
import * as util from "./util.js";
import { NEEDS_LAPTOP } from "./verdict.js";

// An action that fails in a way nobody planned still says so in words.
export const guard = (ctl, fn) => async (...args) => {
  try {
    return await fn(...args);
  } catch {
    ctl.toast("That didn't work. Try again.", { tone: "danger" });
    return null;
  }
};

const GLYPH = { todo: "glyph", progress: "glyph glyph-progress", overdue: "glyph glyph-overdue", suggested: "glyph glyph-suggested", running: "glyph glyph-running", done: "glyph glyph-done" };
const GLYPH_WORDS = { todo: "To do", progress: "In progress", overdue: "Overdue", suggested: "Suggested", running: "Running", done: "Done" };

// A status is a glyph, not a word (design system → Iconography).
export function statusGlyph(status) {
  const k = GLYPH[status] ? status : "todo";
  return h("span", { class: GLYPH[k], role: "img", "aria-label": GLYPH_WORDS[k] });
}

// ---- the app bar ------------------------------------------------------------------------------------------------

const CONN = {
  online: { text: "Laptop online", dot: true },
  connecting: { text: "Connecting", dot: false },
  asleep: { text: "Laptop asleep", icon: "moon" },
  unreachable: { text: "Laptop asleep", icon: "moon" },
  gateway_down: { text: "Gateway stopped", icon: "ban" },
};

export function connPill(ctl) {
  const c = CONN[ctl.ui.conn] || CONN.connecting;
  return h("span", { class: "pill", role: "status" }, c.dot ? h("span", { class: "dot ok" }) : c.icon ? icon(c.icon, cls("icon-sm", "warn")) : null, h("span", { class: "t-pill", text: c.text }));
}

export function consoleBar(ctl) {
  const away = ctl.ui.conn !== "online" && ctl.ui.conn !== "connecting";
  const working = ctl.model.deck().cards.some((c) => ["working", "saying", "hearing", "sending", "listening"].includes(c.phase)) || ctl.ui.voice.state === "listening";
  return h("header", { class: "appbar" }, mark({ still: away, turning: working && !away }), h("h1", { class: "t-title", text: "Katniss" }), connPill(ctl));
}

export function pageBar(title, right, back) {
  return h(
    "header",
    { class: "appbar" },
    back ? h("button", { class: "back", type: "button", "aria-label": back.label, onclick: back.onclick }, icon("back", "icon-xl")) : null,
    h("h1", { class: back ? "t-title" : "t-display", text: title }),
    right ? h("span", { class: "t-cap muted", text: right }) : null,
  );
}

// ---- tabs -------------------------------------------------------------------------------------------------------

const TABS = [
  ["console", "Console", "chat"],
  ["inbox", "Inbox", "inbox"],
  ["today", "Today", "sun"],
  ["settings", "Settings", "sliders"],
];
const TAB_OF = { console: "console", item: "inbox", inbox: "inbox", today: "today", settings: "settings", may: "settings", siri: "settings", activity: "settings", watch: "settings" };

export function tabbar(ctl) {
  const here = TAB_OF[ctl.ui.screen.name] || "console";
  const count = ctl.model.inbox().count;
  return h(
    "nav",
    { class: "tabbar", "aria-label": "Katniss" },
    TABS.map(([name, label, ic]) =>
      h(
        "button",
        { class: "tab", type: "button", "aria-current": here === name ? "page" : null, "aria-label": name === "inbox" && count ? `${label}, ${count} need you` : label, onclick: () => ctl.go(name) },
        h("span", { class: "wrap" }, icon(ic, "icon-lg"), name === "inbox" && count ? h("span", { class: "badge t-tab", "aria-hidden": "true", text: String(count) }) : null),
        h("span", { class: "t-tab", text: label }),
      ),
    ),
  );
}

// ---- topics ---------------------------------------------------------------------------------------------------

export function topicChips(ctl) {
  const m = ctl.model.data;
  return h(
    "div",
    { class: "chips", role: "group", "aria-label": "Topics" },
    m.topics.map((t) => {
      const busy = t.turns.some((id) => m.turns[id] && ["working", "saying", "hearing", "sending"].includes(m.turns[id].phase));
      return h(
        "button",
        { class: "chip t-label", type: "button", "aria-pressed": String(t.id) === String(m.activeTopic) ? "true" : "false", onclick: () => ctl.model.setActive(t.id) },
        busy ? h("span", { class: "chip-spin", "aria-label": "Working" }) : null,
        t.title || "New topic",
      );
    }),
    h("button", { class: "chip chip-plus", type: "button", "aria-label": "New topic", onclick: () => ctl.newTopic() }, icon("plus", "icon-md")),
  );
}

// ---- blocks of a card -------------------------------------------------------------------------------------------

export function renderBlocks(blocks, ctl) {
  return (blocks || []).map((b) => {
    if (b.type === "rows") {
      return h(
        "div",
        { class: "block" },
        b.title ? h("span", { class: "block-head t-cap muted", text: b.title }) : null,
        (b.rows || []).map((r) =>
          h("div", { class: "row" }, r.key ? h("span", { class: "key t-cap-mono", text: r.key }) : null, h("span", { class: "title t-row", text: r.title }), statusGlyph(r.status)),
        ),
        b.more ? h("span", { class: "more t-cap muted", text: b.more }) : null,
      );
    }
    if (b.type === "chips") {
      return h("div", { class: "suggest" }, (b.chips || []).map((c) => h("button", { class: "chip t-label", type: "button", onclick: guard(ctl, () => ctl.press(c)) }, c.label)));
    }
    if (b.type === "mail") {
      return h("div", { class: "mail" }, h("span", { class: "t-cap muted" }, "To ", h("span", { class: "ink", text: b.to }), " · Subject ", h("span", { class: "ink", text: b.subject })), h("hr"), (b.body || []).map((p) => h("p", { class: "t-text", text: p })));
    }
    if (b.type === "facts") {
      return h(
        "div",
        { class: "facts" },
        b.title ? h("span", { class: "t-row", text: b.title }) : null,
        b.mono ? h("span", { class: "t-code muted", text: b.mono }) : null,
        b.ok ? h("span", { class: "t-small ok status" }, icon("check", "icon-sm"), b.ok) : null,
      );
    }
    return h("p", { class: "t-text", text: b.text || "" });
  });
}

// ---- the deck -----------------------------------------------------------------------------------------------------

const BUSY = new Set(["sending", "hearing", "working", "saying"]);

function stepLines(turn) {
  const live = turn.steps.find((x) => !x.done);
  const done = turn.steps.filter((x) => x.done);
  const secs = (ms) => (ms ? ` · ${(ms / 1000).toFixed(1)} s` : "");
  return [
    live && turn.phase !== "done" ? h("span", { class: "live t-label" }, h("span", { class: "dot working" }), live.text, live.ms ? h("span", { class: "t-cap-mono muted", text: `${(live.ms / 1000).toFixed(1)} s` }) : null) : null,
    ...done.map((x) => h("span", { class: "stepline t-cap" }, icon("check", cls("icon-sm", "ok")), `${x.text}${secs(x.ms)}`)),
  ];
}

function turnBody(turn, ctl) {
  const heard = turn.heard;
  const hearing = turn.phase === "hearing" || turn.phase === "sending";
  const you = heard
    ? h("span", { class: "you t-small" }, turn.phase === "working" || hearing ? icon("check", "icon-sm") : null, turn.phase === "working" || hearing ? h("span", { text: heard }) : h("span", { text: `— ${heard}` }))
    : null;
  const kids = [you];
  if (turn.phase === "hearing" && !heard) kids.push(h("span", { class: "listening t-answer" }, h("span", { class: "dot" }), "Hearing"));
  if (turn.phase === "sending") kids.push(h("span", { class: "live t-label" }, h("span", { class: "dot working" }), "Sending to your laptop"));
  kids.push(...stepLines(turn));
  if (turn.phase === "error" && turn.error) {
    const laptop = turn.error.reason === "needs_laptop";
    kids.push(h("p", { class: "said t-answer", text: turn.error.message || "That didn't work." }));
    kids.push(
      h(
        "div",
        { class: "refusal" },
        icon(laptop ? "lock" : "ban", cls("icon-lg", "warn")),
        h("span", { class: "t-text" }, h("strong", { text: laptop ? "Nothing ran. " : "" }), turn.error.detail ? turn.error.detail.replace(/^Nothing ran\.\s*/, "") : ""),
      ),
    );
    if (laptop) kids.push(h("button", { class: "btn btn-block", type: "button", onclick: guard(ctl, () => ctl.leaveNote(turn.heard)) }, icon("archive", "icon-md"), h("span", { class: "t-btn", text: "Leave a note on the laptop" })));
    return kids;
  }
  if (turn.said) kids.push(h("p", { class: cls("said", turn.receipts.length ? "t-answer-sm" : "t-answer"), text: turn.said }));
  if (turn.phase === "working" && !turn.said) kids.push(h("div", { class: "skel", "aria-hidden": "true" }, h("i"), h("i"), h("i")));
  kids.push(...renderBlocks(turn.blocks, ctl));
  for (const r of turn.receipts) {
    kids.push(
      h(
        "div",
        { class: "receipt" },
        icon("check", cls("icon-md", "ok")),
        h("span", { class: "body" }, h("span", { class: "t-row", text: r.title }), r.detail ? h("span", { class: "t-cap muted", text: r.detail }) : null),
        r.action ? h("button", { class: "btn btn-sm t-label", type: "button", onclick: guard(ctl, () => ctl.press(r.action)) }, r.action.label) : null,
      ),
    );
  }
  for (const id of turn.previews) {
    const p = ctl.model.previewById(id);
    if (p) kids.push(h("button", { class: "btn btn-block btn-primary", type: "button", onclick: () => ctl.openPreview(id) }, p.yes && p.yes.label ? "Review and answer" : "Review"));
  }
  if (turn.phase === "working" || turn.phase === "hearing" || turn.phase === "sending") {
    kids.push(h("span", { class: "foot t-cap muted", text: "Her words type in here as she writes them. You can leave the app: she keeps going and the phone buzzes if she needs you." }));
  } else if (turn.receipts.length) {
    kids.push(h("span", { class: "foot t-cap muted", text: "Coding threads, Jira and Slack run when you ask, from the phone too. Merging, deleting and mail still wait for you." }));
  }
  return kids;
}

// The card in front, the edges of the earlier ones, "3 of 5", the dots, a swipe to flip.
export function deck(ctl) {
  const d = ctl.model.deck();
  const listening = ctl.ui.voice.state === "listening" || ctl.ui.voice.state === "starting";
  const total = d.total + (listening ? 1 : 0);
  const index = listening ? total - 1 : d.index;
  const front = listening ? null : d.cards[d.index];
  const root = h("div", { class: "deck" });
  if (!total) {
    root.append(
      h(
        "div",
        { class: "emptydeck" },
        mark({ large: true }),
        h("p", { class: "t-answer", text: "Ask her anything." }),
        h("p", { class: "t-small muted", text: "Type a request, or hold the microphone. What she does here shows up on your laptop too." }),
      ),
    );
    return { el: root, meter: null };
  }
  // The edges of earlier cards are a convenience tap (the real ways are a swipe, and the two buttons below that only a
  // screen reader or a keyboard meets); they are not a 44 px target and say so by being out of the tab order.
  if (index >= 2) root.append(h("button", { class: "edge edge-back", type: "button", tabindex: "-1", "aria-hidden": "true", onclick: () => ctl.model.flip(d.topic.id, -1) }));
  if (index >= 1) root.append(h("button", { class: "edge edge-mid", type: "button", tabindex: "-1", "aria-hidden": "true", onclick: () => ctl.model.flip(d.topic.id, -1) }));

  const dots = total <= 7 ? h("span", { class: "dots", "aria-hidden": "true" }, Array.from({ length: total }, (_, i) => h("i", { class: i === index ? "on" : "" }))) : null;
  const card = h("section", { class: "card card-fade", "aria-label": `Card ${index + 1} of ${total}` });
  const flipper = (label, delta, enabled) => (enabled && d.topic ? h("button", { class: "sr-only", type: "button", onclick: () => ctl.model.flip(d.topic.id, delta) }, label) : null);
  const head = h("div", { class: "card-head" }, flipper("Earlier card", -1, !listening && index > 0), h("span", { class: "t-cap-mono muted", text: `${index + 1} of ${total}` }), flipper("Later card", +1, !listening && index < total - 1), dots);
  card.append(head);
  let meter = null;
  if (listening) {
    const bars = Array.from({ length: 20 }, () => h("i"));
    const timer = h("span", { class: "t-mono muted" }, `${util.timer(ctl.voice.elapsed())} · up to 60 s`);
    meter = { bars, timer };
    card.append(
      h("div", { class: "progress full" }),
      h("span", { class: "listening t-answer" }, h("span", { class: "dot" }), "Listening"),
      h("div", { class: "meter", "aria-hidden": "true" }, bars),
      timer,
      h("span", { class: "t-cap muted", text: "Your voice goes to your laptop's own ears over the tailnet. Not to Apple, not to a cloud." }),
    );
  } else if (front) {
    if (BUSY.has(front.phase)) card.append(h("div", { class: "progress", "aria-hidden": "true" }));
    card.append(...turnBody(front, ctl).flat(Infinity).filter(Boolean));
    attachSwipe(card, ctl, d);
  }
  root.append(card);
  return { el: root, meter };
}

function attachSwipe(card, ctl, d) {
  let x0 = null;
  let y0 = 0;
  let id = null;
  let locked = false;
  card.addEventListener("pointerdown", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    x0 = e.clientX;
    y0 = e.clientY;
    id = e.pointerId;
    locked = false;
  });
  card.addEventListener("pointermove", (e) => {
    if (x0 === null || e.pointerId !== id) return;
    const dx = e.clientX - x0;
    const dy = e.clientY - y0;
    if (!locked && Math.abs(dx) > SWIPE.lock && Math.abs(dx) > Math.abs(dy) * 1.5) {
      locked = true;
      card.classList.add("dragging");
      try {
        card.setPointerCapture(id);
      } catch {}
    }
    if (locked) {
      const atStart = dx > 0 && d.index === 0;
      const atEnd = dx < 0 && d.index >= d.total - 1;
      const ratio = util.clamp(dx / card.clientWidth, -0.6, 0.6) * (atStart || atEnd ? 0.25 : 1);
      card.style.setProperty("--drag", String(ratio));
    }
  });
  const end = (e) => {
    if (x0 === null || e.pointerId !== id) return;
    const dx = e.clientX - x0;
    const ratio = dx / card.clientWidth;
    x0 = null;
    card.classList.remove("dragging");
    card.style.setProperty("--drag", "0");
    if (locked && d.topic) {
      if (ratio > SWIPE.flip) ctl.model.flip(d.topic.id, -1);
      else if (ratio < -SWIPE.flip) ctl.model.flip(d.topic.id, +1);
    }
    locked = false;
  };
  card.addEventListener("pointerup", end);
  card.addEventListener("pointercancel", end);
}

// ---- hold to talk ---------------------------------------------------------------------------------------------

// Press and hold records, release sends, sliding left cancels. A short tap latches it on (one hand, VoiceOver, a
// keyboard): tap again to send. The button stays one element through all of it so the pointer isn't lost.
export function attachHold(btn, ctl, { after } = {}) {
  let t0 = 0;
  let x0 = 0;
  let down = false;
  let pid = null;
  let cancelling = false;
  // The press can end before the microphone has started (the first time, iOS asks for permission and the finger is lifted during the
  // question): a release that comes first is remembered and the recording, once it starts, is dropped, not left running.
  let starting = false;
  let releasedEarly = false;
  const finish = guard(ctl, async () => {
    const r = await ctl.holdEnd();
    if (after) after(r);
  });
  const off = () => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", up);
  };
  function move(e) {
    if (!down || e.pointerId !== pid) return;
    const now = e.clientX - x0 < -VOICE.cancelDrag;
    if (now !== cancelling) {
      cancelling = now;
      btn.classList.toggle("cancelling", now);
    }
  }
  function up(e) {
    if (!down || e.pointerId !== pid) return;
    down = false;
    off();
    btn.classList.remove("cancelling");
    if (starting) {
      releasedEarly = true;
      return;
    }
    if (e.type === "pointercancel" || cancelling) {
      ctl.holdCancel();
      return;
    }
    if (Date.now() - t0 < VOICE.tapMs) {
      ctl.ui.voice.latched = true;
      ctl.change();
      return;
    }
    finish();
  }
  btn.addEventListener("pointerdown", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    e.preventDefault();
    if (ctl.ui.voice.state === "listening" && ctl.ui.voice.latched) {
      down = false;
      ctl.ui.voice.latched = false;
      finish();
      return;
    }
    down = true;
    pid = e.pointerId;
    cancelling = false;
    releasedEarly = false;
    t0 = Date.now();
    x0 = e.clientX;
    try {
      btn.setPointerCapture(e.pointerId);
    } catch {}
    // on the window too, so the release is heard wherever the finger ends up and whatever the page does to the button meanwhile
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    starting = true;
    guard(ctl, () => ctl.holdStart())().then((r) => {
      starting = false;
      if (r && r.error) {
        down = false;
        off();
        return;
      }
      if (releasedEarly) {
        releasedEarly = false;
        ctl.holdCancel();
        ctl.toast("Hold the mic and talk. Let go to send.");
      }
    });
  });
  btn.addEventListener("contextmenu", (e) => e.preventDefault());
  // a keyboard or an assistive tap (no pointer): the first starts, the second sends
  btn.addEventListener("click", (e) => {
    if (e.detail !== 0) return;
    if (ctl.ui.voice.state === "listening") finish();
    else guard(ctl, () => ctl.holdStart())().then(() => {
      ctl.ui.voice.latched = true;
      ctl.change();
    });
  });
}

// ---- the composer: a typed request or hold to talk, one element for both -----------------------------------------

export function createComposer(ctl) {
  const input = h("input", { class: "field t-input", type: "text", placeholder: "Ask Katniss", "aria-label": "Ask Katniss", enterkeyhint: "send", autocomplete: "off", autocapitalize: "sentences", autocorrect: "on", spellcheck: "true" });
  const mic = h("button", { class: "round", type: "button", "aria-label": "Hold to talk" });
  const left = h("span", { class: "cap cap-left t-cap" }, icon("back", "icon-md"), "Slide to cancel");
  const right = h("span", { class: "cap cap-right t-cap", text: "Release to send" });
  const form = h("form", { class: "composer", autocomplete: "off" }, left, input, mic, right);
  const send = guard(ctl, async () => {
    const text = input.value.trim();
    if (!text) return;
    const r = await ctl.ask(text);
    if (r && r.sent) {
      input.value = "";
      ctl.composer.setDraft("");
    }
  });
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    send();
  });
  input.addEventListener("input", () => {
    ctl.composer.setDraft(input.value);
    sync();
  });
  attachHold(mic, ctl, { after: () => ctl.go("console") });
  // when typed text is waiting the round button sends it; tapping it with nothing typed is a hold
  mic.addEventListener("click", (e) => {
    if (e.detail !== 0 && input.value.trim() && ctl.ui.voice.state === "idle") send();
  });

  function sync() {
    const typed = input.value.trim().length > 0;
    const listening = ctl.ui.voice.state === "listening" || ctl.ui.voice.state === "starting";
    form.dataset.mode = listening ? "listening" : "idle";
    // the icon is swapped only when it is a different one: the button is held for seconds and the page redraws around it
    const glyph = `${typed && !listening ? "arrow-up" : "mic"} ${listening ? "icon-xl" : "icon-lg"}`;
    if (mic.dataset.glyph !== glyph) {
      mic.dataset.glyph = glyph;
      mic.replaceChildren(icon(typed && !listening ? "arrow-up" : "mic", listening ? "icon-xl" : "icon-lg"));
    }
    mic.classList.toggle("round-primary", typed && !listening);
    mic.setAttribute("aria-label", listening ? (ctl.ui.voice.latched ? "Tap to send" : "Release to send") : typed ? "Send" : "Hold to talk");
    right.textContent = ctl.ui.voice.latched ? "Tap to send" : "Release to send";
    const away = ctl.ui.conn !== "online" && ctl.ui.conn !== "connecting";
    mic.setAttribute("aria-disabled", away ? "true" : "false");
    if (ctl.composer.state.draft !== input.value && document.activeElement !== input) input.value = ctl.composer.state.draft;
  }
  return { el: form, input, mic, sync };
}

// ---- toast ----------------------------------------------------------------------------------------------------

export function toastView(ctl) {
  const t = ctl.ui.toast;
  if (!t) return h("div", { class: "toasts" });
  return h(
    "div",
    { class: "toasts" },
    h(
      "div",
      { class: cls("toast", "t-label", t.tone), role: t.tone === "danger" ? "alert" : "status" },
      t.tone === "danger" ? icon("ban", "icon-md") : t.tone === "ok" ? icon("check", "icon-md") : null,
      h("span", { text: t.text }),
      t.undo ? h("button", { class: "t-label", type: "button", onclick: guard(ctl, () => ctl.press(t.undo)) }, t.undo.label || "Undo") : null,
    ),
  );
}

export { NEEDS_LAPTOP };
