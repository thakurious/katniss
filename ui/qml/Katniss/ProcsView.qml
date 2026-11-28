import QtQuick
import Quickshell
import "DeskModel.js" as DeskModel

// Process Monitor (P-D30): CPU, GPU, memory and disk per app or process, sorted by the metric
// chosen with Tab. The daemon's sampler runs only while this view is on screen (PHASE9-PLAN §1.2).
DeskView {
  id: view
  viewId: "procs"
  crumb: "Process Monitor"
  placeholder: "Filter by name or PID"
  tabHint: "Sort"
  property string sort: "cpu"
  property string group: "app"
  property string armed: ""
  property string notice: ""
  readonly property alias pane: procPane
  sortKey: view.sort
  // The sort pills are its scope strip (Tab walks them; Esc leaves the sort as it is).
  scopeIds: DeskModel.SORTS
  scopeNow: view.sort
  scopeHome: view.sort
  emptyTitle: view.client.procRows.length ? "No process matches" : "Reading processes…"
  showEmpty: false
  overlayData: [
    ViewEmpty {
      host: view
      icon: view.client.procRows.length ? "search" : "activity"
    }
  ]
  statusText: {
    var pt = view.client.procTotals || {}
    if (!pt.ram_total)
      return "Reading processes…"
    return "CPU " + DeskModel.pct(pt.cpu) + " · GPU " + DeskModel.pct(pt.gpu) + " · " + DeskModel.bytes(pt.ram_used) + " of " + DeskModel.bytes(pt.ram_total)
  }
  footerKeys: [["↵", "End…"], ["tab", "Sort"], ["ctrl K", "Actions"], view.panel.backKey]

  function setup(params) {
    view.armed = ""
    view.notice = ""
  }

  function build(q) {
    return DeskModel.procRows(view.client.procRows, q)
  }

  function refresh() {
    view.client.procSubscribe(view.sort, view.group)
  }

  function leave() {
    view.client.procUnsubscribe()
  }

  function pick() {
    var was = view.panel.selectedRow ? view.panel.selectedRow.rowId : ""
    view.panel.selectedRow = view.index[view.panel.selection] || null
    if (view.panel.selection !== was) {
      view.armed = ""
      view.notice = ""
      if (view.panel.selectedRow && view.panel.selectedRow.rowType === "proc")
        view.client.procDetailOf(view.panel.selectedRow.raw.pids[0])
    }
  }

  // The process Ctrl+G was pressed on: the other grouping selects the row that holds it.
  property int keepPid: 0

  function afterSync(list) {
    if (!view.keepPid)
      return
    for (var i = 0; i < list.length; i++)
      if (list[i].raw && list[i].raw.pids && list[i].raw.pids.indexOf(view.keepPid) >= 0) {
        view.panel.selection = list[i].rowId
        view.panel.navigated = true
        view.keepPid = 0
        return
      }
  }

  function toggleGroup() {
    var r = view.panel.selectedRow
    view.keepPid = r && r.rowType === "proc" && r.raw.pids.length ? r.raw.pids[0] : 0
    view.group = view.group === "app" ? "pid" : "app"
    if (!view.keepPid) {
      view.panel.selection = ""
      view.panel.navigated = false
    }
    view.client.procSubscribe(view.sort, view.group)
    view.panel.toast.show(view.group === "app" ? "Grouped by app" : "Every process")
  }

  function cycleSort(step) {
    var i = DeskModel.SORTS.indexOf(view.sort)
    view.sort = DeskModel.SORTS[(i + step + DeskModel.SORTS.length) % DeskModel.SORTS.length]
    view.client.procSubscribe(view.sort, view.group)
  }

  // The panel's ConfirmSheet, found once among the ancestors' children: `armed` follows it (set while it asks about
  // a process, cleared when it closes either way).
  property var sheet: null
  function findSheet() {
    if (view.sheet)
      return view.sheet
    for (var p = view.parent; p; p = p.parent) {
      var kids = p.children || []
      for (var i = 0; i < kids.length; i++) {
        var c = kids[i]
        if (c && c !== view && typeof c.ask === "function" && typeof c.confirm === "function" && c.spec !== undefined) {
          view.sheet = c
          return c
        }
      }
    }
    return null
  }

  // ↵ (or Ctrl+K) on a process asks first with the ConfirmSheet ("End ghostty?"), ↵ there ends it (05-views-panel →
  // Process Monitor). A protected one says why in the sheet and offers Force end, which sends its name as the
  // daemon's confirmation (P-D30); Force quit is SIGKILL. One Katniss won't end only says so.
  function kill(how) {
    var r = view.panel.selectedRow
    if (!r || r.rowType !== "proc")
      return
    if (r.raw.kill_refused) {
      view.panel.toast.show("Katniss won't end " + r.title)
      return
    }
    var sheet = view.findSheet()
    // ↵ again while the sheet asks about this process (a double click, the harness): the sheet's own ↵.
    if (sheet && sheet.open && view.armed === r.rowId) {
      sheet.confirm()
      return
    }
    var n = (r.raw.pids || []).length
    var force = how === "kill"
    var spec = {
      "title": (force ? "Force quit " : "End ") + r.title + "?",
      "message": r.raw.protected ? "Your session needs " + r.title + ": ending it can close windows or sign you out. Unsaved work is lost." : (force ? "It stops at once, without a chance to save. " : "") + (n > 1 ? n + " processes. " : "") + "Unsaved work is lost.",
      "confirm_label": r.raw.protected ? "Force end" : (force ? "Force quit" : "End"),
      "destructive": true
    }
    var row = r
    view.armed = r.rowId
    view.panel.confirm(spec, function () {
      view.end(row, how)
    })
  }

  function end(r, how) {
    view.armed = ""
    view.client.procKill(r.raw.pids, how === "kill" ? "kill" : "term", r.raw.protected ? (r.raw.name || r.title) : "")
    view.notice = ""
    view.panel.toast.show((how === "kill" ? "Force quitting " : "Ending ") + r.title)
  }

  Connections {
    target: view.sheet
    function onFinished() {
      view.armed = ""
    }
  }

  function actionsFor() {
    var r = view.panel.selectedRow
    var out = []
    if (view.panel.selectedType !== "proc")
      return out
    if (!r.raw.kill_refused)
      out.push({
        "id": "term",
        "label": "End " + r.title + "…",
        "keys": "↵"
      }, {
        "id": "kill",
        "label": "Force quit " + r.title + "…"
      })
    out.push({
      "id": "copypid",
      "label": "Copy PID " + r.raw.pids[0],
      "keys": "ctrl C"
    }, {
      "id": "group",
      "label": view.group === "app" ? "Show every process" : "Group by app",
      "keys": "ctrl G"
    }, {
      "id": "btop",
      "label": "Open btop"
    })
    return out
  }

  function runAction(id) {
    var r = view.panel.selectedRow
    if (view.panel.selectedType !== "proc")
      return
    if (id === "term" || id === "kill")
      view.kill(id)
    else if (id === "copypid") {
      view.client.calcCopy(String(r.raw.pids[0]), "", "copy")
      view.panel.toast.show("Copied PID " + r.raw.pids[0])
    } else if (id === "group")
      view.toggleGroup()
    else if (id === "btop") {
      // btop's own desktop entry, through the launcher's op (Scriptable by design).
      view.client.sendRouted("app_launch", {
        "app_id": "btop"
      })
      view.panel.dismiss()
    }
  }

  function primary() {
    view.kill("term")
  }

  function secondary() {
  }

  // The sort pills sit in the scope strip: Tab / Shift+Tab walk them.
  function cycleTabs(step) {
    view.cycleSort(step)
    return true
  }
  // Ctrl+G (pool: toggle grouping): apps ↔ processes.
  function viewKey(name) {
    if (name === "ctrl+g") {
      view.toggleGroup()
      return true
    }
    return view.runLabelled(name)
  }
  // Ctrl+C: the selected process's PID.
  function copyKey() {
    if (view.panel.selectedType === "proc")
      view.runAction("copypid")
  }


  Connections {
    target: view.client
    function onProcArrived() {
      if (!view.active)
        return
      view.sync()
      var r = view.panel.selectedRow
      if (r && r.rowType === "proc")
        view.client.procDetailOf(r.raw.pids[0])
    }
    function onOpFailed(op, error) {
      if (op === "proc_kill")
        view.notice = error.message || "Couldn't end it"
    }
    function onOpDone(op, msg) {
      if (op === "proc_kill")
        view.notice = (msg.alive || []).length ? "Still running after a moment. Ctrl+K → Force quit ends it at once." : ""
    }
  }

  // The scope strip: what the list is sorted by (CPU · GPU · Memory · Disk), then apps or every process.
  toolbar: Item {
    width: parent ? parent.width : 0
    height: parent ? parent.height : 0
    Row {
      anchors.left: parent.left
      anchors.leftMargin: 10
      anchors.verticalCenter: parent.verticalCenter
      spacing: 2
      Repeater {
        model: DeskModel.SORTS
        delegate: ScopeTab {
          id: sortTab
          required property string modelData
          label: DeskModel.SORT_LABELS[sortTab.modelData]
          on: view.sort === sortTab.modelData
          onClicked: {
            view.sort = sortTab.modelData
            view.client.procSubscribe(view.sort, view.group)
          }
        }
      }
      Rectangle {
        width: 1
        height: Tokens.px(16)
        anchors.verticalCenter: parent.verticalCenter
        color: Tokens.border
      }
      Item {
        width: 6
        height: 1
      }
      // Apps or every process (Ctrl+G): a small dropdown-style trigger.
      Rectangle {
        anchors.verticalCenter: parent.verticalCenter
        implicitHeight: Tokens.px(26)
        implicitWidth: groupRow.implicitWidth + 16
        radius: Tokens.radiusSm
        color: groupMouse.containsMouse ? Tokens.surface2 : "transparent"
        border.width: 1
        border.color: Tokens.border
        Row {
          id: groupRow
          anchors.centerIn: parent
          spacing: 4
          Text {
            anchors.verticalCenter: parent.verticalCenter
            text: view.group === "app" ? "Apps" : "Processes"
            color: Tokens.textSecondary
            font.family: Type.label.family
            font.pixelSize: Type.label.size
            font.weight: Type.label.weight
            font.features: Type.features
          }
          Icon {
            anchors.verticalCenter: parent.verticalCenter
            name: "chevron-down"
            size: Tokens.px(14)
            color: Tokens.textTertiary
          }
        }
        MouseArea {
          id: groupMouse
          anchors.fill: parent
          hoverEnabled: true
          onClicked: view.toggleGroup()
        }
      }
    }
  }

  ProcPane {
    id: procPane
    anchors.fill: parent
    row: view.panel.selectedType === "proc" ? view.panel.selectedRow.raw : null
    detail: view.client.procDetail
    notice: view.notice
    now: view.panel.now
    onConfirmAccepted: view.kill("term")
    onEscaped: view.query.forceActiveFocus()
  }
}
