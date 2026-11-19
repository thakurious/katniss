import QtQuick

// Create or edit a snippet: the form takes the whole panel. Saving goes through the daemon; the
// view it came from comes back (Panel.afterSnippetSaved).
DeskView {
  id: view
  viewId: "snippet-edit"
  hasList: false
  placeholder: ""
  crumb: form.snippetId ? "Edit Snippet" : "Create Snippet"
  statusText: "Kept in Trowel's state file; export them from Ctrl+K"
  footerKeys: [["tab", "Next field"], ["ctrl ↵", "Save"], ["esc", "Cancel"]]
  showEmpty: false
  readonly property alias editor: form

  function setup(params) {
    form.load(params && params.snippet ? params.snippet : null)
  }

  function focusField() {
    form.forceActiveFocus()
  }

  function refocus() {
    form.forceActiveFocus()
  }

  Connections {
    target: view.client
    function onOpFailed(op, error) {
      if (op === "snippet_save")
        form.error = error.message || "Couldn't save it"
    }
    function onOpDone(op, msg) {
      if (op === "snippet_save") {
        view.panel.toast.show("Saved " + (msg.snippet ? msg.snippet.name : "the snippet"))
        if (view.active)
          view.panel.afterSnippetSaved()
      }
    }
  }

  SnippetEditor {
    id: form
    anchors.fill: parent
    onSave: function (snippet) {
      form.error = ""
      view.client.snippetSave(snippet)
    }
    onCancel: {
      if (!view.panel.goBack())
        view.panel.dismiss()
    }
  }
}
