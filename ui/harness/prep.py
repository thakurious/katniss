#!/usr/bin/env python3
"""Copies ui/omarchy-plugin/Panel.qml into this harness as Panel.qml (git-ignored) with test hooks
appended, and its layer-shell PanelWindow swapped for a FloatingWindow of the same size: Qt's
offscreen platform has no layer-shell backend. The panel's content is unchanged."""
import pathlib

here = pathlib.Path(__file__).resolve().parent
src = (here.parent / "omarchy-plugin" / "Panel.qml").read_text()
start = src.index("  PanelWindow {")
end = src.index("    MouseArea {", start)
src = src[:start] + """  FloatingWindow {
    id: panel
    visible: root.mapped
    color: "#202428"
    implicitWidth: 1536
    implicitHeight: 960

""" + src[end:]
# qs.Commons does not resolve offscreen; Theme reads the same Omarchy theme files, so the
# screenshots show the live theme's colors.
for a, b in (("Color.foreground", "Theme.foreground"), ("Color.background", "Theme.background"),
             ("Style.cornerRadius", "Theme.cornerRadius"), ("Style.font.body", "Theme.fontBase")):
    src = src.replace(a, b)
# The Island is a layer surface too: offscreen has no backend for it (ui/harness/island/ draws
# IslandView in a plain window instead).
i_start = src.index("  Island {\n")
i_end = src.index("\n  }\n", i_start) + len("\n  }\n")
src = src[:i_start] + src[i_end:]
hooks = """
  function harnessSkipOnboarding() { root.wizardOpen = false; root.configKnown = false; client.configSet({"onboarded": true}) }
  function harnessType(t) { query.text = t; root.queryEdited() }
  function harnessTab(id) { if (root.view === "clipboard") root.views.clipboard.chips.pick(id); else root.search.tabs.pick(id) }
  function harnessActions() { actions.actions = root.actionsFor(); if (actions.actions.length) actions.open() }
  function harnessCall(target, fn, args) { var o = ({"detail": root.views.settings.detail, "editor": root.views["snippet-edit"].editor, "snippet": root.views.snippets.pane, "proc": root.views.procs.pane, "client": client, "ext": root.views.ext, "extform": root.views.ext.pane.form, "pane": root.views.ext.pane, "search": root.search, "snippets": root.views.snippets, "settings": root.views.settings, "procs": root.views.procs})[target] || root; o[fn].apply(o, args) }
  function harnessStatus(st) { client.status = st }
  function harnessSheet(ok) { if (ok) confirmSheet.confirm(); else confirmSheet.cancel() }
  function harnessExtState() {
    var v = root.views.ext, mainPane = null
    return JSON.stringify({view: root.view, phase: root.phase, selection: root.selection, type: root.selectedType,
      rows: root.shownRows().map(function (r) { return r.rowId }), crumb: root.current.crumb, placeholder: root.current.placeholder,
      status: root.current.statusText, footer: root.current.footerKeys.map(function (k) { return k.join(" ") }),
      session: v.session, closed: v.closed, filter: v.filter, held: v.held.length,
      sheet: confirmSheet.open, sheetTitle: confirmSheet.spec.title || "", actionsOpen: actions.visible, empty: root.current.emptyTitle,
      toastStyle: root.toast.style, toastShown: root.toast.shown,
      preview: v.pane.preview ? v.pane.preview.type : null, stream: v.pane.streamText, streaming: v.pane.streaming,
      searchPreview: root.search.children.length ? true : false,
      panelAlpha: Theme.panelAlpha, exts: client.extensions.map(function (e) { return e.id + ":" + e.state }),
      toast: toast.visible ? toast.text : "", opened: root.opened,
      actions: actions.visible ? actions.shown.map(function (a) { return a.id }) : [],
      desk: root.current.isDesk ? root.shownRows().map(function (r) { var d = root.current.index[r.rowId] || {}; return r.rowId + "|" + (d.title || "") + "|" + (d.accessory || "") }) : []})
  }
  function harnessUiState() {
    var v = root.views.ext, sel = root.selectedRow || ({})
    return JSON.stringify({view: root.view, selection: root.selection, counts: v.counts, filter: v.filter,
      accessories: (sel.accessories || []).map(function (a) { return a.text + ":" + (a.tone || "") }), glyph: sel.glyph || "",
      headers: root.shownRows().filter(function (r) { return r.rowType === "header" }).map(function (r) { var d = v.index[r.rowId] || ({}); return (d.title || "") + ":" + (d.showCount ? d.count : "-") + ":" + (d.tone || "") }),
      toast: toast.visible ? toast.text : "", toastAction: toast.action ? toast.action.id : "", toastKeys: toast.action && toast.action.keys ? toast.action.keys : "",
      preview: v.pane.preview ? v.pane.preview.type : null, previewTitle: v.pane.preview && v.pane.preview.title ? v.pane.preview.title : "",
      properties: v.pane.preview && v.pane.preview.properties ? v.pane.preview.properties.map(function (p) { return p.label + "=" + p.value }) : [],
      formFocus: v.pane.form.activeFocus, picker: v.pane.form.pickerFor, pickerDay: v.pane.form.pickerDay,
      entered: v.pane.form.entered, footer: root.current.footerKeys.map(function (k) { return k.join(" ") }),
      query: query.text, actions: actions.visible ? actions.shown.map(function (a) { return a.id + ":" + a.keys }) : []})
  }
  function harnessWindowItem() { return panel.contentItem }
  // Protocol v5 (17.G): a key through the field's handler as the panel gets it, or into the pane's reading zone.
  function harnessKey(key, mods, text) { var ev = {"key": key, "modifiers": mods || 0, "text": text || "", "accepted": false}; query.keyPressed(ev); return ev.accepted }
  function harnessReaderKey(key, mods, text) { return root.views.ext.pane.readerKey({"key": key, "modifiers": mods || 0, "text": text || "", "accepted": false}) }
  function harnessDetail() {
    var v = root.views.ext, p = v.pane, kinds = {}, hits = 0
    var stops = p.readable ? p.collectStops() : []
    for (var i = 0; i < stops.length; i++) kinds[stops[i].kind] = (kinds[stops[i].kind] || 0) + 1
    p.walk(p, function (it) { if (it.isHit === true) hits++ })
    var shownTitle = p.kind === "markdown" && p.preview.title ? p.preview.title : ""
    return JSON.stringify({view: root.view, crumb: root.current.crumb, crumbIcon: root.crumbIconFor(root.view), layout: v.layout, depth: v.innerDepth,
      pushed: root.stack.depth > 0 || root.current.innerDepth > 0, back: root.backKey[1], selection: root.selection, query: query.text,
      session: v.session, status: root.current.statusText, statusIcon: root.current.statusIcon, footer: root.current.footerKeys.map(function (k) { return k.join(" ") }),
      kind: p.kind, title: shownTitle, question: p.question, before: p.beforeBlocks.map(function (b) { return b.type + (b.collapsed ? ":collapsed" : "") }), thinking: p.thinking, streaming: p.streaming, stream: p.streamText,
      sources: p.sources.length, suggestions: p.kind === "text" ? p.stream.suggestions.length : 0, stops: kinds,
      blocks: p.proseBlocks.map(function (b) { return b.type }), paneWidth: p.width, cardWidth: p.cardWidth, contentWidth: p.contentWidth, padX: p.padX, padY: p.padY,
      listShown: v.hasList, fieldShown: v.fieldShown, reading: p.reading, stop: p.stop ? p.stop.kind + ":" + (p.stop.href || (p.stop.n >= 0 ? p.stop.n : p.stop.index)) : "",
      allSelected: p.allSelected, copied: p.lastCopied, hits: hits, hitAt: p.hitAt, hitCount: p.hitCount, scrollY: Math.round(p.scrollY),
      toast: toast.visible ? toast.text : "", toastStyle: toast.style, toastId: toast.toastId, toastInPlace: toast.inPlace,
      sheet: confirmSheet.open, sheetTitle: confirmSheet.spec.title || "", actions: actions.visible ? actions.shown.map(function (a) { return a.id + ":" + a.keys }) : [],
      form: p.kind === "form" ? p.form.describe() : null, formDirty: p.form.dirty, formGuarded: p.form.guarded, formPage: p.form.page})
  }
  function harnessPane() { return root.views.ext.pane }
  // ext-ui-4: the accessory, view state, grid and push-from-search, and the items a real click lands on.
  function harnessQ() {
    var v = root.views.ext, a = v.accessoryControl, p = v.pane
    var tr = a.trigger || ({})
    return JSON.stringify({view: root.view, crumb: root.current.crumb, layout: v.layout, selection: root.selection, query: query.text,
      rows: root.shownRows().map(function (r) { return r.rowId }), stack: root.stack.depth, depth: v.innerDepth,
      loading: !!root.current.loading, status: root.current.statusText, empty: root.current.showEmpty, emptyTitle: root.current.emptyTitle,
      skeleton: v.skeleton.visible,
      accessory: a.shown ? {kind: a.kind, text: tr.text || "", open: a.open, value: a.acc && a.acc.value !== undefined ? a.acc.value : null,
        items: a.items.map(function (i) { return i.label + (i.checked ? "*" : "") }), at: a.at, cursor: a.cursor,
        menu: a.menuItem.visible, calendar: a.calendarItem.visible, width: query.accessoryWidth} : null,
      badge: query.countText, grid: v.isGrid ? {cols: v.gridCols, detail: v.gridDetail, cellWidth: v.grid.cellWidth, count: v.grid.count} : null,
      reading: p.reading, preview: p.preview ? p.preview.type : null, previewTitle: p.preview && p.preview.title ? p.preview.title : "",
      actionsOpen: actions.visible, actions: actions.visible ? actions.shown.map(function (x) { return x.id + ":" + x.label + ":" + (x.keys || "") }) : [],
      toast: toast.visible ? toast.text : "", toastStyle: toast.style, caps: client.capabilities})
  }
  function harnessPickAction(id) { for (var i = 0; i < actions.shown.length; i++) if (actions.shown[i].id === id) { actions.run(i); return true } return false }
  function harnessClickTarget(what, index) {
    var a = root.views.ext.accessoryControl
    if (what === "accessory") return {"item": a.triggerItem, "x": a.triggerItem.width / 2, "y": a.triggerItem.height / 2}
    if (what === "option") return {"item": a.menuItem, "x": a.menuItem.width / 2, "y": a.menuItem.padding + (index + 0.5) * a.menuItem.itemHeight}
    if (what === "tile") { var g = root.views.ext.grid; var c = g.cellWidth; return {"item": g, "x": g.leftMargin + (index % root.views.ext.gridCols + 0.5) * c, "y": g.topMargin + (Math.floor(index / root.views.ext.gridCols) + 0.5) * g.cellHeight - g.contentY} }
    return null
  }
  function harnessHit(what, index) {
    var t = harnessClickTarget(what, index), w = panel.contentItem, pt = t.item.mapToItem(w, t.x, t.y), it = w, chain = []
    while (it) { var c = it.childAt(it === w ? pt.x : it.mapFromItem(w, pt.x, pt.y).x, it === w ? pt.y : it.mapFromItem(w, pt.x, pt.y).y); if (!c) break; chain.push(String(c).slice(0, 40)); it = c }
    console.log("HARNESS hit-" + what + " " + JSON.stringify({pt: [pt.x, pt.y], chain: chain}))
  }
  // Phase 17.Q round 2 (ui/harness/keymap): the focus model and what the last key meant, for the keymap check.
  function harnessKeyReset() { keys.last = ""; keys.lastZone = "" }
  function harnessKeys() {
    var v = root.current, acts = root.opened && !confirmSheet.open ? (v.actionsFor() || []) : [], ext = root.view === "ext"
    var p = ext ? v.pane : null
    return JSON.stringify({view: root.view, crumb: v.crumb, zone: keys.zone, last: keys.last, lastZone: keys.lastZone, opened: root.opened,
      selection: root.selection, ids: root.selectableIds(v.calcShown), query: query.text, rowStep: v.rowStep, pageRows: v.pageRows,
      layout: ext ? v.layout : "", depth: viewStack.depth + v.innerDepth, scope: v.scopeNow, scopes: v.scopeIds, homeScope: v.scopeHome,
      actionsOpen: actions.visible, actionKeys: acts.map(function (a) { return keys.labelName(a.keys) }), actionCount: acts.length,
      sheet: confirmSheet.open, toast: toast.visible ? toast.text : "", lastOpened: root.lastOpened, popover: !!v.popoverOpen,
      scrollY: p ? Math.round(p.scrollY) : 0, hitAt: p ? p.hitAt : -1, hitCount: p ? p.hitCount : 0, reading: p ? p.reading : false,
      selected: p ? p.selectedText() : "", gridDetail: ext ? v.gridDetail : false, settingsFocus: root.views.settings.detail.activeFocus,
      snippetArgs: root.views.snippets.pane.editing, copied: p ? p.lastCopied : "", emptyTitle: v.emptyTitle, showEmpty: !!v.showEmpty,
      tags: harnessTags()})
  }
  // The tags each drawn list row shows ("Failed:46" = text:width, width 0 = dropped).
  function harnessTags() {
    var lv = root.current.listView, out = []
    if (!lv || !lv.contentItem)
      return out
    var walk = function (it) { if (!it) return; if (it.shownTags !== undefined && it.visible && it.shownTags.length) out.push(it.title + "|" + it.shownTags.join(",")); for (var i = 0; i < it.children.length; i++) walk(it.children[i]) }
    walk(lv.contentItem)
    return out
  }
  function harnessShot(path) { card.grabToImage(function (r) { r.saveToFile(path) }) }
  function harnessState() {
    var st = root.views.settings, pr = root.views.procs, mn = root.views.menu
    return JSON.stringify({view: root.view, phase: root.phase, selection: root.selection, type: root.selectedType,
      rows: root.shownRows().map(function (r) { return r.rowId }), calc: client.calcResult ? client.calcResult.display : null,
      caps: client.capabilities, err: client.lastError, grid: root.views.clipboard.gridMode, fromSearch: root.view === "clipboard" && root.stack.depth > 0, query: query.text, tab: root.search.tabs.current, codeMode: root.search.codeMode, pop: root.popToRootSeconds, closedAgo: root.closedAt ? Date.now() / 1000 - root.closedAt : -1,
      drawn: JSON.parse(ipc.debugState()).delegates.sort(function (a, b) { return parseInt(a) - parseInt(b) }).map(function (d) { return d.replace(/^\\d+:/, "") }),
      actions: actions.visible ? actions.shown.map(function (a) { return a.id }) : [],
      setting: st.selected ? st.selected.id : null, detailFocus: st.detail.activeFocus, cursor: st.detail.cursor,
      completions: st.detail.completions, items: st.detail.items.map(function (i) { return i.kind + (i.label ? ":" + i.label : "") }), cfg: client.config,
      opened: root.opened, lastOpened: root.lastOpened, badge: root.activityBadge, pending: client.launcherPending, appsGen: client.appsGen, appsAnswered: client.appsAnswered, calcGen: client.calcGen, calcAnswered: client.calcAnswered, armed: root.search.armedCommand, procSort: pr.sort, procArmed: pr.armed, procNotice: pr.notice,
      accessory: root.selectedRow && root.selectedRow.accessory !== undefined ? root.selectedRow.accessory : null,
      title: root.selectedRow && root.selectedRow.title !== undefined ? root.selectedRow.title : null,
      snippetEditing: root.views.snippets.pane.editing, menuNode: mn.node, menuStack: mn.trail, island: client.island.map(function (a) { return a.id }),
      desk: root.current.isDesk ? root.shownRows().map(function (r) { var d = root.current.index[r.rowId] || {}; return r.rowId + "|" + (d.title || "") + "|" + (d.accessory || "") }) : []})
  }
"""
i = src.rstrip().rfind("}")
# Written whole and renamed into place: harness runs started side by side (ui/harness/keymap) never read half a file.
tmp = here / (".Panel.qml.%d" % __import__("os").getpid())
tmp.write_text(src[:i] + hooks + "}\n")
tmp.replace(here / "Panel.qml")
