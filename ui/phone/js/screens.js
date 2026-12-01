// The screens, one function each, and the shell that puts them on the page (design/system/08-views-phone.md).
// They read the controller's state and call its methods; there is no logic here beyond drawing.
import { CHIP_MARGIN, VOICE } from "./config.js";
import { cls, h } from "./dom.js";
import { icon, mark } from "./icons.js";
import { createSheets } from "./sheets.js";
import { consoleBar, createComposer, deck, guard, pageBar, statusGlyph, tabbar, talk, toastView, topicChips } from "./ui.js";
import * as util from "./util.js";
import { groupsForDisplay, MODE_LABEL } from "./verdict.js";

const VERDICT_ICON = { allow: ["check", "ok"], tap: ["check-circle", "info"], slide: ["chevrons-right", "warn"], laptop: ["lock", "bad"] };

// ---- first run ----------------------------------------------------------------------------------------------------

function installScreen(ctl, local) {
  const step = (n, lead, bold, tail, cap, ic) =>
    h("div", { class: "step" }, h("span", { class: "num-badge t-label", text: String(n) }), h("span", { class: "grow" }, h("span", { class: "t-body" }, `${lead} `, h("strong", { text: bold }), tail ? ` ${tail}` : ""), h("span", { class: "t-cap muted", text: cap })), icon(ic, "icon-xl"));
  return h(
    "div",
    { class: "screen scroll" },
    h("div", { class: "hero" }, mark({ large: true }), h("h1", { class: "t-display", text: "Katniss on your phone" }), h("p", { class: "t-body", text: "Add this page to your Home Screen first. iOS only lets an installed web app send you notifications and use the microphone." })),
    local.code.length === 8 ? h("div", { class: "notice", role: "status" }, icon("check", cls("icon-lg", "ok")), h("span", { class: "grow t-text", text: "Your pairing code came with the QR. Add Katniss to your Home Screen and open it: it pairs by itself." })) : null,
    h(
      "div",
      { class: "steps" },
      step(1, "Tap", "Share", "in Safari", "The square with the arrow, in the toolbar", "share"),
      step(2, "Choose", "Add to Home Screen", "", "Keep the name “Katniss”", "square-plus"),
      step(3, "Open", "Katniss", "from the Home Screen", "It asks for the code from your laptop", "phone"),
    ),
    h("div", { class: "bottom" }, h("p", { class: "t-small muted status" }, icon("lock", "icon-md"), "Only your own devices on your tailnet can open this address. Nothing about it is public."), h("button", { class: "btn btn-plain btn-block t-btn", type: "button", onclick: () => { local.skipInstall = true; ctl.change(); } }, "Pair in this browser anyway")),
  );
}

function pairScreen(ctl, local) {
  const busy = ctl.ui.pair.busy;
  const input = h("input", { id: "code", class: "t-cell", type: "text", inputmode: "text", autocapitalize: "characters", autocomplete: "one-time-code", autocorrect: "off", spellcheck: "false", maxlength: "9", "aria-label": "Pairing code", "aria-describedby": "code-help", value: local.code, disabled: busy });
  const cells = Array.from({ length: 8 }, () => h("span", { class: "cell t-cell" }));
  const row = [];
  cells.forEach((c, i) => {
    if (i === 4) row.push(h("span", { class: "sep", "aria-hidden": "true" }));
    row.push(c);
  });
  const go = h("button", { class: "btn btn-lg btn-block t-btn-lg", type: "submit", disabled: busy || local.code.length < 8 }, busy ? "Waiting for your laptop…" : "Pair");
  const paint = () => {
    const code = local.code;
    const focused = document.activeElement === input;
    cells.forEach((c, i) => {
      c.textContent = code[i] || "";
      c.classList.toggle("cur", focused && i === Math.min(code.length, 7));
      if (focused && i === Math.min(code.length, 7) && !code[i]) c.replaceChildren(h("i"));
    });
    go.disabled = busy || code.length < 8;
    go.classList.toggle("btn-primary", !go.disabled);
  };
  input.addEventListener("input", () => {
    local.code = input.value.toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 8);
    input.value = local.code;
    ctl.ui.pair.error = "";
    paint();
  });
  input.addEventListener("focus", paint);
  input.addEventListener("blur", paint);
  const form = h("form", { class: "screen scroll" }, h("div", { class: "hero" }, h("h1", { class: "t-display", text: "Pair with your laptop" }), h("p", { class: "t-body" }, "Your laptop shows an 8-character code. Ask her to “pair my phone”, or run ", h("span", { class: "t-code ink", text: "katniss phone pair" }), ".")));
  form.append(
    ...[
    ctl.ui.notice ? h("div", { class: "notice notice-bad", role: "status" }, icon("ban", cls("icon-lg", "bad")), h("span", { class: "grow t-text", text: ctl.ui.notice })) : null,
    h("div", { class: "padx stack block-gap" }, h("label", { for: "code", class: "t-cap muted", text: "Code" }), h("div", { class: "cells" }, row, input), h("div", { class: "item-head", id: "code-help" }, h("span", { class: "t-cap muted", text: "Valid for 5 minutes · one use" }), h("span", { class: "t-cap muted", text: "5 tries, then it stops" })), ctl.ui.pair.error ? h("p", { class: "t-small errline", role: "alert", text: ctl.ui.pair.error }) : null),
    h("div", { class: "padx btn-gap" }, go),
    h(
      "div",
      { class: "cardbox stack-lg block-gap" },
      h("span", { class: "t-cap-strong", text: "What happens next" }),
      next("The code is checked on your laptop", busy ? "ok" : "todo"),
      next("Your laptop asks you to allow this phone", busy ? "now" : "todo"),
      next("You name it and allow notifications", "todo"),
    ),
    h("p", { class: "padx t-cap muted foot", text: "The code alone is not enough: nothing pairs until you say yes on the laptop." }),
    h("div", { class: "bottomgap" }),
    ].filter(Boolean),
  );
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    if (local.code.length === 8 && !busy) guard(ctl, () => ctl.pair(local.code, local.deviceName))();
  });
  queueMicrotask(paint);
  return form;
}

