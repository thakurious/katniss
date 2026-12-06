// Unit tests for ui/qml/Katniss/ExtModel.js under node:  node scripts/extmodel-test.mjs
import { readFileSync } from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";

const src = readFileSync(new URL("../ui/qml/Katniss/ExtModel.js", import.meta.url), "utf8")
  .replace(/^\.pragma library\s*$/m, "");
const M = {};
vm.runInNewContext(src + "\nthis.M = { glyph, commands, prefixSource, hasSources, rowItem, grouped, mainSections, actionForKey, panelActions, keyName, parseDate, formValues, shiftDay, shiftMonth, monthGrid, filterOptions, optionLabel, tagsOf, addTag, removeTag, tagSuggestions, parseNumber, parseDuration, uniqueOptions, optionIndex, fieldMode, formRows, focusable, isDirty, newStream, applyText, seconds, thinking, answerStatus, allSources, sourceFor, detailActions, viewFrame, shortDay, accessoryOf, accessoryTrigger, accessoryAction, accessoryItems, withAccessoryValue, tiles, emptyText };", M);
const X = M.M;
const plain = (v) => JSON.parse(JSON.stringify(v));
let n = 0;
const test = (name, f) => { f(); n++; };

const demo = {
  id: "demo", name: "Demo", state: "connected", icon: "timer",
  commands: [{ id: "todos", name: "Todos", keywords: ["tasks"], opens_view: "todos" }, { id: "ping", name: "Ping", action: "ping", icon: "bogus" }],
  sources: [{ id: "echo", name: "Echo", prefix: "!", placeholder: "Say something" }, { id: "all", name: "All", global: true }],
  views: [],
};
const gone = { id: "old", name: "Old", state: "not_running", commands: [{ id: "x", name: "X" }], sources: [{ id: "s", prefix: "?" }] };

test("commands: only connected extensions, namespaced ids, known glyphs only", () => {
  const c = plain(X.commands([demo, gone]));
  assert.deepEqual(c.map((x) => x.id), ["ext:demo:todos", "ext:demo:ping"]);
  assert.equal(c[0].opensView, "todos");
  assert.equal(c[0].glyph, "timer");
  assert.equal(c[1].glyph, "doc");
  assert.equal(c[1].subtitle, "Demo");
});

test("prefixSource finds the claiming source, ignoring leading space and gone extensions", () => {
  assert.equal(X.prefixSource([demo, gone], "  ! hello").source, "echo");
  assert.equal(X.prefixSource([demo, gone], "? x"), null);
  assert.equal(X.prefixSource([demo], "hello"), null);
  assert.equal(X.prefixSource([demo], "!").placeholder, "Say something");
});

test("hasSources", () => {
  assert.equal(X.hasSources([demo]), true);
  assert.equal(X.hasSources([gone]), false);
  assert.equal(X.hasSources([]), false);
});

test("grouped puts a header before each new group", () => {
  const rows = plain(X.grouped("demo", [{ id: "a", title: "A", group: "Today" }, { id: "b", title: "B", group: "Today" }, { id: "c", title: "C", group: "Later" }, { id: "d", title: "D" }], "7"));
  assert.deepEqual(rows.map((r) => r.rowId), ["xh:Today", "x:demo:a", "x:demo:b", "xh:Later", "x:demo:c", "x:demo:d"]);
  assert.equal(rows[1].where, "7");
});

test("rowItem: accessory tone and namespaced id", () => {
  const r = plain(X.rowItem("demo", { id: "t1", title: "T", accessory: { text: "Fri", tone: "warn" } }));
  assert.deepEqual([r.rowId, r.accessory, r.tone, r.rowType], ["x:demo:t1", "Fri", "warn", "extrow"]);
});

test("mainSections skips empty answers", () => {
  const s = plain(X.mainSections([{ ext: "demo", source: "all", title: "All", rows: [] }, { ext: "demo", source: "echo", title: "Echo", rows: [{ id: "e", title: "E" }] }]));
  assert.deepEqual(s.map((r) => r.rowId), ["hdr:x:demo:echo", "x:demo:e"]);
});

