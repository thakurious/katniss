// What the phone's verdict table (GET /v1/hello) says about an op, and what the app does with it (PLAN A33.4).
// The daemon decides; the app only draws. Where the app can be stricter without harm it is: the stricter of what the
// preview says, what the table says and what is known to be irreversible wins, never the looser one.

export const VERDICTS = ["allow", "tap", "slide", "laptop"];
const RANK = { allow: 0, tap: 1, slide: 2, laptop: 3 };

// A33.4's `slide` list: nothing here can be taken back and D64 still asks about it. Used only to tighten a `tap`.
export const IRREVERSIBLE = /^(t3_pr_merge|jira_delete_[a-z_]+|jira_release_version|t3_project_remove|t3_connect|slack_[a-z_]*delete[a-z_]*)$/;

export const stricter = (a, b) => (RANK[a] >= RANK[b] ? a : b);
const valid = (v) => (VERDICTS.includes(v) ? v : "laptop"); // default-deny

// The table: hello.verdicts = [{verdict, title, items: [words], ops: [op names]}], the daemon's own wording.
export function listedVerdict(hello, op) {
  for (const g of (hello && hello.verdicts) || []) if ((g.ops || []).includes(op)) return valid(g.verdict);
  return null;
}

// An op the table doesn't list is `laptop` (default-deny), as the daemon treats it.
export const opVerdict = (hello, op) => listedVerdict(hello, op) || "laptop";

export function groupsForDisplay(hello) {
  const groups = ((hello && hello.verdicts) || []).map((g) => ({ ...g, verdict: valid(g.verdict) }));
  return VERDICTS.map((v) => groups.filter((g) => g.verdict === v)).flat();
}

// How a waiting preview is confirmed on this phone: "tap" | "slide" | "laptop".
export function confirmMode(preview, hello) {
  let mode = valid(preview.verdict || "tap");
  if (preview.op) {
    // A preview the daemon itself sent is, by definition, allowed here: only a table row that is stricter counts.
    const listed = listedVerdict(hello, preview.op);
    if (listed && listed !== "allow") mode = stricter(mode, listed);
    if (IRREVERSIBLE.test(preview.op)) mode = stricter(mode, "slide");
  }
  return mode === "allow" ? "tap" : mode;
}

// Whether a control for `op` should be drawn greyed (the person is told why when they press it).
export const greyed = (hello, op) => opVerdict(hello, op) === "laptop";

export const NEEDS_LAPTOP = "That needs your laptop.";

// An op's failure, as the words the person reads. The daemon's own `message` wins; these cover the gaps (V8).
export function refusal(error) {
  const e = error || {};
  if (e.code === "forbidden" && e.reason === "needs_laptop") {
    return { kind: "laptop", title: e.message || NEEDS_LAPTOP, detail: e.detail || "Nothing ran. Hands-on work stays at the laptop." };
  }
  if (e.code === "forbidden" && e.reason === "paused") {
    return { kind: "paused", title: e.message || "The phone is paused.", detail: "Resume it at the laptop." };
  }
  if (e.code === "not_ready" && e.reason === "asleep") {
    return { kind: "asleep", title: e.message || "Your laptop is asleep.", detail: "Nothing was sent." };
  }
  if (e.code === "busy") return { kind: "busy", title: e.message || "She's busy with something else. Try again in a moment.", detail: "" };
  if (e.code === "not_found") return { kind: "gone", title: e.message || "That's already been dealt with.", detail: "" };
  return { kind: "error", title: e.message || "That didn't work. Try again.", detail: "" };
}

// The five words a control may say about itself; the mock and the app agree on them.
export const MODE_LABEL = { allow: "Runs when you ask", tap: "Waits for your tap on Yes", slide: "Waits for your slide", laptop: "Only at your laptop" };