function next(text, state) {
  const ic = state === "ok" ? icon("check", cls("icon-md", "ok")) : state === "now" ? icon("circle", cls("icon-md", "info")) : icon("circle", cls("icon-md", "muted"));
  return h("span", { class: "status t-body" }, ic, text);
}

function allowScreen(ctl, local) {
  const name = h("input", { id: "nm", class: "field field-name t-input", type: "text", value: local.name ?? (ctl.ui.device ? ctl.ui.device.name : "iPhone"), "aria-label": "Name this phone", maxlength: "40", autocapitalize: "words", autocomplete: "off", onchange: (e) => (local.name = e.target.value), oninput: (e) => (local.name = e.target.value) });
  const ps = ctl.ui.push.state;
  const notif =
    ps === "granted"
      ? h("span", { class: "status ok t-label" }, icon("check", "icon-md"), "Allowed")
      : ps === "default"
        ? h("button", { class: "btn btn-lg btn-primary btn-block t-btn-lg", type: "button", onclick: guard(ctl, () => ctl.enableNotifications()) }, "Allow notifications")
        : h("span", { class: "t-small muted", text: ctl.ui.push.words });
  const mic = ctl.ui.mic;
  const micBox =
    mic === "granted"
      ? h("span", { class: "status ok t-label" }, icon("check", "icon-md"), "Allowed")
      : mic === "denied" || mic === "unsupported"
        ? h("span", { class: "t-small muted", text: mic === "denied" ? "The microphone is blocked. You can allow it in iOS Settings later." : "This phone can't record inside the app. The keyboard's dictation key still works." })
        : h("button", { class: "btn btn-lg btn-primary btn-block t-btn-lg", type: "button", onclick: guard(ctl, () => ctl.allowMic()) }, "Allow the microphone");
  const asked = ps !== "default" && mic !== "unknown";
  return h(
    "div",
    { class: "screen scroll" },
    h("div", { class: "hero" }, h("h1", { class: "t-display", text: "Almost done" }), h("p", { class: "t-body", text: `Your laptop said yes and paired this phone as “${ctl.ui.device ? ctl.ui.device.name : "iPhone"}”. Two taps and she can reach you here.` })),
    h("div", { class: "padx stack block-gap-sm" }, h("label", { for: "nm", class: "t-cap muted", text: "Name this phone" }), name),
    h("div", { class: "cardbox stack-lg" }, h("span", { class: "item-head" }, icon("bell", "icon-lg"), h("span", { class: "t-body-strong grow", text: "Notifications" }), ps === "granted" ? notif : null), h("span", { class: "t-cap muted", text: "Her questions, finished threads and yes-or-no asks. Only a short line leaves your laptop; the rest is fetched when you open it." }), ps === "granted" ? null : notif),
    h("div", { class: "cardbox stack-lg" }, h("span", { class: "item-head" }, icon("mic", "icon-lg"), h("span", { class: "t-body-strong grow", text: "Microphone" }), mic === "granted" ? micBox : null), h("span", { class: "t-cap muted", text: "Hold the mic to talk. The audio goes to your laptop over the tailnet and nowhere else." }), mic === "granted" ? null : micBox),
    h(
      "div",
      { class: "bottom" },
      h("button", { class: "btn btn-lg btn-block t-btn-lg", type: "button", disabled: !asked, onclick: guard(ctl, () => ctl.finishSetup(local.name)) }, "Open Katniss"),
      h("button", { class: "btn btn-plain btn-block t-btn", type: "button", onclick: guard(ctl, () => ctl.finishSetup(local.name)) }, "Skip for now"),
      h("span", { class: "t-cap muted center", text: "iOS asks once, and only when you tap. You can change both later in Settings." }),
    ),
  );
}

// ---- the console --------------------------------------------------------------------------------------------------

function awayBanners(ctl) {
  const c = ctl.ui.conn;
  const seen = ctl.ui.lastSeen ? ` Last seen at ${util.clock(ctl.ui.lastSeen)}.` : "";
  const d = ctl.composer.state;
  const out = [];
  if (c === "gateway_down") {
    out.push(h("div", { class: "notice notice-warn" }, icon("ban", cls("icon-lg", "warn")), h("span", { class: "grow" }, h("strong", { class: "t-body strong", text: "The phone gateway is stopped." }), h("span", { class: "t-text", text: "Your laptop is on, but the part that talks to phones isn't running. Start it at the laptop. Nothing you type is sent until it is back." }))));
  } else {
    out.push(h("div", { class: "notice notice-warn" }, icon("moon", cls("icon-lg", "warn")), h("span", { class: "grow" }, h("strong", { class: "t-body strong", text: "Your laptop is asleep." }), h("span", { class: "t-text", text: `${seen.trim()} I can't wake it from here. Nothing you type is sent until it is back.`.trim() }))));
  }
  if (d.draft) {
    out.push(
      h(
        "div",
        { class: "draft" },
        h("span", { class: "t-cap-strong", text: "Your draft" }),
        h("span", { class: "t-body", text: d.draft }),
        h(
          "div",
          { class: "toggle-row" },
          h("span", { class: "grow t-text" }, "Send when it's back", h("span", { class: "t-cap muted", text: "It will say how late it ran" })),
          h("button", { class: "toggle", type: "button", role: "switch", "aria-checked": d.sendWhenBack ? "true" : "false", "aria-label": "Send when it's back", onclick: () => ctl.composer.setSendWhenBack(!d.sendWhenBack) }),
        ),
      ),
    );
  }
  if (c === "unreachable") {
    out.push(
      h(
        "div",
        { class: "awaygap" },
        h("span", { class: "t-cap-strong", text: "Or this phone is off the tailnet" }),
        h(
          "div",
          { class: "notice notice-bad" },
          icon("ban", cls("icon-lg", "bad")),
          h("span", { class: "grow" }, h("strong", { class: "t-body strong", text: "Can't reach your laptop." }), h("span", { class: "t-text", text: "Open Tailscale and turn it on. Her pushes still arrive without it." }), h("button", { class: "btn btn-sm t-btn", type: "button", onclick: () => ctl.onVisible() }, "Try again")),
        ),
      ),
    );
  }
  return out;
}