test("actionForKey: the named key, else the first action for ↵", () => {
  const row = { actions: [{ id: "done", label: "Done", keys: "enter" }, { id: "open", label: "Open", keys: "ctrl+enter" }, { id: "snooze", label: "Snooze" }] };
  assert.equal(X.actionForKey(row, "ctrl+enter").id, "open");
  assert.equal(X.actionForKey(row, "ctrl+delete"), null);
  assert.equal(X.actionForKey({ actions: [{ id: "x", label: "X" }] }, "enter").id, "x");
  assert.equal(X.actionForKey({ actions: [] }, "enter"), null);
});

test("panelActions shows keys the way the footer does", () => {
  const a = plain(X.panelActions({ actions: [{ id: "a", label: "A", keys: "ctrl+delete" }, { id: "b", label: "B" }] }));
  assert.deepEqual(a, [{ id: "a", label: "A", keys: "ctrl del", icon: "", destructive: false }, { id: "b", label: "B", keys: "", icon: "", destructive: false }]);
});

test("Phase 17.B: the action panel learns an action's icon and destructive style", () => {
  const a = plain(X.panelActions({ actions: [{ id: "f", label: "Forget", keys: "ctrl+delete", icon: "trash-2", style: "destructive" }] }));
  assert.deepEqual(a, [{ id: "f", label: "Forget", keys: "ctrl del", icon: "trash-2", destructive: true }]);
});

test("Phase 17.B (D8): the view key pool is named; Ctrl+N and Space no longer name an action", () => {
  assert.equal(X.keyName(0x54, true, false), "ctrl+t");
  assert.equal(X.keyName(0x4c, true, false), "ctrl+l");
  assert.equal(X.keyName(0x52, true, false), "ctrl+r");
  assert.equal(X.keyName(0x4e, true, true), "ctrl+shift+n");
  assert.equal(X.keyName(0x43, true, true), "ctrl+shift+c");
  assert.equal(X.keyName(0x4e, true, false), "", "Ctrl+N always moves down");
  assert.equal(X.keyName(0x20, false, false), "", "Space always types");
  assert.equal(plain(X.panelActions({ actions: [{ id: "t", label: "Timer", keys: "ctrl+t" }] }))[0].keys, "ctrl T");
});

test("keyName", () => {
  assert.equal(X.keyName(0x01000004, false, false), "enter");
  assert.equal(X.keyName(0x01000005, true, false), "ctrl+enter");
  assert.equal(X.keyName(0x01000005, false, true), "shift+enter");
  assert.equal(X.keyName(0x01000007, true, false), "ctrl+delete");
  assert.equal(X.keyName(0x41, true, false), "");
});

// Friday 2026-11-20.
const today = new Date(2026, 10, 20);
test("parseDate", () => {
  assert.equal(X.parseDate("tomorrow", today).iso, "2026-11-21");
  assert.equal(X.parseDate("today", today).iso, "2026-11-20");
  assert.equal(X.parseDate("2026-12-01", today).iso, "2026-12-01");
  assert.equal(X.parseDate("fri", today).iso, "2026-11-27", "the same weekday means next week");
  assert.equal(X.parseDate("monday", today).iso, "2026-11-23");
  assert.equal(X.parseDate("+3d", today).iso, "2026-11-23");
  assert.equal(X.parseDate("2026-02-31", today), null);
  assert.equal(X.parseDate("blah", today), null);
  assert.equal(X.parseDate("", today), null);
  assert.equal(X.parseDate("tomorrow", today).label, "Sat 21 Nov");
});

test("formValues resolves dates and names the first missing field", () => {
  const fields = [{ id: "text", kind: "text", required: true }, { id: "due", kind: "date" }, { id: "project", kind: "choice", value: "p1" }];
  let r = plain(X.formValues(fields, { text: "Send it", due: "tomorrow" }, today));
  assert.deepEqual(r, { values: { text: "Send it", due: "2026-11-21", project: "p1" }, missing: "", why: "" });
  r = plain(X.formValues(fields, { text: "", due: "tomorrow" }, today));
  assert.equal(r.missing, "text");
  assert.equal(r.why, "Fill this in");
  r = plain(X.formValues(fields, { text: "x", due: "nonsense" }, today));
  assert.equal(r.missing, "due");
  assert.match(r.why, /^Not a date/);
});

