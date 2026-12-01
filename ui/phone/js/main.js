// Katniss on the phone: starts the controller, draws the screens, keeps the page in step with iOS suspending and
// resuming it, and registers the service worker (app shell and push; see sw.js).
import { createController } from "./controller.js";
import { createApp } from "./screens.js";
import { createUpdater } from "./update.js";
import { manifestHref, pairCodeFromHash } from "./util.js";

const ua = navigator.userAgent;
const isIOS = /iPhone|iPad|iPod/.test(ua) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
const standalone = navigator.standalone === true || window.matchMedia("(display-mode: standalone)").matches;

// A scanned pairing QR opens `/#p=CODE`: take the code and clear the address (a paired app ignores it).
const pairCode = pairCodeFromHash(location.hash);
// In Safari the code stays in the address, so "Add to Home Screen" can carry it if iOS uses the page's address; the installed app (or a
// page with nothing to carry) clears it.
const carry = !!pairCode && isIOS && !standalone;
if (location.hash && !carry) history.replaceState(null, "", location.pathname + location.search);
if (carry) {
  const link = document.querySelector('link[rel="manifest"]');
  if (link) link.setAttribute("href", manifestHref(pairCode));
}

const env = {
  isIOS,
  standalone,
  pairCode,
  deviceName: /iPad/.test(ua) ? "iPad" : /iPhone/.test(ua) ? "iPhone" : "Phone",
  Notification: window.Notification,
  hasPushManager: "PushManager" in window,
  registration: () => navigator.serviceWorker.ready,
  mediaDevices: navigator.mediaDevices,
  permissions: navigator.permissions,
  AudioContext: window.AudioContext || window.webkitAudioContext,
  AudioWorkletNode: window.AudioWorkletNode,
  MediaRecorder: window.MediaRecorder,
  workletUrl: "/js/pcm-worklet.js",
  location: window.location,
  history: window.history,
};

// The design system's theme attribute: the phone follows the iPhone, and data-theme overrides it.
const forced = new URLSearchParams(location.search).get("theme");
if (forced === "light" || forced === "dark") document.documentElement.dataset.theme = forced;

function themeColor() {
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.setAttribute("content", getComputedStyle(document.documentElement).getPropertyValue("--window").trim());
}
themeColor();
window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", themeColor);

const ctl = createController({ env });
// The page that is running is the one installed on the laptop: when it comes back to the front and the laptop's is newer, reload (unless
// she is listening or something is being written).
const updater = createUpdater({ enabled: standalone, canReload: () => ctl.ui.voice.state === "idle" && !ctl.composer.state.draft && !ctl.ui.sheet });
env.appVersion = () => updater.version;
updater.start();
const app = createApp(ctl, { root: document.getElementById("app"), overlay: document.getElementById("overlay"), live: document.getElementById("live"), env });

// No zoom: a pinch or a double tap would leave the page panned sideways with its sheets cut off. (The viewport tag and
// `touch-action: manipulation` say it too; iOS only honours the gesture events in every case.)
for (const type of ["gesturestart", "gesturechange", "gestureend"]) document.addEventListener(type, (e) => e.preventDefault(), { passive: false });

// The app is exactly as big as what is visible: with the keyboard up it ends above the keyboard and the header stays
// on screen (the page itself never scrolls, so iOS would otherwise pan the whole layout to reach the field).
const vv = window.visualViewport;
if (vv) {
  const fit = () => {
    const st = document.documentElement.style;
    st.setProperty("--vvh", `${Math.round(vv.height)}px`); // ds-allow: the visible height is measured, not designed
    st.setProperty("--vvt", `${Math.round(vv.offsetTop)}px`); // ds-allow: the visible top is measured, not designed
  };
  vv.addEventListener("resize", fit);
  vv.addEventListener("scroll", fit);
  fit();
}

let queued = false;
const schedule = () => {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => {
    queued = false;
    app.render();
    themeColor();
  });
};
// And the sure way: leave the code with the gateway, under this phone's address, for the Home Screen app to pick up.
if (carry) ctl.stagePair(pairCode);
ctl.subscribe(schedule);
app.render();
ctl.boot().then(schedule, schedule);

document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") {
    ctl.onVisible();
    updater.check();
  }
  else ctl.releaseMic();
});
window.addEventListener("pagehide", () => ctl.releaseMic());
window.addEventListener("pageshow", (e) => e.persisted && ctl.onVisible());
window.addEventListener("online", () => ctl.onOnline());

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(() => {});
  // a tapped notification while the app is open: the worker passes the id, and only the id
  navigator.serviceWorker.addEventListener("message", (e) => {
    if (e.data && e.data.type === "open-item" && typeof e.data.id === "string") ctl.openItem(e.data.id, { fromNotification: true });
  });
}