function laptopPanel(ctl) {
  const g = groupsForDisplay(ctl.hello).find((x) => x.verdict === "laptop");
  if (!g) return null;
  const ic = ["terminal", "monitor", "shield", "sliders", "clipboard", "lock"];
  return h(
    "div",
    { class: "grp grp-plain" },
    h("span", { class: "t-cap-strong gpanel-head", text: "Only at your laptop" }),
    g.items.map((it, i) => h("div", { class: "gpanel-item t-text status" }, icon(ic[i] || "lock", cls("icon-md", "muted")), it)),
  );
}

function consoleScreen(ctl, ctx) {
  const away = ctl.ui.conn !== "online" && ctl.ui.conn !== "connecting";
  const kids = [];
  if (ctl.ui.refusal) {
    kids.push(
      h("div", { class: "notice notice-warn", role: "status" }, icon("lock", cls("icon-lg", "warn")), h("span", { class: "grow" }, h("strong", { class: "t-body strong", text: ctl.ui.refusal.title }), h("span", { class: "t-text", text: ctl.ui.refusal.detail })), h("button", { class: "back", type: "button", "aria-label": "Dismiss", onclick: () => ctl.dismissRefusal() }, icon("x", "icon-md"))),
    );
  }
  if (away) {
    // The banners, then the last deck the laptop gave this phone, read-only (A33.9): flipping back through cards works, nothing that
    // would ask her for something does. It is only what is in memory: nothing of the conversation is stored on the phone.
    const last = ctl.model.deck();
    const old = last.total ? deck(ctl) : null;
    if (old) for (const b of old.el.querySelectorAll(".btn, .suggest .chip")) b.disabled = true;
    return h(
      "div",
      { class: "screen scroll" },
      ...kids,
      ...awayBanners(ctl),
      old ? [h("span", { class: "t-cap-strong awaygap", text: "What you had before it went quiet" }), h("div", { class: "deck-readonly", "aria-label": "Earlier requests, read-only" }, old.el)] : null,
      h("div", { class: "bottomgap" }),
    );
  }
  const d = deck(ctl);
  ctx.meter = d.meter;
  const front = ctl.model.deck().cards[ctl.model.deck().index];
  const refused = front && front.phase === "error" && front.error && front.error.reason === "needs_laptop" && ctl.ui.voice.state === "idle";
  if (refused) return h("div", { class: "screen" }, ...kids, topicChips(ctl), h("div", { class: "scroll lead" }, d.el, h("div", { class: "bottomgap" }), laptopPanel(ctl), h("div", { class: "bottomgap" })));
  return h("div", { class: "screen" }, ...kids, topicChips(ctl), d.el);
}

// ---- Inbox --------------------------------------------------------------------------------------------------------

function inboxButtons(ctl, buttons) {
  if (!buttons || !buttons.length) return null;
  return h(
    "div",
    { class: "btn-row" },
    buttons.map((b) => h("button", { class: cls("btn", "t-btn", b.role === "yes" || b.review !== undefined ? (b.role === "yes" ? "btn-primary" : "") : ""), type: "button", onclick: guard(ctl, () => ctl.press(b)) }, b.label)),
  );
}

function inboxScreen(ctl) {
  const ib = ctl.model.inbox();
  const now = ctl.now();
  const word = ib.count ? `${ib.count} need${ib.count === 1 ? "s" : ""} you` : "Nothing needs you";
  const kids = [pageBar("Inbox", word)];
  const body = [];
  if (ib.needs.length) {
    body.push(h("div", { class: "section t-section", text: "Needs you" }));
    for (const it of ib.needs) {
      body.push(h("div", { class: "item" }, h("div", { class: "item-head" }, h("span", { class: "dot working" }), h("span", { class: "t-cap muted", text: it.source || "" }), h("span", { class: "t-cap muted", text: util.ago(it.at, now) })), h("p", { class: "t-body-strong", text: it.title }), inboxButtons(ctl, it.buttons)));
    }
  }
  if (ib.done.length) {
    body.push(h("div", { class: "section t-section", text: "Done while you were out" }));
    for (const it of ib.done) {
      body.push(
        h(
          "button",
          { class: "item item-flat", type: "button", onclick: guard(ctl, () => (it.open ? ctl.openItem(it.open) : null)) },
          icon("check", cls("icon-lg", "ok")),
          h("span", { class: "body t-text" }, it.title, h("br"), h("span", { class: "t-cap muted", text: [it.detail, util.ago(it.at, now)].filter(Boolean).join(" · ") })),
          icon("next", cls("icon-md", "muted")),
        ),
      );
    }
  }
  if (!body.length) body.push(h("div", { class: "emptydeck" }, icon("inbox", cls("icon-xl", "muted")), h("p", { class: "t-answer", text: "All clear." }), h("p", { class: "t-small muted", text: "Her questions, finished threads and what waits for your yes show up here." })));
  return h("div", { class: "screen" }, ...kids, h("div", { class: "scroll lead" }, body, h("div", { class: "bottomgap" })));
}

