// Unit tests for ui/qml/Trowel/ExtModel.js under node:  node scripts/extmodel-test.mjs
import { readFileSync } from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";

const src = readFileSync(new URL("../ui/qml/Trowel/ExtModel.js", import.meta.url), "utf8")
  .replace(/^\.pragma library\s*$/m, "");
const M = {};
vm.runInNewContext(src + "\nthis.M = { glyph, commands, prefixSource, hasSources, rowItem, grouped, mainSections, actionForKey, panelActions, keyName, parseDate, formValues };", M);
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
  assert.deepEqual(a, [{ id: "a", label: "A", keys: "ctrl del" }, { id: "b", label: "B", keys: "" }]);
});

test("keyName", () => {
  assert.equal(X.keyName(0x01000004, false, false), "enter");
  assert.equal(X.keyName(0x01000005, true, false), "ctrl+enter");
  assert.equal(X.keyName(0x01000005, false, true), "shift+enter");
  assert.equal(X.keyName(0x01000007, true, false), "ctrl+delete");
  assert.equal(X.keyName(0x20, false, false), "space");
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

console.log(`extmodel: ${n} tests passed`);
