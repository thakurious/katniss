// Unit tests for ui/qml/Katniss/Keys.js (the key map as data, a QML `.pragma library` file) under node:
//   node scripts/keys-test.mjs
import { readFileSync } from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";

const src = readFileSync(new URL("../ui/qml/Katniss/Keys.js", import.meta.url), "utf8").replace(/^\.pragma library\s*$/m, "");
const M = {};
vm.runInNewContext(src + "\nthis.M = { GLOBAL, POOL, READING, ANYWHERE, nameOf, meaningOf, labelName, bindable };", M);
const K = M.M;
let n = 0;
const test = (name, fn) => { fn(); n++; };
const CTRL = 0x04000000, SHIFT = 0x02000000;

test("key events are named as the design system's key map writes them", () => {
  assert.equal(K.nameOf(0x01000015, 0), "down");
  assert.equal(K.nameOf(0x4e, CTRL), "ctrl+n");
  assert.equal(K.nameOf(0x43, CTRL | SHIFT), "ctrl+shift+c");
  assert.equal(K.nameOf(0x01000002, SHIFT), "shift+tab");
  assert.equal(K.nameOf(0x01000002, 0), "shift+tab", "Backtab is Shift+Tab with or without the modifier");
  assert.equal(K.nameOf(0x01000004, SHIFT), "shift+enter");
  assert.equal(K.nameOf(0x01000005, CTRL), "ctrl+enter", "the keypad's Enter is ↵ too");
  assert.equal(K.nameOf(0x2c, CTRL), "ctrl+,");
  assert.equal(K.nameOf(0x37, CTRL), "ctrl+7");
  assert.equal(K.nameOf(0x01000007, CTRL), "ctrl+delete");
  assert.equal(K.nameOf(0x01000014, CTRL), "ctrl+right");
  assert.equal(K.nameOf(0x01000021, CTRL), "", "a bare modifier has no name");
});

test("every global key has its meaning; pool keys are the view's; nothing else means anything", () => {
  const want = { "up": "prev", "ctrl+p": "prev", "down": "next", "ctrl+n": "next", "pageup": "page-prev", "pagedown": "page-next",
    "home": "first", "end": "last", "enter": "primary", "ctrl+enter": "secondary", "shift+enter": "tertiary", "ctrl+k": "actions",
    "ctrl+5": "numbered", "tab": "scope-next", "shift+tab": "scope-prev", "ctrl+e": "edit", "ctrl+c": "copy",
    "ctrl+shift+c": "copy-link", "ctrl+delete": "remove", "ctrl+z": "undo", "ctrl+y": "quick-look", "ctrl+,": "settings",
    "right": "detail", "ctrl+right": "detail", "escape": "back", "backspace": "pop", "ctrl+w": "close" };
  for (const [k, m] of Object.entries(want)) assert.equal(K.meaningOf(k), m, k);
  for (const k of ["ctrl+shift+n", "ctrl+d", "ctrl+t", "ctrl+l", "ctrl+r", "ctrl+s", "ctrl+shift+p", "ctrl+g", "ctrl+up", "ctrl+down"])
    assert.equal(K.meaningOf(k), "view", k);
  for (const k of ["space", "ctrl+o", "ctrl+q", "a", "left", "ctrl+shift+up"]) assert.equal(K.meaningOf(k), "", k);
});

test("action labels map to key names; only global keys used for their meaning and pool keys are bindable", () => {
  assert.equal(K.labelName("ctrl shift N"), "ctrl+shift+n");
  assert.equal(K.labelName("ctrl ↵"), "ctrl+enter");
  assert.equal(K.labelName("ctrl del"), "ctrl+delete");
  assert.equal(K.labelName("ctrl ↑"), "ctrl+up");
  assert.equal(K.labelName("↵"), "enter");
  assert.equal(K.labelName(""), "");
  for (const k of ["enter", "ctrl+3", "ctrl+e", "ctrl+shift+c", "ctrl+delete", "ctrl+z", "ctrl+g", "ctrl+up"]) assert.ok(K.bindable(k), k);
  for (const k of ["ctrl+k", "ctrl+w", "tab", "escape", "ctrl+o", "ctrl+q", "space", "ctrl+n"]) assert.ok(!K.bindable(k), k);
});

console.log(`keys: ${n} tests passed`);
