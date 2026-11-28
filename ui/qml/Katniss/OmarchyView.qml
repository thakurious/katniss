import QtQuick
import "DeskModel.js" as DeskModel

// Omarchy commands (design system: Katniss views → Omarchy commands): the `omarchy-*` scripts the system offers, run from
// the panel. A row is a terminal icon, the command's name and its script as a tag; the detail says what it does and
// shows what it runs as code. ↵ runs it.
DeskView {
  id: view
  viewId: "omarchy"
  crumb: "Omarchy commands"
  placeholder: "Search Omarchy commands"
  emptyTitle: "No Omarchy command matches"
  emptyDetail: "Try a word from what it does, like theme, update or idle."
  followsSystem: true
  statusText: view.rows.count === 1 ? "1 command" : view.rows.count + " commands"
  footerKeys: [["↵", "Run"], view.panel.backKey]

  readonly property var script: {
    var r = view.panel.selectedType === "script" ? view.panel.selectedRow : null
    var ss = view.client.omarchyScripts || []
    for (var i = 0; r && i < ss.length; i++)
      if (ss[i].id === r.rowId)
        return ss[i]
    return null
  }

  function build(q) {
    return DeskModel.scriptRows(view.client.omarchyScripts, q).map(function (r) {
      var s = String(r.rowId).replace(/^omarchy:/, "")
      r.description = r.subtitle
      r.subtitle = ""
      r.accessories = [{
          "text": s,
          "tone": ""
        }]
      return r
    })
  }

  // A summary as an escaped sentence for Prose.
  function sentence(t) {
    var x = String(t || "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
    return /[.!?]$/.test(x) ? x : x + "."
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

  DeskDetail {
    anchors.fill: parent
    readonly property var s: view.script
    swapKey: s ? s.id : ""
    title: s ? s.name : ""
    properties: s ? [{
        "label": "Script",
        "value": s.script,
        "mono": true
      }, {
        "label": "Runs in",
        "value": s.terminal ? "A terminal, since it asks questions" : "The background"
      }] : []
    blocks: s ? (s.subtitle ? [{
          "type": "paragraph",
          "html": view.sentence(s.subtitle)
        }] : []).concat([{
          "type": "code",
          "lang": "shell",
          "text": s.script
        }]) : []
  }
}
