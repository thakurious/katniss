import QtQuick
import "Keys.js" as Keys

// The keyboard in one place (design system → Keyboard, 02-keyboard.md; Phase 17.Q round 2). The focus model's zones —
// the query (default), the action panel (Ctrl K), the reading zone of a detail, a form — plus a popover or a confirm
// sheet on top, and the global key map (Keys.GLOBAL) with the View keys pool (Keys.POOL). The panel hands every key the
// query field gets to `queryKey`; a focused zone hands what it doesn't take to `readingKey` (the reading zone) or
// `zoneKey` (a form, a pane editor, the action panel's filter: only Ctrl W and Ctrl K). A view never sees a key: it
// implements the meanings through ViewBase's hooks (primary(), numbered(n), editRow(), copyKey(), viewKey(name), …) and
// may claim only pool keys (`viewKey`) and its layout's use of the arrows (`layoutKey`, a grid's ←/→, a detail's ↑↓).
QtObject {
  id: router
  // The Panel (its current view, selection, navigation), and the shell's pieces the keys reach.
  required property var panel
  required property var query
  required property var actions
  required property var sheet
  required property var toast
  // What the last key meant ("next", "primary", "view:ctrl+g", "nothing", …) and in which zone: the keymap check reads it.
  property string last: ""
  property string lastZone: ""

  // The zone that has the keys now.
  readonly property string zone: {
    if (router.sheet.open)
      return "sheet"
    if (router.actions.visible)
      return "actions"
    var v = router.panel.current
    if (v.popoverOpen)
      return "popover"
    return v.focusZone || "query"
  }

  // An action's shortcut label as a key name ("ctrl shift N" → "ctrl+shift+n").
  function labelName(label) {
    return Keys.labelName(label)
  }

  function note(meaning, zone) {
    router.last = meaning
    router.lastZone = zone
    return meaning !== "nothing"
  }

  // ---- The query (default zone). True when the key was used (the field then never sees it). ----
  function queryKey(event) {
    var p = router.panel
    var v = p.current
    var q = router.query
    var name = Keys.nameOf(event.key, event.modifiers)
    if (!name.length)
      return false
    // An input method composing: ↵, the arrows and Esc are its own.
    if (q.composing() && (name === "enter" || name === "up" || name === "down" || name === "escape"))
      return false
    // A confirm sheet takes every key while it is open: ↵ confirms, Esc cancels (Ctrl W still closes Katniss).
    if (router.sheet.open) {
      if (name === "enter")
        router.sheet.confirm()
      else if (name === "escape")
        router.sheet.cancel()
      else if (name === "ctrl+w") {
        router.sheet.cancel()
        p.dismiss()
      }
      router.note(name === "enter" ? "sheet-confirm" : (name === "escape" ? "back" : (name === "ctrl+w" ? "close" : "nothing")), "sheet")
      return true
    }
    if (name === "ctrl+w") {
      p.dismiss()
      return router.note("close", "query")
    }
    // An open popover (the search accessory's menu or calendar) takes the keys first; Esc closes it.
    if (v.popoverOpen && v.popoverKey(event))
      return router.note(name === "escape" ? "back" : "popover", "popover")
    var empty = q.text.length === 0
    // A 2D layout (a grid of tiles, the clipboard's images, the themes): ←/→ on an empty query move one tile.
    if (v.rowStep > 1 && empty && (name === "left" || name === "right")) {
      p.moveSelection(name === "left" ? -1 : 1)
      return router.note(name === "left" ? "prev-tile" : "next-tile", "query")
    }
    // A layout's own use of a global key (a detail view scrolls, or walks a transcript's hits, with ↑↓ / PgUp / PgDn).
    var own = v.layoutKey(name, event)
    if (own)
      return router.note(own === true ? "layout" : String(own), "query")
    var meaning = Keys.meaningOf(name)
    return router.run(meaning, name, event, "query")
  }

  // ---- The reading zone: the keys it doesn't take itself (it keeps the arrows, Space, PgUp/PgDn, Home/End, Tab, ↵,
  // Ctrl A / Ctrl C, Esc / ← and typing). ----
  function readingKey(event) {
    var name = Keys.nameOf(event.key, event.modifiers)
    var meaning = Keys.meaningOf(name)
    if (meaning === "view" || Keys.READING.indexOf(meaning) >= 0)
      return router.run(meaning, name, event, "reading")
    return false
  }

  // ---- A form, a pane editor or the action panel's filter: only the keys that mean the same in every zone. ----
  function zoneKey(event) {
    var name = Keys.nameOf(event.key, event.modifiers)
    var meaning = Keys.meaningOf(name)
    if (Keys.ANYWHERE.indexOf(meaning) < 0)
      return false
    // Ctrl K in the action panel's filter is the panel's own (it closes it).
    if (meaning === "actions" && router.actions.visible)
      return false
    return router.run(meaning, name, event, router.zone)
  }

  // A meaning carried out on the view on screen. True when the key was used.
  function run(meaning, name, event, zone) {
    var p = router.panel
    var v = p.current
    var q = router.query
    var empty = q.text.length === 0
    switch (meaning) {
    case "prev":
    case "next":
      if (!p.selectableIds(v.calcShown).length)
        return router.note("nothing", zone) || true
      p.moveSelection((meaning === "prev" ? -1 : 1) * v.rowStep)
      return router.note(meaning, zone)
    case "page-prev":
    case "page-next":
      if (!v.model || !v.model.count)
        return router.note("nothing", zone) || true
      p.moveSelection((meaning === "page-prev" ? -1 : 1) * v.rowStep * v.pageRows)
      return router.note(meaning, zone)
    case "first":
    case "last":
      // With text in the query, Home / End move the caret.
      if (!empty || !v.model || !v.model.count)
        return router.note("nothing", zone)
      p.moveSelection(meaning === "first" ? -1000000 : 1000000)
      return router.note(meaning, zone)
    case "primary":
      p.pressEnter("plain")
      return router.note(meaning, zone)
    case "secondary":
      p.pressEnter("ctrl")
      return router.note(meaning, zone)
    case "tertiary":
      p.pressEnter("shift")
      return router.note(meaning, zone)
    case "actions":
      if (router.actions.visible)
        router.actions.close()
      else
        p.openActions()
      return router.note(router.actions.visible ? "actions" : "actions-none", zone) || true
    case "numbered":
      return router.note(v.numbered(Number(name.slice(5))) ? meaning : "nothing", zone) || true
    case "scope-next":
    case "scope-prev":
      // Tab never leaves the field: with no scope tabs it does nothing.
      return router.note(v.cycleTabs(meaning === "scope-next" ? 1 : -1) ? meaning : "nothing", zone) || true
    case "edit":
      return router.note(v.editRow() ? meaning : "nothing", zone) || true
    case "copy":
      // Text selected in the query: the field copies it.
      if (zone === "query" && q.hasSelectedText())
        return router.note("nothing", zone)
      if (!p.selection.length && !v.copiesWithoutRow)
        return router.note("nothing", zone)
      v.copyKey()
      return router.note(meaning, zone)
    case "copy-link":
      return router.note(v.copyLink() ? meaning : "nothing", zone) || true
    case "remove":
      v.deleteRow()
      return router.note(meaning, zone)
    case "undo":
      // Only while a toast offers it; otherwise the field's own undo.
      return router.note(router.toast.triggerKey("ctrl+z") ? meaning : "nothing", zone)
    case "quick-look":
      return router.note(v.lookKey() ? meaning : "nothing", zone) || true
    case "settings":
      if (p.view !== "settings")
        p.navigate("settings", {}, p.view === "search" ? "push" : "root")
      return router.note(meaning, zone)
    case "detail":
      // → only on an empty query (else the caret moves); Ctrl → anywhere.
      if (name === "right" && !empty)
        return router.note("nothing", zone)
      if (v.focusDetail(name === "ctrl+right"))
        return router.note(meaning, zone)
      return router.note("nothing", zone)
    case "back":
      p.escapeStep()
      return router.note(meaning, zone)
    case "pop":
      if (!empty)
        return router.note("nothing", zone)
      if (p.goBack() || (p.view === "search" && p.search.codeMode && p.search.leaveTab()))
        return router.note(meaning, zone)
      return router.note("nothing", zone)
    case "close":
      p.dismiss()
      return router.note(meaning, zone)
    case "view":
      return router.note(v.viewKey(name) ? "view:" + name : "nothing", zone) || (zone === "query")
    }
    return router.note("nothing", zone)
  }
}