test("grouped headers count their rows and carry a tone; rows keep their chips", () => {
  const rows = [
    { id: "1", title: "a", group: "Overdue", group_tone: "warn", accessories: [{ text: "Fri", tone: "warn" }, { text: "AD-1" }] },
    { id: "2", title: "b", group: "Overdue" },
    { id: "3", title: "c", group: "Today" },
  ];
  const g = plain(X.grouped("demo", rows, "view"));
  assert.deepEqual(g.filter((r) => r.rowType === "header").map((h) => [h.title, h.count, h.tone]), [["Overdue", 2, "warn"], ["Today", 1, ""]]);
  assert.equal(g[1].accessories.length, 2);
  assert.equal(g[1].accessories[0].tone, "warn");
});

test("number keys and ctrl+z are named for the protocol and shown in Ctrl+K", () => {
  assert.equal(X.keyName(0x31, true, false), "ctrl+1");
  assert.equal(X.keyName(0x39, true, false), "ctrl+9");
  assert.equal(X.keyName(0x31, false, false), "");
  assert.equal(X.keyName(0x5a, true, false), "ctrl+z");
  const a = plain(X.panelActions({ actions: [{ id: "s", label: "Snooze", keys: "ctrl+2" }] }));
  assert.equal(a[0].keys, "ctrl 2");
});

test("dates: next week, end of week, +2w and a named day", () => {
  const today = new Date(2026, 10, 23); // Monday
  assert.equal(X.parseDate("next week", today).iso, "2026-11-30");
  assert.equal(X.parseDate("eow", today).iso, "2026-11-27");
  assert.equal(X.parseDate("+2w", today).iso, "2026-12-07");
  assert.equal(X.parseDate("12 dec", today).iso, "2026-12-12");
  assert.equal(X.parseDate("dec 12", today).iso, "2026-12-12");
  assert.equal(X.parseDate("21 nov", today).iso, "2027-11-21");
  assert.equal(X.parseDate("31 feb", today), null);
  assert.equal(X.parseDate("fri", today).label, "Fri 27 Nov");
});

test("the picker: a six-week Monday-first month with today and the selection marked", () => {
  const g = plain(X.monthGrid("2026-11-23", "2026-11-27", "2026-11-23"));
  assert.equal(g.title, "November 2026");
  assert.equal(g.weeks.length, 6);
  assert.equal(g.weeks[0][0].iso, "2026-10-26");
  assert.equal(g.weeks[0][0].other, true);
  const cells = g.weeks.flat();
  assert.equal(cells.filter((c) => c.selected).map((c) => c.iso).join(), "2026-11-27");
  assert.equal(cells.filter((c) => c.today).map((c) => c.day).join(), "23");
  assert.equal(cells.filter((c) => !c.other).length, 30);
});

test("the picker moves by days and months without leaving the calendar", () => {
  assert.equal(X.shiftDay("2026-11-30", 1), "2026-12-01");
  assert.equal(X.shiftDay("2026-01-01", -1), "2025-12-31");
  assert.equal(X.shiftMonth("2026-01-31", 1), "2026-02-28");
  assert.equal(X.shiftMonth("2026-12-15", 1), "2027-01-15");
  assert.equal(X.shiftMonth("2026-03-31", -1), "2026-02-28");
  assert.equal(X.shiftDay("junk", 3), "junk");
});

test("a searchable choice filters by label or id, shows the current first, and names its value", () => {
  const opts = [{ id: "", label: "No project" }, { id: "1", label: "ledger" }, { id: "2", label: "acme-platform" }, { id: "3", label: "acme-desk" }];
  assert.deepEqual(plain(X.filterOptions(opts, "acme")).map((o) => o.id), ["2", "3"]);
  assert.deepEqual(plain(X.filterOptions(opts, "", "3")).map((o) => o.id)[0], "3");
  assert.equal(X.filterOptions(opts, "zzz").length, 0);
  assert.equal(X.filterOptions(opts, "", undefined, 2).length, 2);
  assert.equal(X.optionLabel(opts, "2"), "acme-platform");
  assert.equal(X.optionLabel(opts, "9"), "9");
});

