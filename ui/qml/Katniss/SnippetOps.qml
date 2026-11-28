import QtQuick
import "ListMerge.js" as ListMerge

// What a snippet row can do. Snippets show in two views (their own, and the main search for a
// keyword hit); each hands this its SnippetPane and its own id.
QtObject {
  id: ops
  required property var panel
  required property var pane
  required property string viewId
  readonly property var client: ops.panel.client
  readonly property bool inSnippets: ops.viewId === "snippets"

  function actions() {
    return [{
        "id": "paste",
        "label": "Paste",
        "keys": "↵"
      }, {
        "id": "copy",
        "label": "Copy",
        "keys": "ctrl ↵"
      }, {
        "id": "edit",
        "label": "Edit snippet",
        "keys": "ctrl E"
      }, {
        "id": "duplicate",
        "label": "Duplicate"
      }, {
        "id": "delete",
        "label": "Delete snippet",
        "keys": "ctrl del"
      }, {
        "id": "new",
        "label": "Create snippet",
        "keys": "ctrl shift N"
      }, {
        "id": "export",
        "label": "Export to ~/katniss-panel-snippets.json"
      }, {
        "id": "import",
        "label": "Import ~/raycast-snippets.json"
      }]
  }

  function run(id) {
    var r = ops.panel.selectedRow
    if (id === "paste")
      ops.paste(r, "paste")
    else if (id === "copy")
      ops.paste(r, "copy")
    else if (id === "edit")
      ops.panel.openSnippetEditor(r.raw)
    else if (id === "duplicate")
      ops.panel.openSnippetEditor({
        "name": r.raw.name + " copy",
        "body": r.raw.body
      })
    else if (id === "delete")
      ops.remove()
    else if (id === "new")
      ops.panel.openSnippetEditor(null)
    else if (id === "export")
      ops.client.sendRouted("snippet_export", {
        "path": ops.panel.home + "/katniss-panel-snippets.json"
      })
    else if (id === "import")
      ops.client.sendRouted("snippet_import", {
        "path": ops.panel.home + "/raycast-snippets.json"
      })
  }

  function remove() {
    var r = ops.panel.selectedRow
    if (!r || r.rowType !== "snippet")
      return
    var ids = ListMerge.selectable(ops.panel.shownRows(), false)
    var at = ids.indexOf(ops.panel.selection)
    ops.panel.selection = ids[at + 1] || ids[at - 1] || ""
    ops.client.snippetDelete(r.snippetId)
    ops.panel.toast.show("Deleted " + r.title)
  }

  // ↵ on a snippet (its view, or a keyword hit in the main list): blanks first, then paste.
  function paste(r, mode) {
    var args = r.raw.arguments || []
    if (args.length && !ops.inSnippets) {
      ops.panel.openSnippetsFor(r.raw.keyword || r.raw.name)
      return
    }
    if (args.length && !ops.pane.complete()) {
      ops.pane.focusArguments()
      return
    }
    var values = ops.pane.values
    if (mode === "copy") {
      ops.client.snippetPaste(r.snippetId, "copy", values)
      ops.panel.closeWithToast("Copied " + r.title)
    } else {
      ops.panel.dismiss()
      ops.client.snippetPaste(r.snippetId, "paste", values)
    }
  }
}
