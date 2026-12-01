// The typed request, and what happens to it when the laptop can't be reached (PLAN A33.9): the draft is kept in
// memory (never stored), nothing is queued silently, and "Send when it's back" is a switch the person turns on and
// is told about afterwards ("it ran 12 min late"). One draft at a time.
import { lateWords } from "./util.js";

export function createComposer({ send, reachable, now = () => Date.now() }) {
  const c = {
    draft: "",
    since: 0,
    sendWhenBack: false,
    sending: false,
  };
  const listeners = new Set();
  const emit = () => listeners.forEach((f) => f());

  return {
    get state() {
      return c;
    },
    subscribe(f) {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    setDraft(text) {
      if (text && !c.draft) c.since = now();
      c.draft = text;
      emit();
    },
    setSendWhenBack(on) {
      c.sendWhenBack = !!on;
      emit();
    },
    clear() {
      c.draft = "";
      c.sendWhenBack = false;
      emit();
    },
    // Returns {sent: true} or {sent: false, reason, words}. Refuses while the laptop can't be reached.
    async submit(text = c.draft) {
      const t = (text || "").trim();
      if (!t) return { sent: false, reason: "empty", words: "" };
      if (!reachable()) {
        c.draft = t;
        emit();
        return { sent: false, reason: "away", words: "Nothing is sent until your laptop is back." };
      }
      c.sending = true;
      emit();
      try {
        await send(t);
        c.draft = "";
        c.sendWhenBack = false;
        return { sent: true };
      } finally {
        c.sending = false;
        emit();
      }
    },
    // The laptop is back. Sends the kept draft only if the person asked; says how late it ran.
    async onBack() {
      if (!c.draft || !c.sendWhenBack) return { sent: false };
      const late = now() - c.since;
      const text = c.draft;
      const r = await this.submit(text);
      return r.sent ? { sent: true, text, late, words: `Sent ${lateWords(late)}.` } : r;
    },
  };
}