// An item opened from the Inbox or from a notification: fetched now, one tap.
function itemScreen(ctl) {
  const it = ctl.ui.item || { loading: true };
  const back = { label: "Back to Inbox", onclick: () => ctl.closeItem() };
  const fromPush = ctl.ui.item && ctl.ui.item.fromNotification;
  if (it.loading) return h("div", { class: "screen" }, pageBar("Opening…", null, back), h("div", { class: "bigcard" }, h("div", { class: "skel", "aria-hidden": "true" }, h("i"), h("i"), h("i")), h("span", { class: "t-cap muted", text: "Fetching it from your laptop." })));
  if (it.error) return h("div", { class: "screen" }, pageBar("Inbox", null, back), h("div", { class: "bigcard" }, h("p", { class: "t-answer", text: it.error }), h("button", { class: "btn btn-lg t-btn-lg", type: "button", onclick: () => ctl.closeItem() }, "Back to Inbox")));
  const x = it.item;
  const now = ctl.now();
  const hold = h("button", { class: "btn btn-lg btn-block t-btn-lg", type: "button", "aria-label": "Say something else", onclick: talk(ctl, { after: () => ctl.go("console") }) }, icon("mic", "icon-lg"), "Say something else");
  return h(
    "div",
    { class: "screen" },
    pageBar(x.title, fromPush ? "from a notification" : null, back),
    h(
      "div",
      { class: "scroll lead" },
      h(
        "div",
        { class: "bigcard" },
        h("p", { class: "t-answer", text: x.headline }),
        x.quote ? h("div", { class: "quote" }, h("span", { class: "head t-cap" }, h("span", { class: "info t-label", text: x.quote.from }), h("span", { class: "muted", text: `${util.ago(x.quote.at, now)} ago` })), h("p", { class: "t-text", text: x.quote.text })) : null,
        x.would ? h("div", { class: "would" }, h("span", { class: "t-cap-strong", text: x.would.label }), h("p", { class: "t-text", text: x.would.text })) : null,
        h("span", { class: "t-cap muted status" }, icon("check", cls("icon-sm", "ok")), "Fetched from your laptop just now. The notification only carried the first line."),
      ),
    ),
    h(
      "div",
      { class: "bottom" },
      (x.buttons || []).length ? h("div", { class: "btn-row" }, x.buttons.map((b) => h("button", { class: cls("btn", "btn-lg", "t-btn-lg", b.role === "yes" && "btn-primary btn-wide"), type: "button", onclick: guard(ctl, () => ctl.press(b)) }, b.label))) : null,
      x.say ? hold : null,
    ),
  );
}

// ---- Today ----------------------------------------------------------------------------------------------------------

function todayScreen(ctl) {
  const t = ctl.model.data.today;
  const now = ctl.now();
  const head = pageBar("Today", t ? util.fullDay(t.ts || now) : "");
  if (!t) return h("div", { class: "screen" }, head, h("div", { class: "emptydeck" }, h("p", { class: "t-answer", text: "Nothing to show yet." }), h("p", { class: "t-small muted", text: ctl.ui.conn === "online" ? "Pull it from the laptop in a moment." : "Today comes from your laptop, which can't be reached right now." })));
  const tile = (x) =>
    h("div", { class: "tile" }, h("span", { class: "num t-num" }, x.value, x.note ? h("span", { class: cls("t-cap", x.note.tone === "warning" && "warn"), text: x.note.text }) : null), h("span", { class: "t-cap", text: x.label }));
  const when = (at) => {
    const ahead = (at - now) / 1000;
    return ahead > 0 && ahead < 3600 ? `${util.clock(at)} · in ${util.duration(ahead)}` : `${util.day(at, now)} ${util.clock(at)}`.replace("Today ", "");
  };
  return h(
    "div",
    { class: "screen" },
    head,
    h(
      "div",
      { class: "scroll lead" },
      h("div", { class: "brief" }, h("p", { class: "t-answer", text: t.headline })),
      h("div", { class: "tiles" }, (t.tiles || []).map(tile)),
      t.next && t.next.length
        ? [
            h("div", { class: "section t-section", text: "Next" }),
            h(
              "div",
              { class: "grp grp-plain" },
              t.next.map((n) => {
                // One line: her icon, the words, one accessory (a time, or a few words). A row with something behind it opens it.
                const kids = [icon(n.icon || "calendar", cls("icon-lg", "muted")), h("span", { class: "grow t-row", text: n.title }), n.note || n.at ? h("span", { class: "t-cap-mono muted", text: n.note || when(n.at) }) : null];
                return n.open ? h("button", { class: "today-row today-open", type: "button", onclick: guard(ctl, () => ctl.openItem(n.open)) }, ...kids) : h("div", { class: "today-row" }, ...kids);
              }),
            ),
          ]
        : null,
      t.due && t.due.length
        ? [
            h("div", { class: "section t-section", text: "Due today" }),
            h("div", { class: "grp grp-plain" }, t.due.map((n) => h("div", { class: "today-row" }, statusGlyph(n.status), h("span", { class: "grow t-row", text: n.title }), n.key ? h("span", { class: "t-cap-mono muted", text: n.key }) : null))),
            t.more_due ? h("span", { class: "t-cap muted more-due", text: `and ${t.more_due} more` }) : null,
          ]
        : null,
      h("div", { class: "bottomgap" }),
    ),
  );
}

// ---- Settings ---------------------------------------------------------------------------------------------------

function toggleRow(ctl, { label, cap, on, key, disabled }) {
  const btn = h("button", { class: "toggle", type: "button", role: "switch", "aria-checked": on ? "true" : "false", "aria-label": label, disabled });
  btn.addEventListener("click", guard(ctl, () => ctl.setSetting(key, btn.getAttribute("aria-checked") !== "true")));
  return h("div", { class: "toggle-row" }, h("span", { class: "grow t-body" }, label, cap ? h("span", { class: "t-cap muted", text: cap }) : null), btn);
}

