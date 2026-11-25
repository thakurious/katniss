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
  function harnessCall(target, fn, args) { var o = ({"detail": root.views.settings.detail, "editor": root.views["snippet-edit"].editor, "snippet": root.views.snippets.pane, "proc": root.views.procs.pane, "client": client, "ext": root.views.ext, "extform": root.views.ext.pane.form, "search": root.search, "snippets": root.views.snippets, "settings": root.views.settings, "procs": root.views.procs})[target] || root; o[fn].apply(o, args) }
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
      opened: root.opened, lastOpened: root.lastOpened, pending: client.launcherPending, appsGen: client.appsGen, appsAnswered: client.appsAnswered, calcGen: client.calcGen, calcAnswered: client.calcAnswered, armed: root.search.armedCommand, procSort: pr.sort, procArmed: pr.armed, procNotice: pr.notice,
      accessory: root.selectedRow && root.selectedRow.accessory !== undefined ? root.selectedRow.accessory : null,
      title: root.selectedRow && root.selectedRow.title !== undefined ? root.selectedRow.title : null,
      snippetEditing: root.views.snippets.pane.editing, menuNode: mn.node, menuStack: mn.trail, island: client.island.map(function (a) { return a.id }),
      desk: root.current.isDesk ? root.shownRows().map(function (r) { var d = root.current.index[r.rowId] || {}; return r.rowId + "|" + (d.title || "") + "|" + (d.accessory || "") }) : []})
  }
"""
i = src.rstrip().rfind("}")
(here / "Panel.qml").write_text(src[:i] + hooks + "}\n")
