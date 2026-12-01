// Bottom sheets: a preview waiting for a tap or a slide, the quiet hours, removing this phone, the Apple Watch note.
// A sheet is built when it opens and not rebuilt while it stays open, so a stream event can't reset a slide in progress.
import { SLIDE } from "./config.js";
import { cls, h } from "./dom.js";
import { icon } from "./icons.js";
import { guard, renderBlocks } from "./ui.js";

// "Slide to confirm": the second deliberate gesture for what can't be taken back (PLAN A33.4). A native range input
// carries the drag, the keyboard and the screen reader's adjust gesture; a jump (a tap on the track) is not a slide.
export function slideControl({ label, onConfirm }) {
  const input = h("input", { type: "range", min: "0", max: String(SLIDE.steps), step: "1", value: "0", "aria-label": `${label}. Slide to the right to confirm.`, "aria-valuetext": "0 percent" });
  const thumb = h("span", { class: "thumb" }, icon("next", "icon-lg"));
  const box = h("div", { class: "slide" }, h("span", { class: "label t-btn", text: label }), thumb, input);
  let last = 0;
  let done = false;
  const show = (v) => {
    last = v;
    input.value = String(v);
    input.setAttribute("aria-valuetext", `${v} percent`);
    box.style.setProperty("--slide", String(v / SLIDE.steps));
  };
  const settle = async () => {
    box.classList.remove("dragging");
    if (done) return;
    if (last >= SLIDE.threshold * SLIDE.steps) {
      done = true;
      show(SLIDE.steps);
      input.disabled = true;
      const ok = await onConfirm();
      if (!ok) {
        done = false;
        input.disabled = false;
        show(0);
      }
    } else show(0);
  };
  input.addEventListener("pointerdown", () => box.classList.add("dragging"));
  input.addEventListener("input", () => {
    const v = Number(input.value);
    if (v - last > SLIDE.maxJump) return show(last); // a tap on the track, not a slide
    show(v);
  });
  input.addEventListener("change", settle);
  input.addEventListener("pointerup", settle);
  input.addEventListener("pointercancel", settle);
  input.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    show(Math.max(0, Math.min(SLIDE.steps, last + (e.key === "ArrowRight" ? SLIDE.key : -SLIDE.key))));
    if (last >= SLIDE.threshold * SLIDE.steps) settle();
  });
  return box;
}

function titleRow(title, tag) {
  return h("div", { class: "sheet-head" }, h("h2", { class: "t-sheet", id: "sheet-title", tabindex: "-1", text: title }), tag);
}

function previewSheet(ctl, p) {
  const mode = ctl.modeFor(p);
  const yes = guard(ctl, () => ctl.answerPreview(p, "yes", "tap"));
  const no = guard(ctl, () => ctl.answerPreview(p, "no"));
  if (mode === "slide") {
    return [
      h("div", { class: "sheet-head" }, p.icon ? icon(p.icon, cls("icon-lg", "bad")) : null, h("h2", { class: "t-sheet", id: "sheet-title", tabindex: "-1", text: p.title }), h("span", { class: "tag tag-danger t-label", text: p.danger || "Can't be undone" })),
      ...renderBlocks(p.blocks, ctl),
      slideControl({ label: (p.yes && p.yes.label) || "Slide to confirm", onConfirm: async () => !!((await guard(ctl, () => ctl.answerPreview(p, "yes", "slide"))()) || {}).ok }),
      h("button", { class: "btn btn-lg btn-plain t-btn-lg", type: "button", onclick: no }, (p.no && p.no.label) || "Cancel"),
      h("p", { class: "t-cap muted", text: "Merging, deleting a Jira issue, a release and removing a coding project need this second gesture on the phone. Deleting your data does not exist here." }),
    ];
  }
  return [
    titleRow(p.title, p.leaves ? h("span", { class: "tag tag-info t-label" }, icon("send", "icon-sm"), p.leaves) : null),
    ...renderBlocks(p.blocks, ctl),
    h("div", { class: "btn-row" }, h("button", { class: "btn btn-lg t-btn-lg", type: "button", onclick: no }, (p.no && p.no.label) || "No"), h("button", { class: "btn btn-lg btn-primary btn-wide t-btn-lg", type: "button", onclick: yes }, (p.yes && p.yes.label) || "Yes")),
    h("p", { class: "t-cap muted", text: "Your tap is the yes. She never confirms for you, and it can only be answered once." }),
  ];
}

function quietSheet(ctl) {
  const q = (ctl.model.data.settings && ctl.model.data.settings.quiet) || { on: false, from: "22:00", to: "07:00" };
  const save = (patch) => ctl.setSetting("quiet", { ...(ctl.model.data.settings.quiet || q), ...patch });
  const from = h("input", { class: "field t-input", type: "time", value: q.from, "aria-label": "Quiet from", onchange: (e) => save({ from: e.target.value }) });
  const to = h("input", { class: "field t-input", type: "time", value: q.to, "aria-label": "Quiet until", onchange: (e) => save({ to: e.target.value }) });
  const on = h("button", { class: "toggle", type: "button", role: "switch", "aria-checked": q.on ? "true" : "false", "aria-label": "Quiet hours" });
  on.addEventListener("click", () => {
    const next = on.getAttribute("aria-checked") !== "true";
    on.setAttribute("aria-checked", String(next));
    save({ on: next });
  });
  return [
    titleRow("Quiet hours"),
    h("p", { class: "t-text muted", text: "No notifications in these hours. She still waits for you in the Inbox." }),
    h("div", { class: "toggle-row" }, h("span", { class: "grow t-body", text: "Quiet hours" }), on),
    h("div", { class: "btn-row" }, h("label", { class: "stack t-cap muted" }, "From", from), h("label", { class: "stack t-cap muted" }, "Until", to)),
    h("button", { class: "btn btn-lg btn-primary t-btn-lg", type: "button", onclick: () => ctl.closeSheet() }, "Done"),
  ];
}