function navRow({ ic, label, cap, right, onclick }) {
  return h("button", { class: "srow", type: "button", onclick }, ic ? icon(ic, "icon-lg") : null, h("span", { class: "grow t-body" }, label, cap ? h("span", { class: "t-cap muted", text: cap }) : null), right || icon("next", cls("icon-md", "muted")));
}

function settingsScreen(ctl) {
  const m = ctl.model.data;
  const s = m.settings;
  const now = ctl.now();
  const me = (m.devices || []).find((d) => d.self) || (ctl.ui.device ? { ...ctl.ui.device, kind: "app", self: true } : null);
  const online = ctl.ui.conn === "online";
  const sections = [pageBar("Settings")];
  const body = [];
  body.push(h("div", { class: "section t-section settings", text: "This phone" }));
  body.push(
    h(
      "div",
      { class: "grp" },
      me
        ? h("div", { class: "srow" }, icon("phone", "icon-lg"), h("span", { class: "grow t-body" }, me.name, h("span", { class: "t-cap muted", text: ["Paired " + (me.paired ? util.soft(util.day(me.paired, now)) : ""), me.seen ? `seen ${util.ago(me.seen, now) === "now" ? "now" : util.ago(me.seen, now) + " ago"}` : "", me.ip].filter((x) => x && x.trim()).join(" · ") })), h("span", { class: cls("status t-label", online ? "ok" : "warn") }, h("span", { class: "dot" }), online ? "Online" : "Away"))
        : null,
      navRow({ label: "What this phone may do", cap: "Everything except your laptop's hands", onclick: () => ctl.go("may") }),
    ),
  );
  body.push(h("div", { class: "section t-section settings", text: "Notifications" }));
  const ps = ctl.ui.push.state;
  const notifRow =
    ps === "granted" && ctl.ui.push.registered === false
      ? h("div", { class: "srow" }, h("span", { class: "grow t-body" }, "Allowed, but not signed up", h("span", { class: "t-cap muted", text: "iOS allows them; your laptop doesn't have this phone's sign-up yet" })), h("button", { class: "btn btn-sm btn-primary t-btn", type: "button", onclick: guard(ctl, () => ctl.enableNotifications()) }, "Finish"))
      : ps === "granted"
      ? h("div", { class: "srow" }, h("span", { class: "grow t-body" }, "Notifications are on", h("span", { class: "t-cap muted", text: "iOS shows them; she can't see them" })), h("button", { class: "btn btn-sm t-btn", type: "button", onclick: guard(ctl, () => ctl.sendTest()) }, "Send a test"))
      : ps === "default"
        ? h("div", { class: "srow" }, h("span", { class: "grow t-body" }, "Notifications are off", h("span", { class: "t-cap muted", text: "iOS asks once, when you tap" })), h("button", { class: "btn btn-sm btn-primary t-btn", type: "button", onclick: guard(ctl, () => ctl.enableNotifications()) }, "Allow"))
        : h("div", { class: "srow" }, h("span", { class: "grow t-body" }, "Notifications are off", h("span", { class: "t-cap muted", text: ctl.ui.push.words })));
  if (s) {
    const q = s.quiet || { on: false };
    body.push(
      h(
        "div",
        { class: "grp" },
        toggleRow(ctl, { label: "Her questions and yes-or-no asks", on: s.notify.ask, key: "notify.ask" }),
        toggleRow(ctl, { label: "Finished threads and CI", on: s.notify.done, key: "notify.done" }),
        toggleRow(ctl, { label: "News from Slack and Jira", on: s.notify.news, key: "notify.news" }),
        toggleRow(ctl, { label: "Morning brief and meetings", on: s.notify.brief, key: "notify.brief" }),
        toggleRow(ctl, { label: "Only when I'm away from the laptop", cap: "Idle for 2 minutes, locked or lid closed", on: s.away_only, key: "away_only" }),
        h(
          "div",
          { class: "srow" },
          h("span", { class: "grow t-body", text: "What the lock screen shows" }),
          h("div", { class: "segmented t-label", role: "group", "aria-label": "What the lock screen shows" }, [["line", "A line"], ["generic", "Just “needs you”"]].map(([v, l]) => h("button", { type: "button", "aria-pressed": s.push_detail === v ? "true" : "false", onclick: guard(ctl, () => ctl.setSetting("push_detail", v)) }, l))),
        ),
        navRow({ label: "Quiet hours", right: h("span", { class: "t-cap-mono muted", text: q.on ? `${q.from} – ${q.to}` : "Off" }), onclick: () => ((ctl.ui.sheet = { type: "quiet" }), ctl.change()) }),
        notifRow,
      ),
    );
  } else body.push(h("div", { class: "grp" }, notifRow));
  body.push(h("div", { class: "section t-section settings", text: "Voice" }));
  const micWords = { granted: ["Allowed", "ok"], denied: ["Blocked in iOS Settings", "warn"], unsupported: ["Not here", "warn"], unknown: ["Asks when you first hold", "muted"] }[ctl.ui.mic];
  body.push(
    h(
      "div",
      { class: "grp" },
      h("div", { class: "srow" }, h("span", { class: "grow t-body" }, "Tap the mic to talk", h("span", { class: "t-cap muted", text: "Audio goes to your laptop only, not to Apple" })), h("span", { class: cls("status t-label", micWords[1]) }, ctl.ui.mic === "granted" ? icon("check", "icon-md") : null, micWords[0])),
      toggleRow(ctl, { label: "Speak her replies at the laptop", cap: "Her voice also comes out of the laptop when you ask from here. Also the speaker button at the top of the console.", on: !!(m.settings && m.settings.speak_laptop), key: "speak_laptop" }),
      h("div", { class: "toggle-row" }, h("span", { class: "grow t-body" }, "Speak her replies here", h("span", { class: "t-cap muted", text: "Her voice on this phone. Coming later." })), h("button", { class: "toggle", type: "button", role: "switch", "aria-checked": "false", "aria-label": "Speak her replies here", disabled: true })),
    ),
  );
  body.push(h("div", { class: "section t-section settings", text: "Siri and Apple Watch" }));
  body.push(h("div", { class: "grp" }, navRow({ label: "“Ask Katniss” shortcut", cap: "Action Button, Back Tap, Hey Siri", onclick: () => ctl.go("siri") }), navRow({ label: "Apple Watch", cap: "Notifications mirror, read-only", onclick: () => ((ctl.ui.sheet = { type: "watch" }), ctl.change()) })));
  if (m.devices && m.devices.length) {
    body.push(h("div", { class: "section t-section settings", text: "Paired with your laptop" }));
    body.push(
      h(
        "div",
        { class: "grp" },
        m.devices.map((d) =>
          h("div", { class: "srow" }, icon(d.kind === "shortcut" ? "square-terminal" : "phone", "icon-lg"), h("span", { class: "grow t-body" }, `${d.kind === "shortcut" ? "Shortcut · " : ""}${d.name}${d.self ? " · this phone" : ""}`, h("span", { class: "t-cap muted", text: d.self ? `App · seen ${util.ago(d.seen, now) === "now" ? "now" : util.ago(d.seen, now) + " ago"}` : `Used ${util.ago(d.seen, now)} ago · remove it at the laptop` }))),
        ),
      ),
    );
  }
  body.push(h("div", { class: "padx stack" }, h("div", { class: "bottomgap" }), h("button", { class: "btn btn-danger btn-block t-btn", type: "button", onclick: () => ((ctl.ui.sheet = { type: "remove" }), ctl.change()) }, "Remove this phone"), h("p", { class: "t-cap muted", text: "A phone can remove only itself. Lost it? Say “revoke my phone” at the laptop: it is cut off within two seconds. Also remove it in the Tailscale admin console." }), h("p", { class: "t-cap muted center", text: `Version ${ctl.appVersion() || "dev"}` })));
  body.push(h("div", { class: "section t-section settings", text: "Activity" }));
  body.push(h("div", { class: "grp" }, navRow({ label: "Last 20 things this phone did", cap: "Shown on the laptop too", onclick: () => ctl.go("activity") })));
  body.push(h("p", { class: "t-cap-mono muted padx", text: "Through your tailnet only · v1" }));
  body.push(h("div", { class: "bottomgap" }));
  return h("div", { class: "screen" }, ...sections, h("div", { class: "scroll lead" }, body));
}

