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
  emptyTitle: view.client.procRows.length ? "No process matches" : "Reading processes…"
  statusText: {
    var pt = view.client.procTotals || {}
    if (!pt.ram_total)
      return "Reading processes…"
    return "CPU " + DeskModel.pct(pt.cpu) + " · GPU " + DeskModel.pct(pt.gpu) + " · " + DeskModel.bytes(pt.ram_used) + " of " + DeskModel.bytes(pt.ram_total)
  }
  footerKeys: [["↵", view.armed === view.panel.selection && view.panel.selection.length ? "Confirm End" : "End"], ["tab", "Sort"], ["ctrl K", "Actions"], view.panel.backKey]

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

  // ↵ (or Ctrl+K) on a process: the first ↵ arms, the second ends it; a protected one wants its
  // name typed in the pane (P-D30); Force quit is SIGKILL.
  function kill(how) {
    var r = view.panel.selectedRow
    if (!r || r.rowType !== "proc")
      return
    if (r.raw.kill_refused) {
      view.panel.toast.show("Trowel won't end " + r.title)
      return
    }
    if (r.raw.protected && !procPane.typed.length) {
      procPane.focusConfirm()
      return
    }
    if (how === "term" && !r.raw.protected && view.armed !== r.rowId) {
      view.armed = r.rowId
      return
    }
    view.armed = ""
    view.client.procKill(r.raw.pids, how === "kill" ? "kill" : "term", r.raw.protected ? procPane.typed : "")
    view.notice = ""
    view.panel.toast.show((how === "kill" ? "Force quitting " : "Ending ") + r.title)
  }

  function actionsFor() {
    var r = view.panel.selectedRow
    var out = []
    if (view.panel.selectedType !== "proc")
      return out
    if (!r.raw.kill_refused)
      out.push({
        "id": "term",
        "label": "End " + r.title,
        "keys": "↵"
      }, {
        "id": "kill",
        "label": "Force quit " + r.title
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
      Quickshell.execDetached(["xdg-terminal-exec", "btop"])
      view.panel.dismiss()
    }
  }

  function primary() {
    view.kill("term")
  }

  function secondary() {
  }

  function key(event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    if ((event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) && !ctrl) {
      view.cycleSort(event.key === Qt.Key_Backtab || (event.modifiers & Qt.ShiftModifier) ? -1 : 1)
      return true
    }
    if (ctrl && event.key === Qt.Key_G) {
      view.toggleGroup()
      return true
    }
    if (ctrl && event.key === Qt.Key_C && view.panel.selectedType === "proc" && !view.query.hasSelectedText()) {
      view.runAction("copypid")
      return true
    }
    return false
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

  toolbar: Item {
    width: parent ? parent.width : 0
    height: parent ? parent.height : 0
    // What the list is sorted by, and apps or every process.
    Row {
      anchors.left: parent.left
      anchors.leftMargin: 14
      anchors.verticalCenter: parent.verticalCenter
      spacing: 6
      Repeater {
        model: DeskModel.SORTS
        delegate: Rectangle {
          id: sortPill
          required property string modelData
          implicitHeight: 24
          implicitWidth: sortLab.implicitWidth + 16
          radius: 12
          color: view.sort === modelData ? Theme.selectedFill : Theme.keycapFill
          Text {
            id: sortLab
            anchors.centerIn: parent
            text: DeskModel.SORT_LABELS[sortPill.modelData]
            color: Theme.foreground
            font.pixelSize: Theme.captionSize
          }
          MouseArea {
            anchors.fill: parent
            onClicked: {
              view.sort = sortPill.modelData
              view.client.procSubscribe(view.sort, view.group)
            }
          }
        }
      }
      Rectangle {
        implicitHeight: 24
        implicitWidth: groupLab.implicitWidth + 16
        radius: 12
        color: Theme.keycapFill
        border.width: Theme.hairlineWidth()
        border.color: Theme.hairline
        Text {
          id: groupLab
          anchors.centerIn: parent
          text: view.group === "app" ? "By app" : "Every process"
          color: Theme.secondary
          font.pixelSize: Theme.captionSize
        }
        MouseArea {
          anchors.fill: parent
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
    notice: view.notice.length ? view.notice : (view.armed === view.panel.selection && view.panel.selection.length ? "Press ↵ again to end " + view.panel.selectedRow.title + "." : "")
    onConfirmAccepted: view.kill("term")
    onEscaped: view.query.forceActiveFocus()
  }
}