test("tags: values are trimmed names once each, required needs one", () => {
  const f = { id: "who", kind: "tags", value: ["Sasha", " sasha ", "Mara", ""] };
  assert.deepEqual(plain(X.tagsOf(f, {})), ["Sasha", "Mara"]);
  assert.deepEqual(plain(X.tagsOf(f, { who: ["Ronan"] })), ["Ronan"]);
  assert.deepEqual(plain(X.tagsOf({ id: "who", kind: "tags" }, {})), []);
  const r = plain(X.formValues([f, { id: "t", kind: "text", value: "x" }], { who: ["A", "a", "B"] }, new Date()));
  assert.deepEqual(r.values.who, ["A", "B"]);
  assert.equal(r.missing, "");
  assert.equal(plain(X.formValues([{ id: "who", kind: "tags", required: true }], {}, new Date())).missing, "who");
  assert.deepEqual(plain(X.addTag(["A"], " b ")), ["A", "b"]);
  assert.deepEqual(plain(X.addTag(["A"], "a")), ["A"]);
  assert.deepEqual(plain(X.addTag(["A"], "  ")), ["A"]);
  assert.deepEqual(plain(X.removeTag(["A", "B"], "a")), ["B"]);
});

test("tags: suggestions rank prefix, word start, inside; offer Add for a new name; skip chosen names", () => {
  const saved = ["Sasha Kane", "Mara", "Ronan", "Owen Sanders", "Rosasha"];
  const names = (typed, sel = []) => plain(X.tagSuggestions(saved, typed, sel, 6)).map((s) => s.name);
  assert.deepEqual(names(""), saved, "an empty box lists the saved names in the extension's order");
  assert.deepEqual(names("sasha"), ["Sasha Kane", "Rosasha", "sasha"], "prefix, then inside, then Add");
  assert.deepEqual(names("kane"), ["Sasha Kane", "kane"]);
  assert.deepEqual(names("ma"), ["Mara", "ma"]);
  assert.deepEqual(names("Mara"), ["Mara"], "an exact saved name offers no Add");
  assert.deepEqual(names("", ["mara", "Ronan"]), ["Sasha Kane", "Owen Sanders", "Rosasha"]);
  assert.deepEqual(names("Mara", ["Mara"]), [], "already chosen: nothing to add twice");
  const n = plain(X.tagSuggestions(saved, "Zed", [], 6));
  assert.deepEqual(n, [{ name: "Zed", label: "Add \u201cZed\u201d", isNew: true }]);
  assert.equal(plain(X.tagSuggestions(saved, "", [], 2)).length, 2);
  assert.deepEqual(plain(X.tagSuggestions([{ id: "1", label: "Sasha" }], "sa", [], 6)).map((s) => s.name), ["Sasha", "sa"]);
});

test("17.E: number fields take plain decimals", () => {
  assert.equal(X.parseNumber("3"), 3);
  assert.equal(X.parseNumber(" 2.5 "), 2.5);
  assert.equal(X.parseNumber("1,5"), 1.5);
  assert.equal(X.parseNumber("-4"), -4);
  assert.equal(X.parseNumber(7), 7);
  assert.equal(X.parseNumber("3 points"), null);
  assert.equal(X.parseNumber(""), null);
  assert.equal(X.parseNumber("abc"), null);
});

test("17.E: durations: what is understood, what is submitted", () => {
  const d = (t) => { const r = X.parseDuration(t); return r ? [r.minutes, r.text, r.label] : null; };
  assert.deepEqual(d("1h 30m"), [90, "1h 30m", "1 h 30 min"]);
  assert.deepEqual(d("1h30m"), [90, "1h 30m", "1 h 30 min"]);
  assert.deepEqual(d("1h30"), [90, "1h 30m", "1 h 30 min"]);
  assert.deepEqual(d("45m"), [45, "45m", "45 min"]);
  assert.deepEqual(d("45 min"), [45, "45m", "45 min"]);
  assert.deepEqual(d("1.5h"), [90, "1h 30m", "1 h 30 min"]);
  assert.deepEqual(d("2 hours"), [120, "2h", "2 h"]);
  assert.deepEqual(d("16h"), [960, "16h", "16 h"]);
  assert.deepEqual(d("90 MIN"), [90, "1h 30m", "1 h 30 min"]);
  for (const bad of ["", "90", "soon", "1h banana", "0m", "3d"]) assert.equal(X.parseDuration(bad), null, bad);
});