function mayScreen(ctl) {
  const back = { label: "Back to Settings", onclick: () => ctl.go("settings") };
  const groups = groupsForDisplay(ctl.hello);
  return h(
    "div",
    { class: "screen" },
    pageBar("What this phone may do", null, back),
    h(
      "div",
      { class: "scroll lead" },
      h("p", { class: "t-cap muted padx", text: "Your laptop decides this, not the app. Only you can change it, at the laptop." }),
      groups.length
        ? groups.map((g) => {
            const [ic, tone] = VERDICT_ICON[g.verdict];
            return h("div", { class: "gpanel" }, h("div", { class: cls("gpanel-head", "t-body-strong", tone) }, icon(ic, "icon-lg"), g.title || MODE_LABEL[g.verdict]), (g.items || []).map((it) => h("div", { class: "gpanel-item t-text", text: it })));
          })
        : h("p", { class: "t-body muted padx", text: "I couldn't read the list from your laptop. Try again when it is back." }),
      h("p", { class: "t-cap muted padx", text: "A spoken yes on the phone is never a confirm: you tap. She says why when she can't do something here." }),
      h("div", { class: "padx stack" }, h("div", { class: "bottomgap" }), h("button", { class: "btn btn-danger btn-block t-btn", type: "button", onclick: () => ((ctl.ui.sheet = { type: "remove" }), ctl.change()) }, "Remove this phone")),
      h("div", { class: "bottomgap" }),
    ),
  );
}

async function copyText(ctl, getText, words) {
  try {
    if (navigator.clipboard && typeof ClipboardItem !== "undefined") {
      const blob = (async () => new Blob([await getText()], { type: "text/plain" }))();
      await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
    } else await navigator.clipboard.writeText(await getText());
    ctl.toast(words, { tone: "ok" });
  } catch {
    ctl.toast("I couldn't copy that. Hold the text and choose Copy.", { tone: "danger" });
  }
}

