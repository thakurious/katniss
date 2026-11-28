.pragma library

// The key map (design system → Keyboard, 02-keyboard.md) as data: what each global key means, the View keys pool, and
// how a key event and an action's shortcut label are named. KeyRouter.qml dispatches on it; the keymap harness check
// (ui/harness/keymap) presses every global key in every view and checks the meaning it logs.

// Global keys (every view): name → meaning. A view never changes these; it implements the meaning for its rows.
var GLOBAL = {
  "up": "prev",
  "ctrl+p": "prev",
  "down": "next",
  "ctrl+n": "next",
  "pageup": "page-prev",
  "pagedown": "page-next",
  "home": "first",
  "end": "last",
  "enter": "primary",
  "ctrl+enter": "secondary",
  "shift+enter": "tertiary",
  "ctrl+k": "actions",
  "tab": "scope-next",
  "shift+tab": "scope-prev",
  "ctrl+e": "edit",
  "ctrl+c": "copy",
  "ctrl+shift+c": "copy-link",
  "ctrl+delete": "remove",
  "ctrl+z": "undo",
  "ctrl+y": "quick-look",
  "ctrl+,": "settings",
  "right": "detail",
  "ctrl+right": "detail",
  "escape": "back",
  "backspace": "pop",
  "ctrl+w": "close"
}
for (var d = 1; d <= 9; d++)
  GLOBAL["ctrl+" + d] = "numbered"

// The only extra keys a view or an extension may bind (each with its conventional meaning).
var POOL = ["ctrl+shift+n", "ctrl+d", "ctrl+t", "ctrl+l", "ctrl+r", "ctrl+s", "ctrl+shift+p", "ctrl+g", "ctrl+up", "ctrl+down"]

// Keys a focused zone (the reading zone, a form, a pane editor) leaves to the router: the ones that mean the same
// everywhere. The zone itself keeps the arrows, ↵, Tab, Esc, Ctrl+A / Ctrl+C and typing.
var ANYWHERE = ["close", "actions"]
var READING = ["close", "actions", "settings", "secondary", "tertiary", "numbered", "edit", "copy-link", "remove", "undo", "quick-look"]

var NAMED = {
  0x01000000: "escape",
  0x01000001: "tab",
  0x01000002: "tab",
  0x01000003: "backspace",
  0x01000004: "enter",
  0x01000005: "enter",
  0x01000007: "delete",
  0x01000010: "home",
  0x01000011: "end",
  0x01000012: "left",
  0x01000013: "up",
  0x01000014: "right",
  0x01000015: "down",
  0x01000016: "pageup",
  0x01000017: "pagedown",
  0x20: "space",
  0x2c: "comma"
}
var MOD_SHIFT = 0x02000000
var MOD_CTRL = 0x04000000
var MOD_ALT = 0x08000000
var MOD_META = 0x10000000

// A key event as the map names it: "ctrl+shift+c", "shift+tab" (Backtab), "ctrl+1", "ctrl+,", "pagedown", "a". "" for
// a bare modifier.
function nameOf(key, modifiers) {
  var base = NAMED[key]
  if (base === "comma")
    base = ","
  if (base === undefined) {
    if (key >= 0x41 && key <= 0x5a)
      base = String.fromCharCode(key + 32)
    else if (key >= 0x30 && key <= 0x39)
      base = String.fromCharCode(key)
    else if (key > 0x20 && key < 0x7f)
      base = String.fromCharCode(key)
    else
      return ""
  }
  var shift = (modifiers & MOD_SHIFT) || key === 0x01000002
  var parts = []
  if (modifiers & MOD_CTRL)
    parts.push("ctrl")
  if (modifiers & MOD_ALT)
    parts.push("alt")
  if (modifiers & MOD_META)
    parts.push("meta")
  if (shift)
    parts.push("shift")
  parts.push(base)
  return parts.join("+")
}

// What a key means everywhere: a GLOBAL meaning, "view" for a pool key, or "".
function meaningOf(name) {
  if (GLOBAL[name] !== undefined)
    return GLOBAL[name]
  return POOL.indexOf(name) >= 0 ? "view" : ""
}

// An action's shortcut label as the action panel shows it ("ctrl shift N", "ctrl ↵", "ctrl del", "ctrl ↑") → its
// key name ("ctrl+shift+n", "ctrl+enter", "ctrl+delete", "ctrl+up"). "" when it has none.
function labelName(label) {
  var t = String(label || "").trim().toLowerCase()
  if (!t.length)
    return ""
  var words = {
    "↵": "enter",
    "return": "enter",
    "del": "delete",
    "↑": "up",
    "↓": "down",
    "←": "left",
    "→": "right",
    "esc": "escape"
  }
  return t.split(/[\s+]+/).filter(function (w) {
    return w.length > 0
  }).map(function (w) {
    return words[w] || w
  }).join("+")
}

// Whether a view may bind this key on an action: a global key used with its own meaning (↵, Ctrl ↵, Shift ↵, Ctrl 1–9,
// Ctrl E, Ctrl C, Ctrl Shift C, Ctrl Delete, Ctrl Z, Ctrl Y) or a View keys pool key.
var BINDABLE = ["enter", "ctrl+enter", "shift+enter", "ctrl+e", "ctrl+c", "ctrl+shift+c", "ctrl+delete", "ctrl+z", "ctrl+y"]
function bindable(name) {
  if (/^ctrl\+[1-9]$/.test(name))
    return true
  return BINDABLE.indexOf(name) >= 0 || POOL.indexOf(name) >= 0
}