test("17.E: formValues reads numbers, durations and toggles, and says why a field can't be sent", () => {
  const fields = [{ id: "points", kind: "number" }, { id: "est", kind: "duration" }, { id: "notify", kind: "toggle", value: true }, { id: "done", kind: "checkbox" }];
  let r = plain(X.formValues(fields, { points: "3", est: "1.5h" }, today));
  assert.deepEqual(r, { values: { points: 3, est: "1h 30m", notify: true, done: false }, missing: "", why: "" });
  r = plain(X.formValues(fields, { points: "", est: "", notify: false, done: true }, today));
  assert.deepEqual(r.values, { points: "", est: "", notify: false, done: true });
  r = plain(X.formValues(fields, { points: "three" }, today));
  assert.deepEqual([r.missing, r.why], ["points", "Not a number"]);
  r = plain(X.formValues(fields, { est: "a while" }, today));
  assert.equal(r.missing, "est");
  assert.match(r.why, /^Not a duration/);
  r = plain(X.formValues([{ id: "n", kind: "number", required: true }], {}, today));
  assert.deepEqual([r.missing, r.why], ["n", "Fill this in"]);
});

test("17.E: options are unique by label and the value is found by id or label", () => {
  const opts = [{ id: "1", label: "To Do" }, { id: "3", label: "In Progress" }, { id: "31", label: "in progress " }, "Done", { id: 7, label: "QA" }];
  const u = plain(X.uniqueOptions(opts));
  assert.deepEqual(u, [{ id: "1", label: "To Do" }, { id: "3", label: "In Progress" }, { id: "Done", label: "Done" }, { id: "7", label: "QA" }]);
  assert.equal(X.optionIndex(u, "3"), 1);
  assert.equal(X.optionIndex(u, 7), 3, "a number value names a string id");
  assert.equal(X.optionIndex(u, "in progress"), 1, "a value given as the label still selects");
  assert.equal(X.optionIndex(u, "Nope"), -1);
  assert.equal(X.optionIndex(u, undefined), -1);
  assert.equal(X.optionIndex(u, null), -1);
});

test("17.E: a choice of up to five options is segmented, more is a dropdown; v5 kinds are understood", () => {
  const five = ["a", "b", "c", "d", "e"].map((x) => ({ id: x, label: x.toUpperCase() }));
  assert.equal(X.fieldMode({ kind: "choice", options: five }), "segmented");
  assert.equal(X.fieldMode({ kind: "choice", options: five.concat([{ id: "f", label: "F" }]) }), "dropdown");
  assert.equal(X.fieldMode({ kind: "choice", options: five.concat([{ id: "a2", label: "A" }]) }), "segmented", "a repeated label doesn't count");
  assert.equal(X.fieldMode({ kind: "dropdown", options: five }), "dropdown");
  assert.equal(X.fieldMode({ kind: "segmented", options: five }), "segmented");
  assert.equal(X.fieldMode({ kind: "email" }), "tags");
  assert.equal(X.fieldMode({}), "text");
  assert.equal(X.fieldMode({ kind: "wobble" }), "text");
  for (const k of ["multiline", "date", "number", "duration", "tags", "toggle", "checkbox"]) assert.equal(X.fieldMode({ kind: k }), k);
});

test("17.E: number and duration fields next to each other share a row, three at most", () => {
  const f = (k) => ({ kind: k });
  assert.deepEqual(plain(X.formRows([f("text"), f("choice"), f("number"), f("duration"), f("duration"), f("date")])), [[0], [1], [2, 3, 4], [5]]);
  assert.deepEqual(plain(X.formRows([f("number"), f("number"), f("number"), f("number"), f("text"), f("duration")])), [[0, 1, 2], [3], [4], [5]]);
  assert.deepEqual(plain(X.formRows([])), []);
});

