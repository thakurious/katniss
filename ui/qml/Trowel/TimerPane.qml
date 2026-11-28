import QtQuick
import "DeskModel.js" as DeskModel
import "Fmt.js" as Fmt

// The Timer detail (05-views-trowel → Timers): a 160 px ProgressRing with the time left in `numericLg`, the label and
// the state under it; a new timer says in one line what ↵ does. The countdown ticks here (1 Hz, only while shown);
// the daemon fires the timer.
Item {
  id: root
  // A row of DeskModel.timerRows, and the daemon's timer for a running one.
  property var row: null
  property var timer: null
  property real now: Date.now() / 1000

  readonly property bool fresh: root.row !== null && root.row.rowType === "timer-new"
  readonly property string tstate: root.timer ? String(root.timer.state) : (root.fresh ? "new" : "")
  readonly property real remaining: root.timer ? DeskModel.timerLeft(root.timer, root.now) : (root.row ? root.row.seconds : 0)
  readonly property real total: root.timer ? root.timer.total : (root.row ? root.row.seconds : 0)

  Timer {
    interval: 1000
    repeat: true
    running: root.visible && root.timer !== null && root.timer.state === "running"
    onTriggered: root.now = Date.now() / 1000
  }
  onTimerChanged: root.now = Date.now() / 1000

  Column {
    anchors.centerIn: parent
    anchors.horizontalCenterOffset: -1
    width: parent.width - Tokens.px(48)
    spacing: Tokens.px(6)
    visible: root.row !== null

    Item {
      width: Tokens.px(160)
      height: Tokens.px(160)
      anchors.horizontalCenter: parent.horizontalCenter
      ProgressRing {
        anchors.fill: parent
        gauge: true
        lineWidth: Tokens.px(6)
        progress: root.tstate === "done" ? 1 : (root.total > 0 ? root.remaining / root.total : 0)
        color: root.tstate === "done" ? Tokens.success : (root.tstate === "paused" ? Tokens.textTertiary : Tokens.accent)
      }
      Text {
        anchors.centerIn: parent
        text: root.tstate === "done" ? "0:00" : DeskModel.clock(root.remaining)
        color: root.tstate === "paused" ? Tokens.textSecondary : Tokens.text
        font.family: Type.numericLg.family
        font.pixelSize: Type.numericLg.size
        font.weight: Type.numericLg.weight
        font.features: {
          "tnum": 1
        }
      }
    }

    Item {
      width: 1
      height: Tokens.px(10)
    }

    Text {
      width: parent.width
      horizontalAlignment: Text.AlignHCenter
      text: root.row ? (root.row.label || (root.fresh ? "New timer" : "Timer")) : ""
      elide: Text.ElideRight
      color: Tokens.text
      font.family: Type.heading.family
      font.pixelSize: Type.heading.size
      font.weight: Type.heading.weight
      font.features: Type.features
    }

    Text {
      width: parent.width
      horizontalAlignment: Text.AlignHCenter
      wrapMode: Text.WordWrap
      text: {
        if (root.fresh)
          return "↵ starts it; it counts down on the Island."
        if (!root.timer)
          return ""
        if (root.tstate === "paused")
          return "Paused · " + Fmt.duration(root.total) + " timer"
        if (root.tstate === "done")
          return root.timer.late ? "Done while the computer was asleep" : "Done"
        return "Running · ends at " + Fmt.time(root.timer.ends_at || 0)
      }
      color: root.tstate === "done" ? Tokens.success : Tokens.textSecondary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: Type.features
    }
  }

  EmptyState {
    visible: root.row === null
    anchors.centerIn: parent
    width: parent.width - 48
    icon: "timer"
    title: "Type how long"
    detail: "25m, 1h 30m, 90s, at 15:30, or 10 tea."
  }
}