function removeSheet(ctl) {
  return [
    titleRow("Remove this phone?"),
    h("p", { class: "t-text muted", text: "Your laptop stops listening to it and its notifications are deleted. To use it again you pair it again with a new code. Also remove it in the Tailscale admin console if you lost it." }),
    h("div", { class: "btn-row" }, h("button", { class: "btn btn-lg t-btn-lg", type: "button", onclick: () => ctl.closeSheet() }, "Cancel"), h("button", { class: "btn btn-lg btn-danger t-btn-lg", type: "button", onclick: guard(ctl, () => ctl.revokeSelf()) }, "Remove this phone")),
  ];
}

function deleteTopicSheet(ctl, sheet) {
  const name = sheet.title || "this tab";
  return [
    titleRow("Delete this tab?"),
    h("p", { class: "t-text" }, h("strong", { text: name }), " and everything said in it will be deleted from your laptop: what you asked, what she answered, her steps. This can't be undone. To keep it but hide it, close the tab at the laptop instead."),
    h("div", { class: "btn-row" }, h("button", { class: "btn btn-lg t-btn-lg", type: "button", onclick: () => ctl.closeSheet() }, "Cancel"), h("button", { class: "btn btn-lg btn-danger t-btn-lg", type: "button", onclick: guard(ctl, () => ctl.deleteTopic(sheet.topic)) }, "Delete")),
  ];
}

function watchSheet(ctl) {
  return [
    titleRow("Apple Watch"),
    h("p", { class: "t-text", text: "Her notifications mirror to a paired Apple Watch, read-only: iOS gives a web app's notification no buttons, so answering means picking up the phone." }),
    h("p", { class: "t-text", text: "Asking from the wrist needs the “Ask Katniss” shortcut and a watch that can reach your laptop through your tailnet. Apple doesn't say whether it can, so it isn't switched on until it has been tried." }),
    h("button", { class: "btn btn-lg t-btn-lg", type: "button", onclick: () => ctl.closeSheet() }, "Close"),
  ];
}

const BUILD = { preview: (ctl, s) => { const p = ctl.model.previewById(s.id); return p ? previewSheet(ctl, p) : null; }, quiet: quietSheet, remove: removeSheet, deleteTopic: deleteTopicSheet, watch: watchSheet };

// Keeps one sheet in the overlay in step with ctl.ui.sheet.
export function createSheets(ctl, host, announce) {
  let key = null;
  let scrim = null;
  let panel = null;
  let opener = null;

  function close() {
    if (!panel) return;
    const p = panel;
    const s = scrim;
    panel = scrim = null;
    p.classList.remove("on");
    s.classList.remove("on");
    // let the slide-down finish (its duration is a token) before the sheet leaves the page
    const ms = parseFloat(getComputedStyle(p).transitionDuration) * (getComputedStyle(p).transitionDuration.endsWith("ms") ? 1 : 1000) || 0;
    setTimeout(() => {
      p.remove();
      s.remove();
    }, ms);
    if (opener && opener.isConnected) opener.focus();
  }

  function sync() {
    const s = ctl.ui.sheet;
    const k = s ? `${s.type}:${s.id ?? ""}` : null;
    if (k === key && (!s || s.type !== "preview" || ctl.model.previewById(s.id))) return;
    if (s && s.type === "preview" && !ctl.model.previewById(s.id)) {
      ctl.closeSheet(); // answered somewhere else: it clears here too
      return;
    }
    key = k;
    close();
    if (!s) return;
    const build = BUILD[s.type];
    const content = build ? build(ctl, s) : null;
    if (!content) return;
    opener = document.activeElement;
    scrim = h("div", { class: "scrim", onclick: () => ctl.closeSheet() });
    panel = h("div", { class: "sheet", role: "dialog", "aria-modal": "true", "aria-labelledby": "sheet-title" }, h("span", { class: "grabber" }), content);
    panel.addEventListener("keydown", (e) => {
      if (e.key === "Escape") ctl.closeSheet();
      if (e.key !== "Tab") return;
      const f = [...panel.querySelectorAll("button, input, [tabindex]:not([tabindex='-1'])")].filter((x) => !x.disabled);
      if (!f.length) return;
      const first = f[0];
      const last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    });
    host.append(scrim, panel);
    requestAnimationFrame(() => {
      if (!panel) return;
      scrim.classList.add("on");
      panel.classList.add("on");
      const title = panel.querySelector("#sheet-title");
      if (title) title.focus({ preventScroll: true });
    });
    if (announce) announce(s.type === "preview" ? "A preview is waiting for your answer." : "");
  }
  return { sync };
}
