// Katniss on the phone: starts the controller, draws the screens, keeps the page in step with iOS suspending and
// resuming it, and registers the service worker (app shell and push; see sw.js).
import { createController } from "./controller.js";
import { createApp } from "./screens.js";

const ua = navigator.userAgent;
const isIOS = /iPhone|iPad|iPod/.test(ua) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
const standalone = navigator.standalone === true || window.matchMedia("(display-mode: standalone)").matches;

const env = {
  isIOS,
  standalone,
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
const app = createApp(ctl, { root: document.getElementById("app"), overlay: document.getElementById("overlay"), live: document.getElementById("live"), env });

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
ctl.subscribe(schedule);
app.render();
ctl.boot().then(schedule, schedule);

document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") ctl.onVisible();
});
window.addEventListener("pageshow", (e) => e.persisted && ctl.onVisible());
window.addEventListener("online", () => ctl.onOnline());

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(() => {});
  // a tapped notification while the app is open: the worker passes the id, and only the id
  navigator.serviceWorker.addEventListener("message", (e) => {
    if (e.data && e.data.type === "open-item" && typeof e.data.id === "string") ctl.openItem(e.data.id, { fromNotification: true });
  });
}
