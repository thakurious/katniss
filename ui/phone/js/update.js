// Keeps the app that is running the app that is installed on the laptop. A Home Screen app can stay in memory for days and iOS never
// reloads its scripts by itself, so a change made on the laptop would not show until the person swiped the app away (found on the
// phone, 2026-12-01). `/version.json` (written when the web app is copied into place) names the build; when the app comes back
// to the front and the name is different it reloads itself, unless the person is in the middle of something.
export function createUpdater({ fetchFn = (...a) => globalThis.fetch(...a), reload = () => globalThis.location.reload(), canReload = () => true, enabled = true } = {}) {
  let running = null;
  async function read() {
    if (!enabled) return null; // a browser tab is reloaded by the person; only the installed app needs this
    try {
      const r = await fetchFn("/version.json", { cache: "no-store" });
      if (!r || !r.ok) return null;
      const j = await r.json();
      return j && typeof j.v === "string" && /^[a-f0-9]{6,64}$/.test(j.v) ? j.v : null;
    } catch {
      return null;
    }
  }
  return {
    get version() {
      return running;
    },
    async start() {
      running = await read();
      return running;
    },
    // true when it reloaded
    async check() {
      const now = await read();
      if (!running) {
        running = now;
        return false;
      }
      if (now && now !== running && canReload()) {
        reload();
        return true;
      }
      return false;
    },
  };
}
