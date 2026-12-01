// Small helpers with no DOM in them, so they run under node as well.

export function uuid(cryptoObj = globalThis.crypto) {
  if (cryptoObj && typeof cryptoObj.randomUUID === "function") return cryptoObj.randomUUID();
  const bytes = new Uint8Array(16);
  if (cryptoObj && cryptoObj.getRandomValues) cryptoObj.getRandomValues(bytes);
  else for (let i = 0; i < 16; i++) bytes[i] = Math.floor(Math.random() * 256);
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const h = [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

// The design system's dates (README → Content and voice): Today, Yesterday, Tomorrow, a weekday within ±6 days,
// then "27 Nov", then "27 Nov 2025" outside the current year. 24-hour times.
export function day(ts, now = Date.now()) {
  if (!ts) return "";
  const d = new Date(ts);
  const n = new Date(now);
  const a = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const b = new Date(n.getFullYear(), n.getMonth(), n.getDate()).getTime();
  const diff = Math.round((a - b) / 86_400_000);
  if (diff === 0) return "Today";
  if (diff === -1) return "Yesterday";
  if (diff === 1) return "Tomorrow";
  if (Math.abs(diff) <= 6) return WEEKDAYS[d.getDay()];
  const base = `${d.getDate()} ${MONTHS[d.getMonth()]}`;
  return d.getFullYear() === n.getFullYear() ? base : `${base} ${d.getFullYear()}`;
}

// "Tue 1 Dec": the Today page's own date (its title already says today).
export function fullDay(ts) {
  const d = new Date(ts);
  return `${WEEKDAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}`;
}

// "today" in the middle of a sentence; weekday and dates keep their capitals.
export const soft = (w) => (["Today", "Yesterday", "Tomorrow"].includes(w) ? w.toLowerCase() : w);

export function clock(ts) {
  const d = new Date(ts);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

// "9 min", "1 h", "2 days": how long ago, in the short form the Inbox rows use.
export function ago(ts, now = Date.now()) {
  const s = Math.max(0, Math.round((now - ts) / 1000));
  if (s < 60) return "now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h} h`;
  const dd = Math.round(h / 24);
  return dd === 1 ? "1 day" : `${dd} days`;
}

// "under a minute", "45 min", "1 h 22 min", "4 h", "3 days" (README durations).
export function duration(seconds) {
  if (seconds < 60) return "under a minute";
  const m = Math.round(seconds / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  const rest = m % 60;
  if (h < 24) return rest ? `${h} h ${rest} min` : `${h} h`;
  const dd = Math.round(h / 24);
  return dd === 1 ? "1 day" : `${dd} days`;
}

export function timer(ms) {
  const s = Math.floor(ms / 1000);
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

// How late something ran, in words, for "It will say how late it ran".
export function lateWords(ms) {
  const s = Math.round(ms / 1000);
  if (s < 60) return "a moment late";
  return `${duration(s)} late`;
}

export function clamp(n, lo, hi) {
  return Math.min(hi, Math.max(lo, n));
}

// QR pairing (PLAN A33.3): the laptop's QR is a link ending in `#p=<8-character code>`. The code is in the fragment, so it
// never reaches the server or a log; the app reads it once and takes it out of the address bar.
export function pairCodeFromHash(hash) {
  const m = /^#p=([A-Za-z0-9]{8})$/.exec(String(hash || ""));
  return m ? m[1].toUpperCase() : null;
}

// The manifest the page links, with the code, so that "Add to Home Screen" starts the installed app with it: iOS keeps a
// Home Screen app's storage apart from Safari's, so pairing in Safari would pair the wrong place.
export function manifestHref(code) {
  return code && /^[A-Z0-9]{8}$/.test(code) ? `/manifest.webmanifest?p=${code}` : "/manifest.webmanifest";
}
