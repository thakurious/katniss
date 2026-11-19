import QtQuick

// Extensions: who is connected, what each registered, and a switch for each. A switch is
// `[extensions.<id>] enabled` in config.toml; the daemon refuses a switched-off extension.
DeskView {
  id: view
  viewId: "extensions"
  crumb: "Extensions"
  placeholder: "Search extensions"
  followsExtensions: true
  emptyTitle: "No extensions yet"
  emptyDetail: "A program that registers with Trowel shows up here. See EXTENSIONS.md."
  statusText: view.rows.count === 1 ? "1 extension" : view.rows.count + " extensions"
  footerKeys: [["↵", view.panel.selectedRow && view.panel.selectedRow.state === "disabled" ? "Turn on" : "Turn off"], ["ctrl K", "Actions"], view.panel.backKey]

  readonly property var labels: ({
      "connected": "Connected",
      "not_running": "Not running",
      "starting": "Starting",
      "restarting": "Restarting",
      "failed": "Failed",
      "disabled": "Off"
    })

  function build(q) {
    var out = []
    var t = String(q || "").toLowerCase()
    for (var i = 0; i < view.client.extensions.length; i++) {
      var e = view.client.extensions[i]
      if (t.length && e.name.toLowerCase().indexOf(t) < 0 && e.id.indexOf(t) < 0)
        continue
      var parts = []
      if (e.commands.length)
        parts.push(e.commands.length + (e.commands.length === 1 ? " command" : " commands"))
      if (e.sources.length)
        parts.push(e.sources.length + (e.sources.length === 1 ? " source" : " sources"))
      if (e.views.length)
        parts.push(e.views.length + (e.views.length === 1 ? " view" : " views"))
      out.push({
        rowType: "extension",
        rowId: "extn:" + e.id,
        extId: e.id,
        state: e.state,
        title: e.name + (e.version ? " " + e.version : ""),
        subtitle: e.state === "failed" && e.reason ? e.reason : (parts.join(" · ") || e.id),
        managed: !!e.managed,
        accessory: view.labels[e.state] || e.state,
        glyph: "app",
        tone: e.state === "connected" ? "ok" : ""
      })
    }
    return out
  }

  function refresh() {
    view.client.extList()
  }

  function actionsFor() {
    var r = view.panel.selectedRow
    if (!r || r.rowType !== "extension")
      return []
    var out = [{
        "id": "toggle",
        "label": r.state === "disabled" ? "Turn on" : "Turn off",
        "keys": "↵"
      }]
    if (r.managed && r.state !== "disabled")
      out.push({
        "id": "restart",
        "label": "Restart"
      })
    return out
  }

  function runAction(id) {
    var r = view.panel.selectedRow
    if (id === "restart" && r) {
      view.client.extRestart(r.extId)
      view.panel.toast.show("Restarting " + r.title)
    } else
      view.primary()
  }

  // ↵ switches the extension on or off.
  function primary() {
    var r = view.panel.selectedRow
    if (!r || r.rowType !== "extension")
      return
    var patch = {
      "extensions": {}
    }
    patch.extensions[r.extId] = {
      "enabled": r.state === "disabled"
    }
    view.client.configSet(patch)
    view.panel.toast.show(r.state === "disabled" ? "Turned on" : "Turned off")
  }
}