test("17.G: readonly and disabled fields keep their value and take no keys", () => {
  const fields = [{ id: "from", kind: "readonly", value: "Mara" }, { id: "to", kind: "text", disabled: true, value: "Ronan" }, { id: "note", kind: "text" }];
  assert.equal(X.fieldMode(fields[0]), "readonly");
  assert.deepEqual(plain(X.formValues(fields, { from: "hacked", note: "hi" }, new Date(2026, 10, 25)).values), { from: "Mara", to: "Ronan", note: "hi" });
  assert.deepEqual(fields.map(X.focusable), [false, false, true]);
});

test("17.G: a form is dirty only when a value changed", () => {
  const fields = [{ id: "a", kind: "text", value: "x" }, { id: "t", kind: "tags", value: ["m"] }, { id: "n", kind: "number", value: 3 }];
  assert.equal(X.isDirty(fields, {}), false);
  assert.equal(X.isDirty(fields, { a: "x", n: "3", t: ["m"] }), false);
  assert.equal(X.isDirty(fields, { a: "y" }), true);
  assert.equal(X.isDirty(fields, { t: ["m", "k"] }), true);
  assert.equal(X.isDirty([{ id: "r", kind: "readonly", value: "x" }], { r: "y" }), false);
});

test("17.G: a stream takes text, parts and finish; blocks stay until new ones come", () => {
  let st = X.newStream({ initial: "" });
  assert.equal(X.thinking(st).phase, "none");
  st = X.applyText(st, { status: "Searching your history…" });
  assert.deepEqual(plain(X.thinking(st)), { phase: "active", text: "Searching your history…" });
  assert.equal(X.answerStatus(st), "Searching your history…");
  st = X.applyText(st, { status: "Reading 12 notes", delta: "You use", blocks: [{ type: "paragraph", html: "You use" }] });
  assert.equal(X.thinking(st).phase, "done", "text arrived: the line collapses");
  st = X.applyText(st, { delta: " Stripe" });
  assert.equal(st.blocks, null, "a text change without blocks is parsed by the panel");
  st = X.applyText(st, { sources: [{ n: 1, title: "A" }, { n: 2, title: "B" }], suggestions: ["a", "b", "c", "d"] });
  assert.equal(st.text, "You use Stripe");
  assert.equal(st.suggestions.length, 3);
  assert.equal(st.streaming, true);
  st = X.applyText(st, { status: "Read 12 notes", finish: { elapsed_ms: 2100, model: "sonnet" } });
  assert.equal(st.streaming, false);
  assert.deepEqual(plain(X.thinking(st)), { phase: "done", text: "Read 12 notes in 2.1 s" });
  assert.equal(X.answerStatus(st), "Answered in 2.1 s · 2 sources · sonnet");
  const err = X.applyText(X.newStream({}), { error: "Claude is busy" });
  assert.equal(err.streaming, false);
  assert.equal(err.error, "Claude is busy");
  assert.equal(X.seconds(42000), "42 s");
  assert.equal(X.seconds(65000), "1 min 5 s");
});

test("17.G: sources from the stream and from blocks; Ctrl+n finds source n; Ctrl+K lists the unclaimed ones", () => {
  const all = plain(X.allSources([{ n: 1, title: "A" }], [{ type: "paragraph" }, { type: "sources", items: [{ n: 4, title: "D" }] }]));
  assert.deepEqual(all.map((s) => s.n), [1, 4]);
  assert.equal(X.sourceFor(all, 4).title, "D");
  assert.equal(X.sourceFor(all, 2), null);
  const acts = plain(X.detailActions([{ id: "ask", label: "Follow up", keys: "enter" }, { id: "snooze", label: "Snooze", keys: "ctrl+4" }], all));
  assert.deepEqual(acts.map((a) => a.id + "/" + a.keys), ["ask/↵", "snooze/ctrl 4", "source:1/ctrl 1"]);
});

