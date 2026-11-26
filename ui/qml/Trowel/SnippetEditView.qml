import QtQuick

// New or edit a snippet in the `form` layout (05-views-trowel → Snippets): the form takes the whole body, the crumb
// says "Snippets › New" and the query field is hidden. ↵ ("Save" in the action bar) saves through the daemon; the
// view it came from comes back (Panel.afterSnippetSaved).
DeskView {
  id: view
  viewId: "snippet-edit"
  hasList: false
  placeholder: ""
  crumb: form.snippetId ? "Snippets › Edit" : "Snippets › New"
  statusText: "Kept in Trowel's state file; export them from Ctrl+K"
  footerKeys: [["↵", "Save"], ["tab", "Next field"], ["esc", "Cancel"]]
  showEmpty: false
  readonly property alias editor: form
  // A form layout: the form has the keys (the query field is hidden).
  focusZone: "form"

  function setup(params) {
    form.load(params && params.snippet ? params.snippet : null)
  }

  // ↵ and a click on the action bar's "Save".
  function primary() {
    form.submit()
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
    globalKey: view.panel.router.zoneKey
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
