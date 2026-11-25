import QtQuick
import "DeskModel.js" as DeskModel

// Timer: presets and the running timers; a typed duration is offered first (P-D28).
DeskView {
  id: view
  viewId: "timers"
  crumb: "Timer"
  placeholder: "How long? 25m tea, 1h 30m, at 15:30"
  emptyTitle: "That isn't a duration"
  emptyDetail: "Try 25m, 1h 30m or 15:30."
  showEmpty: false
  overlayData: [
    ViewEmpty {
      host: view
      icon: "timer"
    }
  ]
  statusText: {
    var n = view.client.timers.length
    return n ? (n === 1 ? "1 timer" : n + " timers") : "No timers running"
  }
  footerKeys: {
    var r = view.panel.selectedRow
    if (view.panel.selectedType === "timer")
      return [["↵", r.state === "running" ? "Pause" : (r.state === "paused" ? "Resume" : "Dismiss")], ["ctrl del", "Cancel"], ["ctrl K", "Actions"], view.panel.backKey]
    return [["↵", "Start"], view.panel.backKey]
  }

  function build(q) {
    return DeskModel.timerRows(q, view.client.timerSpec, view.client.timers, Date.now() / 1000)
  }

  function ask() {
    view.client.timerParse(view.query.text)
  }

  function refresh() {
    view.client.timerList()
    view.client.timerParse(view.query.text)
  }

  // A typed timer is what the user meant: select it even after moving.
  function afterSync(list) {
    if (list.length && list[0].rowId === "tnew:typed")
      view.panel.navigated = false
  }

  function actionsFor() {
    var r = view.panel.selectedRow
    var out = []
    if (view.panel.selectedType !== "timer")
      return out
    if (r.state === "running")
      out.push({
        "id": "pause",
        "label": "Pause",
        "keys": "↵"
      })
    else if (r.state === "paused")
      out.push({
        "id": "resume",
        "label": "Resume",
        "keys": "↵"
      })
    out.push({
      "id": "add60",
      "label": "Add 1 minute"
    }, {
      "id": "add300",
      "label": "Add 5 minutes"
    }, {
      "id": "cancel",
      "label": r.state === "done" ? "Dismiss" : "Cancel timer",
      "keys": "ctrl del"
    })
    return out
  }

  function runAction(id) {
    var r = view.panel.selectedRow
    if (view.panel.selectedType !== "timer")
      return
    if (id === "pause" || id === "resume")
      view.client.timerOp(id === "pause" ? "timer_pause" : "timer_resume", r.timerId)
    else if (id === "add60" || id === "add300")
      view.client.timerOp("timer_add", r.timerId, id === "add60" ? 60 : 300)
    else if (id === "cancel")
      view.client.timerOp("timer_cancel", r.timerId)
  }

  function primary() {
    var r = view.panel.selectedRow
    if (view.panel.selectedType === "timer-new") {
      view.client.timerStart("", r.seconds, r.label)
      view.panel.dismiss()
    } else if (view.panel.selectedType === "timer") {
      if (r.state === "running")
        view.client.timerOp("timer_pause", r.timerId)
      else if (r.state === "paused")
        view.client.timerOp("timer_resume", r.timerId)
      else
        view.client.timerOp("timer_cancel", r.timerId)
    }
  }

  function key(event) {
    if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_Delete && view.panel.selectedType === "timer") {
      view.runAction("cancel")
      return true
    }
    return false
  }

  Connections {
    target: view.client
    function onTimersArrived() {
      if (view.active)
        view.sync()
    }
    function onIslandChanged() {
      // A button on the island changed a timer.
      if (view.panel.opened && view.active)
        view.client.timerList()
    }
  }

  TimerPane {
    anchors.fill: parent
    row: (view.panel.selectedType === "timer" || view.panel.selectedType === "timer-new") ? view.panel.selectedRow : null
    timer: {
      if (view.panel.selectedType !== "timer")
        return null
      for (var i = 0; i < view.client.timers.length; i++)
        if (view.client.timers[i].id === view.panel.selectedRow.timerId)
          return view.client.timers[i]
      return null
    }
  }
}