function siriScreen(ctl) {
  const back = { label: "Back to Settings", onclick: () => ctl.go("settings") };
  const origin = (ctl.hello && ctl.hello.origin) || "";
  const url = `${origin}/v1/shortcut`;
  const st = (n, ...body) => h("div", { class: "recipe" }, h("span", { class: "num-badge t-label", text: String(n) }), h("span", { class: "grow" }, ...body));
  return h(
    "div",
    { class: "screen" },
    pageBar("“Ask Katniss” shortcut", null, back),
    h(
      "div",
      { class: "scroll lead" },
      h("p", { class: "t-cap muted padx", text: "Build it once in the Shortcuts app, four actions. Then give it to the Action Button, Back Tap or “Hey Siri, ask Katniss”." }),
      st(1, h("strong", { class: "t-body", text: "Dictate Text" }), h("span", { class: "t-cap muted", text: "Stop listening after a pause" })),
      st(
        2,
        h("strong", { class: "t-body", text: "Get Contents of URL" }),
        h("span", { class: "code t-code", text: url }),
        h("span", { class: "t-cap muted" }, "Method POST · Request body JSON · field ", h("span", { class: "mono", text: "text" }), " = Dictated Text · header ", h("span", { class: "mono", text: "Authorization" })),
        h("span", { class: "code t-code", text: "Bearer ••••••••••••••••••••" }),
        h("span", { class: "t-cap muted", text: "Copy token makes a new token each time: the old one stops working." }),
        h("span", { class: "btn-row" }, h("button", { class: "btn btn-sm t-label", type: "button", onclick: () => copyText(ctl, () => url, "Copied the address.") }, "Copy URL"), h("button", { class: "btn btn-sm t-label", type: "button", disabled: ctl.ui.shortcut.busy, onclick: () => copyText(ctl, async () => `Bearer ${await ctl.shortcutToken()}`, "Copied the shortcut's token.") }, "Copy token")),
      ),
      st(3, h("strong", { class: "t-body", text: "Get Dictionary Value" }), h("span", { class: "t-cap muted" }, "Key ", h("span", { class: "mono", text: "said" }))),
      st(4, h("strong", { class: "t-body", text: "Speak Text" }), h("span", { class: "t-cap muted", text: "Or Show Result. Her own voice is a later step." })),
      h("div", { class: "recipe notice-warn" }, icon("shield", cls("icon-lg", "warn")), h("span", { class: "grow t-text" }, h("strong", { text: "A shortcut can be shared with its token inside. " }), "This one may read, change your own todos and notes, and make previews. Anything that leaves your laptop waits here for your tap.")),
      h("div", { class: "section t-section", text: "What Siri shows" }),
      h("div", { class: "bigcard" }, h("span", { class: "t-cap-strong status" }, mark({ still: false }), "Ask Katniss"), h("span", { class: "t-small you", text: "— when is my standup" }), h("p", { class: "t-answer-sm", text: "At 4:30, in twenty minutes. Jazer moved it from four." }), h("span", { class: "t-cap muted status" }, icon("volume", "icon-sm"), "Spoken · 3.1 s")),
      h("div", { class: "bigcard" }, h("span", { class: "t-small you", text: "— tell Jazer I'll send it tonight" }), h("p", { class: "t-answer-sm", text: "I've put it in Katniss for you to confirm." }), h("span", { class: "t-cap muted status" }, icon("bell", "icon-sm"), "A notification is on its way. Tap it to review.")),
      h("div", { class: "bottomgap" }),
    ),
  );
}

function activityScreen(ctl) {
  const back = { label: "Back to Settings", onclick: () => ctl.go("settings") };
  const now = ctl.now();
  const rows = ctl.model.data.activity || [];
  return h(
    "div",
    { class: "screen" },
    pageBar("Activity", null, back),
    h("div", { class: "scroll lead" }, h("p", { class: "t-cap muted padx", text: "The last 20 things this phone did, as your laptop recorded them. Words only, no message text." }), rows.length ? h("div", { class: "gpanel" }, rows.slice(0, 20).map((r) => h("div", { class: "gpanel-item t-text status" }, icon(r.outcome === "ok" ? "check" : "lock", cls("icon-md", r.outcome === "ok" ? "ok" : "warn")), h("span", { class: "grow", text: r.words }), h("span", { class: "t-cap muted", text: util.ago(r.at, now) })))) : h("p", { class: "t-body muted padx", text: "Nothing yet." }), h("div", { class: "bottomgap" })),
  );
}

// ---- the shell ---------------------------------------------------------------------------------------------------