test("ext-ui-4: an accessory's trigger, its Ctrl+K entry and its menu", () => {
  const today = new Date(2026, 10, 26);
  const dd = { kind: "dropdown", id: "group", label: "Group", options: [{ id: "apps", label: "Apps" }, { id: "procs", label: "Processes" }], value: "procs" };
  assert.deepEqual(plain(X.accessoryTrigger(dd, today)), { icon: "", text: "Processes", chevron: true, placeholder: false });
  assert.deepEqual(plain(X.accessoryAction(dd)), { id: "accessory:group", label: "Group…", keys: "", icon: "filter", destructive: false, group: "accessory" });
  assert.deepEqual(plain(X.accessoryItems(dd, "")).map((i) => i.label + (i.checked ? "✓" : "")), ["Apps", "Processes✓"]);
  const date = { kind: "date", id: "day", label: "Pick a day", value: null };
  assert.deepEqual(plain(X.accessoryTrigger(date, today)), { icon: "calendar", text: "Pick a day", chevron: true, placeholder: true });
  assert.equal(X.accessoryAction(date).label, "Pick a day…");
  assert.equal(X.accessoryAction({ kind: "date", id: "d", label: "Pick a day…" }).label, "Pick a day…", "no doubled ellipsis");
  assert.equal(X.accessoryTrigger(X.withAccessoryValue(date, "2026-11-20"), today).text, "Fri 20 Nov");
  assert.equal(X.shortDay("2025-12-31", today), "Wed 31 Dec 2025");
  assert.equal(date.value, null, "withAccessoryValue copies");
  const st = { kind: "status", text: "Indexing 42 %", icon: "refresh-cw" };
  assert.equal(X.accessoryAction(st), null, "a status word is not an action");
  assert.equal(X.accessoryTrigger(st, today).chevron, false);
  assert.equal(X.accessoryOf({ kind: "dropdown", id: "x", options: [] }), null);
  assert.equal(X.accessoryOf(null), null);
  const many = { kind: "dropdown", id: "p", options: "abcdefghij".split("").map((c) => ({ id: c, label: "Option " + c })), value: "a" };
  assert.deepEqual(plain(X.accessoryItems(many, "option c")).map((i) => i.id), ["c"], "more than eight options filter");
  assert.equal(X.accessoryItems(dd, "zzz").length, 2, "eight or fewer never filter");
});

test("ext-ui-4: Ctrl+↑/↓ are view keys; a pushed frame keeps the accessory, loading and status", () => {
  assert.equal(X.keyName(0x01000013, true, false), "ctrl+up");
  assert.equal(X.keyName(0x01000015, true, false), "ctrl+down");
  assert.equal(X.keyName(0x01000015, false, false), "");
  assert.equal(X.panelActions({ actions: [{ id: "u", label: "Up", keys: "ctrl+up" }] })[0].keys, "ctrl ↑");
  const f = plain(X.viewFrame({ ext: "demo", accessory: { kind: "status", text: "x" }, loading: true, stateStatus: "Busy" }));
  assert.deepEqual([f.accessory.text, f.loading, f.stateStatus], ["x", true, "Busy"]);
  assert.equal(plain(X.viewFrame({ ext: "demo" })).stateStatus, null);
});

test("round 2: ext_view_state.empty replaces the declared empty text until null; frames keep it", () => {
  const decl = { empty: { title: "Nothing logged", subtitle: "Work you log shows here", by_chip: { all: { title: "Nothing ever" } } } };
  assert.deepEqual(plain(X.emptyText(decl, "today", null)), { title: "Nothing logged", subtitle: "Work you log shows here", icon: "" });
  assert.deepEqual(plain(X.emptyText(decl, "all", null)), { title: "Nothing ever", subtitle: "", icon: "" });
  assert.deepEqual(plain(X.emptyText(decl, "", { title: "Nothing logged on Tue 24 Nov", icon: "calendar" })),
    { title: "Nothing logged on Tue 24 Nov", subtitle: "", icon: "calendar" });
  assert.equal(X.emptyText({}, "", null).title, "Nothing here");
  assert.equal(plain(X.viewFrame({ ext: "demo", stateEmpty: { title: "x" } })).stateEmpty.title, "x");
  assert.equal(plain(X.viewFrame({ ext: "demo" })).stateEmpty, null);
});

test("ext-ui-4: grid tiles are rows without section headers", () => {
  const t = plain(X.tiles("demo", [{ id: "a", title: "A", group: "G", image: "/x.png" }, { id: "b", title: "B", group: "G" }], 3));
  assert.deepEqual(t.map((r) => r.rowId), ["x:demo:a", "x:demo:b"]);
  assert.equal(t[0].raw.image, "/x.png");
});

console.log(`extmodel: ${n} tests passed`);
