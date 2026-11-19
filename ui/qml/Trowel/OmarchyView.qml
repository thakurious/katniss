import QtQuick
import "DeskModel.js" as DeskModel

// Omarchy Commands: the `omarchy-*` scripts the system offers, run from the panel.
DeskView {
  id: view
  viewId: "omarchy"
  crumb: "Omarchy Commands"
  placeholder: "Search Omarchy commands"
  emptyTitle: "No Omarchy command matches"
  followsSystem: true
  statusText: view.rows.count === 1 ? "1 command" : view.rows.count + " commands"
  footerKeys: [["↵", "Run"], view.panel.backKey]

  function build(q) {
    return DeskModel.scriptRows(view.client.omarchyScripts, q)
  }

  function refresh() {
    view.client.systemCommands()
  }

  function primary() {
    if (view.panel.selectedType !== "script")
      return
    view.client.systemRun(view.panel.selectedRow.rowId)
    view.panel.dismiss()
  }

  ListPane {
    anchors.fill: parent
    row: view.panel.selectedType === "script" ? view.panel.selectedRow : null
  }
}
