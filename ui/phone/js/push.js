// Push permission and subscription (PLAN A33.7). iOS grants notifications only to a web app added to the Home
// Screen, and only from a tap, so `enable()` is called from a button and nowhere else. The subscription goes to the
// laptop (POST /v1/push); what arrives is one short line and an id, and the content is fetched after opening.

export function urlBase64ToUint8Array(b64) {
  const pad = "=".repeat((4 - (b64.length % 4)) % 4);
  const raw = atob((b64 + pad).replace(/-/g, "+").replace(/_/g, "/"));
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

// "unsupported" | "needs_install" | "default" | "granted" | "denied"
export function pushState(env) {
  if (!env.Notification || !env.hasPushManager) return env.standalone === false && env.isIOS ? "needs_install" : "unsupported";
  if (env.isIOS && !env.standalone) return "needs_install";
  return env.Notification.permission === "default" ? "default" : env.Notification.permission;
}

export const PUSH_WORDS = {
  unsupported: "This browser can't receive notifications.",
  needs_install: "Add Katniss to your Home Screen first. iOS only allows notifications for an installed web app.",
  default: "Notifications are off.",
  granted: "Notifications are on.",
  denied: "Notifications are blocked. Turn them on for Katniss in iOS Settings.",
};

// Must be called inside a tap. Returns {ok, state, words}.
export async function enablePush({ env, api, vapidKey }) {
  const state = pushState(env);
  if (state === "unsupported" || state === "needs_install" || state === "denied") return { ok: false, state, words: PUSH_WORDS[state] };
  let permission = env.Notification.permission;
  if (permission === "default") permission = await env.Notification.requestPermission();
  if (permission !== "granted") return { ok: false, state: permission, words: PUSH_WORDS[permission] || PUSH_WORDS.denied };
  try {
    const reg = await env.registration();
    let sub = await reg.pushManager.getSubscription();
    if (!sub) sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: urlBase64ToUint8Array(vapidKey) });
    const json = typeof sub.toJSON === "function" ? sub.toJSON() : sub;
    const reply = await api.subscribePush(json);
    if (reply && reply.ok === false) return { ok: false, state: "granted", words: (reply.error && reply.error.message) || "The laptop didn't take the subscription. Try again." };
    return { ok: true, state: "granted", words: PUSH_WORDS.granted };
  } catch {
    return { ok: false, state: "granted", words: "Notifications are allowed, but I couldn't register with your laptop. Try again." };
  }
}

export async function disablePush({ env, api }) {
  try {
    const reg = await env.registration();
    const sub = await reg.pushManager.getSubscription();
    if (sub) await sub.unsubscribe();
  } catch {}
  try {
    await api.unsubscribePush();
  } catch {}
}
