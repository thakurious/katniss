import QtQuick
import "DeskModel.js" as DeskModel

// Pick Theme: Omarchy's themes, the current one marked.
DeskView {
  id: view
  viewId: "themes"
  crumb: "Pick Theme"
  placeholder: "Search themes"
  emptyTitle: view.client.themes.length ? "No theme matches" : "No themes found"
  followsSystem: true
  statusText: view.client.currentTheme.length ? "Current theme: " + view.client.currentTheme : ""
  footerKeys: [["↵", "Apply"], view.panel.backKey]

  function build(q) {
    return DeskModel.themeRows(view.client.themes, view.client.currentTheme, q)
  }

  function refresh() {
    view.client.systemCommands()
  }

  function primary() {
    if (view.panel.selectedType !== "theme")
      return
    view.client.systemRun(view.panel.selectedRow.rowId)
    view.panel.closeWithToast("Theme: " + view.panel.selectedRow.title)
  }

  ListPane {
    anchors.fill: parent
    row: view.panel.selectedType === "theme" ? view.panel.selectedRow : null
  }
}
