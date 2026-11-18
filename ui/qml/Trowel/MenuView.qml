import QtQuick
import "DeskModel.js" as DeskModel

// Omarchy's menu (D35): the submenu on screen and the ones ↵ came through (Esc pops them).
DeskView {
  id: view
  viewId: "menu"
  placeholder: "Search Omarchy's menu"
  emptyTitle: "No menu entry matches"
  followsSystem: true
  property string node: "root"
  property var trail: []
  crumb: view.node === "root" ? "Omarchy Menu" : DeskModel.menuTitle(view.client.omarchyMenu, view.node)
  statusText: view.client.menuReady ? "" : "Checking what applies…"
  footerKeys: [["↵", (view.panel.selectedRow && view.panel.selectedRow.opens) ? "Open" : "Run"], ["esc", view.node !== "root" ? "Up" : view.panel.backKey[1]]]

  function setup(params) {
    view.node = (params && params.node) || "root"
    view.trail = []
  }

  function build(q) {
    return DeskModel.menuRows(view.client.omarchyMenu, view.node, q)
  }

  function refresh() {
    view.client.systemCommands()
  }

  function primary() {
    if (view.panel.selectedType !== "menu")
      return
    var r = view.panel.selectedRow
    if (r.opens)
      view.enterNode(r.opens)
    else {
      view.client.systemRun(r.rowId)
      view.panel.dismiss()
    }
  }

  // ↵ on a submenu row: one level down, with the way back kept.
  function enterNode(node) {
    view.trail = view.trail.concat([view.node])
    view.node = node
    view.panel.selection = ""
    view.panel.selectedRow = null
    view.panel.navigated = false
    view.query.text = ""
    view.sync()
  }

  // One level up: the submenu ↵ came from, else the parent. False at the top.
  function back() {
    if (view.node === "root")
      return false
    var stack = view.trail.slice()
    var up = stack.length ? stack.pop() : "root"
    if (!stack.length && up === "root") {
      var ms = view.client.omarchyMenu
      for (var i = 0; i < ms.length; i++)
        if (ms[i].id === view.node)
          up = ms[i].parent || "root"
    }
    view.trail = stack
    view.node = up
    view.panel.selection = ""
    view.panel.selectedRow = null
    view.panel.navigated = false
    view.sync()
    return true
  }

  ListPane {
    anchors.fill: parent
    row: view.panel.selectedType === "menu" ? view.panel.selectedRow : null
  }
}
