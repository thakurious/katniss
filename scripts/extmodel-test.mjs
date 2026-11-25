// Unit tests for ui/qml/Trowel/ExtModel.js under node:  node scripts/extmodel-test.mjs
import { readFileSync } from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";

const src = readFileSync(new URL("../ui/qml/Trowel/ExtModel.js", import.meta.url), "utf8")
  .replace(/^\.pragma library\s*$/m, "");
const M = {};
vm.runInNewContext(src + "\nthis.M = { glyph, commands, prefixSource, hasSources, rowItem, grouped, mainSections, actionForKey, panelActions, keyName, parseDate, formValues, shiftDay, shiftMonth, monthGrid, filterOptions, optionLabel, tagsOf, addTag, removeTag, tagSuggestions };", M);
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
  assert.deepEqual(r, { values: { text: "Send it", due: "2026-11-21", project: "p1" }, missing: "" });
  r = plain(X.formValues(fields, { text: "", due: "tomorrow" }, today));
  assert.equal(r.missing, "text");
  r = plain(X.formValues(fields, { text: "x", due: "nonsense" }, today));
  assert.equal(r.missing, "due");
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
  assert.deepEqual(plain(X.filterOptions(opts, "mad")).map((o) => o.id), ["2", "3"]);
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
  assert.deepEqual(names("khan"), ["Sasha Kane", "khan"]);
  assert.deepEqual(names("me"), ["Mara", "me"]);
  assert.deepEqual(names("Mara"), ["Mara"], "an exact saved name offers no Add");
  assert.deepEqual(names("", ["mara", "Ronan"]), ["Sasha Kane", "Owen Sanders", "Rosasha"]);
  assert.deepEqual(names("Mara", ["Mara"]), [], "already chosen: nothing to add twice");
  const n = plain(X.tagSuggestions(saved, "Zed", [], 6));
  assert.deepEqual(n, [{ name: "Zed", label: "Add \u201cZed\u201d", isNew: true }]);
  assert.equal(plain(X.tagSuggestions(saved, "", [], 2)).length, 2);
  assert.deepEqual(plain(X.tagSuggestions([{ id: "1", label: "Sasha" }], "sa", [], 6)).map((s) => s.name), ["Sasha", "sa"]);
});

console.log(`extmodel: ${n} tests passed`);
