// What the app keeps on the phone: the device token, who it is, and a few settings. Never message text, drafts,
// answers or anything else she said (privacy: PLAN A33.10). IndexedDB, as A33.3 says; if it is unavailable (a private
// window, blocked site data, a preview) the app still works for this launch from memory. Every call is wrapped.

const DB = "katniss-phone";
const TABLE = "kv";

// The only keys that may be written. Anything else is refused, so a message can't end up here by accident.
export const KEYS = ["token", "device", "settings", "lastSeen"];

export function memoryBackend() {
  const m = new Map();
  return {
    kind: "memory",
    async get(k) {
      return m.has(k) ? m.get(k) : undefined;
    },
    async set(k, v) {
      m.set(k, v);
    },
    async del(k) {
      m.delete(k);
    },
    async keys() {
      return [...m.keys()];
    },
  };
}

function openDb(idb) {
  return new Promise((resolve, reject) => {
    const req = idb.open(DB, 1);
    req.onupgradeneeded = () => req.result.createObjectStore(TABLE);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
    req.onblocked = () => reject(new Error("blocked"));
  });
}

export function idbBackend(idb = globalThis.indexedDB) {
  const fallback = memoryBackend();
  let dbp = null;
  let broken = !idb;
  const db = () => {
    if (!dbp) dbp = openDb(idb).catch((e) => {
      broken = true;
      throw e;
    });
    return dbp;
  };
  const run = async (mode, fn, fb) => {
    if (broken) return fb();
    try {
      const d = await db();
      return await new Promise((resolve, reject) => {
        const tx = d.transaction(TABLE, mode);
        const out = fn(tx.objectStore(TABLE));
        tx.oncomplete = () => resolve(out && "result" in out ? out.result : undefined);
        tx.onerror = () => reject(tx.error);
        tx.onabort = () => reject(tx.error);
      });
    } catch {
      broken = true;
      return fb();
    }
  };
  return {
    get kind() {
      return broken ? "memory" : "indexeddb";
    },
    get: (k) => run("readonly", (s) => s.get(k), () => fallback.get(k)),
    set: (k, v) => run("readwrite", (s) => s.put(v, k), () => fallback.set(k, v)),
    del: (k) => run("readwrite", (s) => s.delete(k), () => fallback.del(k)),
    keys: () => run("readonly", (s) => s.getAllKeys(), () => fallback.keys()),
  };
}

export function createStore(backend = idbBackend()) {
  const guard = (k) => {
    if (!KEYS.includes(k)) throw new Error(`store: "${k}" is not something the app keeps`);
  };
  return {
    backend,
    async get(k) {
      guard(k);
      try {
        return await backend.get(k);
      } catch {
        return undefined;
      }
    },
    async set(k, v) {
      guard(k);
      try {
        await backend.set(k, v);
      } catch {}
    },
    async del(k) {
      guard(k);
      try {
        await backend.del(k);
      } catch {}
    },
    async clearAll() {
      for (const k of KEYS) await this.del(k);
    },
  };
}
