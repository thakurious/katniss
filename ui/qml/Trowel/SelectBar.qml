import QtQuick

// The selected row's accent bar (Phase 13): a short pill on the row's left edge, so the selection
// reads at a glance even where the fill is faint (light themes, dimmed screens).
Rectangle {
  property bool on: false
  anchors.left: parent.left
  anchors.leftMargin: 1
  anchors.verticalCenter: parent.verticalCenter
  width: 3
  height: on ? Math.round(parent.height * 0.5) : 0
  radius: 1.5
  color: Theme.accent
  opacity: on ? 1 : 0
  Behavior on height {
    enabled: !Motion.reduceMotion
    NumberAnimation {
      duration: Motion.highlightMs
      easing.type: Easing.OutCubic
    }
  }
}
