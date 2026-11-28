import QtQuick
import "DeskModel.js" as DeskModel

// Snippets (P-D33): the list, and a pane that shows the text and asks for each `{argument}`.
DeskView {
  id: view
  viewId: "snippets"
  crumb: "Snippets"
  placeholder: "Search snippets"
  emptyTitle: view.query.text.length ? "No snippets match" : "No snippets yet"
  emptyDetail: view.query.text.length ? "Try another name or keyword." : "Ctrl Shift N saves text you type often."
  showEmpty: false
  overlayData: [
    ViewEmpty {
      host: view
      icon: view.query.text.length ? "search" : "braces"
    }
  ]
  statusText: view.client.snippets.length === 1 ? "1 snippet" : view.client.snippets.length + " snippets"
  footerKeys: [["↵", "Paste"], ["ctrl ↵", "Copy"], ["ctrl shift N", "New"], ["ctrl K", "Actions"], view.panel.backKey]
  readonly property alias pane: snippetPane
  // A snippet's blanks are being filled in: the form has the keys.
  focusZone: snippetPane.editing ? "form" : "query"
  readonly property alias ops: snippetOps

  SnippetOps {
    id: snippetOps
    panel: view.panel
    pane: snippetPane
    viewId: view.viewId
  }

  function build(q) {
    return DeskModel.snippetRows(view.client.snippets)
  }

  function ask() {
    view.client.snippetQuery(view.query.text)
  }

  function refresh() {
    view.client.snippetQuery(view.query.text)
  }

  function actionsFor() {
    return view.panel.selectedType === "snippet" ? snippetOps.actions() : []
  }

  function runAction(id) {
    if (view.panel.selectedType === "snippet")
      snippetOps.run(id)
  }

  function primary() {
    if (view.panel.selectedType === "snippet")
      snippetOps.paste(view.panel.selectedRow, "paste")
  }

  function secondary() {
    if (view.panel.selectedType === "snippet")
      snippetOps.paste(view.panel.selectedRow, "copy")
  }

  // Ctrl+Delete: the snippet goes (SnippetOps asks first). Ctrl+E edits through its action (KeyRouter).
  function deleteRow() {
    if (view.panel.selectedType === "snippet")
      snippetOps.remove()
  }
  // Ctrl+Shift+N (pool: new …): a new snippet, even when nothing is selected or the list is empty.
  function viewKey(name) {
    if (name === "ctrl+shift+n") {
      snippetOps.run("new")
      return true
    }
    return view.runLabelled(name)
  }


  Connections {
    target: view.client
    function onSnippetsArrived() {
      if (view.active)
        view.sync()
    }
    function onOpDone(op, msg) {
      if (op === "snippet_delete")
        view.client.snippetQuery(view.query.text)
      else if (op === "snippet_export")
        view.panel.toast.show("Exported " + msg.exported + " snippets to ~/katniss-panel-snippets.json")
      else if (op === "snippet_import") {
        view.panel.toast.show("Imported " + msg.imported + (msg.skipped ? ", skipped " + msg.skipped : ""))
        view.client.snippetQuery(view.query.text)
      }
    }
  }

  SnippetPane {
    id: snippetPane
    anchors.fill: parent
    snippet: view.panel.selectedType === "snippet" ? view.panel.selectedRow.raw : null
    onSubmit: function (args) {
      snippetOps.paste(view.panel.selectedRow, "paste")
    }
    onEscaped: view.query.forceActiveFocus()
  }
}
