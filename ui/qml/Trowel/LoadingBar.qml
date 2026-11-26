import QtQuick

// Phase 17.B (component Loading): a 2 px accent segment sweeping the hairline it sits on. It appears only after
// 150 ms of `running`, fades out over Motion.fast, and stands still (a faint full bar) under Reduce Motion.
Item {
  id: root
  property bool running: false
  height: 2
  clip: true
  opacity: shown ? 1 : 0
  property bool shown: false
  Behavior on opacity {
    NumberAnimation {
      duration: Motion.fast
    }
  }

  onRunningChanged: {
    if (running)
      delay.restart()
    else {
      delay.stop()
      shown = false
    }
  }
  Timer {
    id: delay
    interval: 150
    onTriggered: root.shown = root.running
  }

  Rectangle {
    id: seg
    width: Math.round(root.width * 0.3)
    height: parent.height
    radius: height / 2
    color: Tokens.accent
    opacity: Motion.reduceMotion ? 0.35 : 1
    x: Motion.reduceMotion ? 0 : -width
    NumberAnimation on x {
      running: root.shown && !Motion.reduceMotion
      loops: Animation.Infinite
      from: -seg.width
      to: root.width
      duration: Motion.loopLoadingBar
      easing.type: Easing.Bezier
      easing.bezierCurve: Motion.easeStandard
    }
  }
  Rectangle {
    visible: Motion.reduceMotion
    anchors.fill: parent
    color: Tokens.accent
    opacity: 0.35
  }
}