export function createApp(ctl, { root, overlay, live, env }) {
  // `code` starts as the one from a scanned QR, if there was one (`autoPair`: pair with it as soon as this is the pairing page).
  const local = { code: env.pairCode || "", name: undefined, skipInstall: false, deviceName: env.deviceName || "iPhone", autoPair: !!env.pairCode };
  const bar = h("div");
  const main = h("div", { class: "screen" });
  const composer = createComposer(ctl);
  const stopRow = h("div", { class: "stoprow", hidden: true }, h("button", { class: "btn btn-lg btn-block t-btn-lg", type: "button", onclick: guard(ctl, () => ctl.stop()) }, h("span", { class: "stopglyph" }), "Stop"));
  const tabs = h("div");
  const dock = h("div", { class: "dock" }, composer.el, stopRow, tabs);
  const toasts = h("div");
  const hostApp = h("div", { class: "screen" }, bar, main, dock);
  const sheetHost = h("div");
  overlay.append(sheetHost, toasts);
  const sheets = createSheets(ctl, sheetHost, (t) => t && (live.textContent = t));

  let mode = null;
  let chipsLeft = 0;
  let lastName = null;
  let meter = null;
  let hist = Array.from({ length: 20 }, () => 0);
  let ticker = null;
  let announced = "";

  ctl.onLevel((l) => {
    hist = [...hist.slice(1), l];
    if (meter) meter.bars.forEach((b, i) => b.style.setProperty("--level", String(Math.max(0.12, hist[i]))));
  });

  const scrolls = new Map();
  const busyPhase = (c) => c && ["working", "saying", "hearing", "sending"].includes(c.phase);

  function modeNow() {
    const s = ctl.ui.session;
    if (s === "ready") return "app";
    if (s === "allow") return "allow";
    if (s === "unpaired") return env.isIOS && !env.standalone && !local.skipInstall ? "install" : "pair";
    return "boot";
  }

  function render() {
    const m = modeNow();
    if (m !== mode) {
      mode = m;
      root.replaceChildren(m === "app" ? hostApp : "");
    }
    if (m === "boot") return void root.replaceChildren(h("div", { class: "screen" }, h("div", { class: "emptydeck" }, mark({ large: true, turning: true }))));
    if (m === "install") return void root.replaceChildren(installScreen(ctl, local));
    // The installed app's first look at the pairing page: ask the gateway whether Safari left a code for this phone.
    if (m === "pair" && !local.stagedAsked && local.code.length < 8 && env.standalone) {
      local.stagedAsked = true;
      ctl.stagedPair().then((code) => {
        if (code && code.length === 8 && local.code.length < 8 && ctl.ui.session === "unpaired") {
          local.code = code;
          local.autoPair = true;
          render();
        }
      });
    }
    if (m === "pair" && local.autoPair) {
      local.autoPair = false;
      if (local.code.length === 8) queueMicrotask(guard(ctl, () => ctl.pair(local.code, local.deviceName)));
    }
    if (m === "pair") {
      const focused = document.activeElement && document.activeElement.id === "code";
      root.replaceChildren(pairScreen(ctl, local));
      if (focused) root.querySelector("#code").focus();
      return;
    }
    if (m === "allow") {
      const keep = document.activeElement && document.activeElement.id === "nm";
      root.replaceChildren(allowScreen(ctl, local));
      if (keep) root.querySelector("#nm").focus();
      return;
    }
    if (root.firstChild !== hostApp) root.replaceChildren(hostApp);
    const name = ctl.ui.screen.name;
    const prev = main.querySelector(".scroll");
    if (prev) scrolls.set(prev.dataset.key, prev.scrollTop);
    // The topic chips are drawn again with every change: keep where the strip was scrolled to, so choosing a tab doesn't throw the
    // list back to its start (found on the phone, with many tabs).
    const oldChips = main.querySelector(".chips");
    if (oldChips) chipsLeft = oldChips.scrollLeft;
    const ctx = { meter: null };
    const screens = { console: () => consoleScreen(ctl, ctx), inbox: () => inboxScreen(ctl), today: () => todayScreen(ctl), settings: () => settingsScreen(ctl), may: () => mayScreen(ctl), siri: () => siriScreen(ctl), item: () => itemScreen(ctl), activity: () => activityScreen(ctl) };
    // A screen that can't be drawn (an answer from the laptop in a shape the app didn't expect) says so in words and leaves the way back,
    // instead of leaving the tabs dead (found on the phone: Settings threw, and nothing else answered).
    let view;
    try {
      view = (screens[name] || screens.console)();
    } catch (e) {
      console.error(`screen ${name}:`, e);
      view = h(
        "div",
        { class: "screen" },
        h("div", { class: "appbar" }, h("h1", { class: "t-title", text: "That screen didn't open" })),
        h(
          "div",
          { class: "scroll lead" },
          h("div", { class: "notice notice-bad", role: "alert" }, icon("ban", cls("icon-lg", "bad")), h("span", { class: "grow t-text" }, "The app couldn't draw this one. That is a fault in the app, not in your laptop. Everything else still works.", h("span", { class: "t-cap muted", text: ` (${String((e && e.message) || e).slice(0, 100)})` }))),
          h("div", { class: "padx btn-gap" }, h("button", { class: "btn btn-lg btn-block t-btn-lg", type: "button", onclick: () => ctl.go("console") }, "Back to Console")),
        ),
      );
    }
    if (name === "console") {
      bar.replaceChildren(consoleBar(ctl));
      main.replaceChildren(...view.childNodes);
    } else {
      bar.replaceChildren(...[...view.childNodes].filter((n) => n.classList && n.classList.contains("appbar")));
      main.replaceChildren(...[...view.childNodes].filter((n) => !(n.classList && n.classList.contains("appbar"))));
    }
    const chips = main.querySelector(".chips");
    if (chips) {
      chips.scrollLeft = chipsLeft;
      // the chosen tab stays in view: scrolled to only when it is not (nearest edge), never recentred
      const on = chips.querySelector('.chip[aria-pressed="true"]');
      if (on) {
        const l = on.offsetLeft;
        const r = l + on.offsetWidth;
        if (l < chips.scrollLeft) chips.scrollLeft = Math.max(0, l - CHIP_MARGIN);
        else if (r > chips.scrollLeft + chips.clientWidth) chips.scrollLeft = r - chips.clientWidth + CHIP_MARGIN;
      }
    }
    const sc = main.querySelector(".scroll");
    if (sc) {
      sc.dataset.key = name;
      // A screen opens at its top; only a redraw of the screen already showing keeps its place.
      if (name === lastName && scrolls.has(name)) sc.scrollTop = scrolls.get(name);
    }
    lastName = name;
    meter = ctx.meter;
    if (meter) meter.bars.forEach((b, i) => b.style.setProperty("--level", String(Math.max(0.12, hist[i]))));
    const isConsole = name === "console";
    const front = ctl.model.deck().cards[ctl.model.deck().index];
    const listening = ctl.ui.voice.state === "listening" || ctl.ui.voice.state === "starting";
    const away = ctl.ui.conn !== "online" && ctl.ui.conn !== "connecting";
    composer.el.hidden = !isConsole || (busyPhase(front) && !listening && !away);
    stopRow.hidden = !(isConsole && busyPhase(front) && !listening && !away);
    composer.sync();
    const pushed = ["item", "may", "siri", "activity"].includes(name);
    tabs.replaceChildren(...(pushed ? [] : [tabbar(ctl)]));
    sheets.sync();
    toasts.replaceChildren(toastView(ctl));

    clearInterval(ticker);
    if (listening) {
      ticker = setInterval(() => {
        const t = main.querySelector(".card .t-mono");
        if (t) t.textContent = `${util.timer(ctl.voice.elapsed())} · up to 60 s`;
        composer.setTime(util.timer(ctl.voice.elapsed()));
      }, VOICE.tickMs);
    }
    // what a screen reader should hear: her finished line, and a toast
    const said = front && front.phase === "done" && front.said ? front.said : "";
    if (said && said !== announced) {
      announced = said;
      live.textContent = said;
    } else if (ctl.ui.toast && ctl.ui.toast.text !== announced) {
      announced = ctl.ui.toast.text;
      live.textContent = ctl.ui.toast.text;
    }
  }

  return { render, local };
}
