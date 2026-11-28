import QtQuick

// Extensions (design system: Katniss views → Extensions): who is connected, what each registered, and a switch for
// each. A row is the extension's icon, its name and its state as a tag (success Running, warning Restarting or
// Starting, danger Failed, neutral Off). The detail shows Properties (Version, State, Commands, Views) and the recent
// error as a code block. ↵ turns it on or off (`[extensions.<id>] enabled` in config.toml; the daemon refuses a
// switched-off extension); Ctrl R restarts one Katniss runs.
DeskView {
  id: view
  viewId: "extensions"
  crumb: "Extensions"
  placeholder: "Search extensions"
  followsExtensions: true
  emptyTitle: "No extensions yet"
  emptyDetail: "A program that registers with Katniss shows up here. See EXTENSIONS.md."
  statusText: view.rows.count === 1 ? "1 extension" : view.rows.count + " extensions"
  footerKeys: [["↵", view.panel.selectedRow && view.panel.selectedRow.state === "disabled" ? "Turn on" : "Turn off"], ["ctrl K", "Actions"], view.panel.backKey]

  // The daemon's words (the harness reads these as the row's accessory) and what the tag says.
  readonly property var labels: ({
      "connected": "Connected",
      "not_running": "Not running",
      "starting": "Starting",
      "restarting": "Restarting",
      "failed": "Failed",
      "disabled": "Off"
    })
  readonly property var tags: ({
      "connected": ["Running", "success"],
      "not_running": ["Not running", ""],
      "starting": ["Starting", "warning"],
      "restarting": ["Restarting", "warning"],
      "failed": ["Failed", "danger"],
      "disabled": ["Off", ""]
    })

  readonly property var ext: {
    var r = view.panel.selectedType === "extension" ? view.panel.selectedRow : null
    var es = view.client.extensions || []
    for (var i = 0; r && i < es.length; i++)
      if (es[i].id === r.extId)
        return es[i]
    return null
  }

  function tagOf(state) {
    var t = view.tags[state] || [state, ""]
    return {
      "text": t[0],
      "tone": t[1]
    }
  }

  function count(n, one, many) {
    return n === 1 ? "1 " + one : n + " " + many
  }

  function names(list) {
    return (list || []).map(function (c) {
      return typeof c === "object" ? (c.name || c.title || c.id || "") : String(c)
    }).filter(function (s) {
      return s.length
    }).join(", ")
  }

  function build(q) {
    var out = []
    var t = String(q || "").toLowerCase()
    for (var i = 0; i < view.client.extensions.length; i++) {
      var e = view.client.extensions[i]
      if (t.length && e.name.toLowerCase().indexOf(t) < 0 && e.id.indexOf(t) < 0)
        continue
      var parts = []
      if (e.commands.length)
        parts.push(view.count(e.commands.length, "command", "commands"))
      if (e.sources.length)
        parts.push(view.count(e.sources.length, "source", "sources"))
      if (e.views.length)
        parts.push(view.count(e.views.length, "view", "views"))
      out.push({
        rowType: "extension",
        rowId: "extn:" + e.id,
        extId: e.id,
        state: e.state,
        title: e.name + (e.version ? " " + e.version : ""),
        subtitle: e.state === "failed" && e.reason ? e.reason : (parts.join(" · ") || e.id),
        managed: !!e.managed,
        accessory: view.labels[e.state] || e.state,
        accessories: [view.tagOf(e.state)],
        raw: {
          "icon": e.icon || "puzzle"
        },
        glyph: "puzzle"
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
        "label": "Restart",
        "keys": "ctrl R"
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

  // Ctrl R restarts an extension Katniss runs (design system: Keyboard → view keys).
  // Ctrl+R (pool: reload / retry): restart the extension Katniss runs.
  function viewKey(name) {
    var r = view.panel.selectedRow
    if (name === "ctrl+r" && r && r.rowType === "extension") {
      if (r.managed && r.state !== "disabled")
        view.runAction("restart")
      return true
    }
    return view.runLabelled(name)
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

  DeskDetail {
    anchors.fill: parent
    readonly property var e: view.ext
    swapKey: e ? e.id : ""
    title: e ? e.name : ""
    properties: e ? [{
        "label": "Version",
        "value": e.version || "Not given"
      }, {
        "label": "State",
        "value": view.tagOf(e.state).text,
        "tone": view.tagOf(e.state).tone || "neutral"
      }, {
        "label": "Commands",
        "value": e.commands.length ? view.names(e.commands) : "None"
      }, {
        "label": "Views",
        "value": e.views.length ? view.names(e.views) : "None"
      }, {
        "label": "Sources",
        "value": e.sources.length ? view.names(e.sources) : "None"
      }, {
        "label": "Runs",
        "value": e.managed ? "Started by Katniss" : "On its own"
      }, {
        "label": "Id",
        "value": e.id,
        "mono": true
      }] : []
    blocks: e && e.reason ? [{
        "type": "heading",
        "level": 3,
        "html": "Recent errors"
      }, {
        "type": "code",
        "lang": "",
        "text": e.reason
      }] : []
  }
}
