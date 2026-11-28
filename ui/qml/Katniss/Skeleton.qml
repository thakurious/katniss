pragma ComponentBehavior: Bound
import QtQuick

// Phase 17.B (component Loading): placeholder bars for a detail or a form that is not ready. Shown only after
// 150 ms (so fast answers never flash it), with a shimmer that stops under Reduce Motion. `form` draws field shapes.
Column {
  id: root
  property bool active: true
  property bool form: false
  spacing: 10
  opacity: shown ? 1 : 0
  property bool shown: false
  Behavior on opacity {
    NumberAnimation {
      duration: Motion.fast
    }
  }
  onActiveChanged: {
    if (active)
      delay.restart()
    else {
      delay.stop()
      shown = false
    }
  }
  Component.onCompleted: if (active)
    delay.restart()
  Timer {
    id: delay
    interval: 150
    onTriggered: root.shown = root.active
  }

  readonly property var bars: root.form ? [[0.3, 8], [1, 30], [0.3, 8], [1, 30], [0.3, 8], [1, 30]] : [[0.6, 14], [0.95, 10], [0.85, 10], [0.4, 10]]
  Repeater {
    model: root.bars
    delegate: Rectangle {
      id: bar
      required property var modelData
      width: root.width * modelData[0]
      height: Tokens.px(modelData[1])
      radius: modelData[1] > 20 ? Tokens.radiusSm : 3
      color: Tokens.surface2
      clip: true
      Rectangle {
        width: bar.width * 0.4
        height: bar.height
        color: Tokens.selected
        opacity: 0.8
        visible: !Motion.reduceMotion
        NumberAnimation on x {
          running: root.shown && !Motion.reduceMotion
          loops: Animation.Infinite
          from: -bar.width * 0.4
          to: bar.width
          duration: Motion.loopShimmer
        }
      }
    }
  }
}
