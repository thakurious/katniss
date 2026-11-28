import QtQuick

// Phase 17.F (component Toggle, `.tw-toggle`): a setting that applies at once. 30 × 18 track, 14 px knob; off is a
// `borderStrong` track with a `text` knob, on is `accent` with a `textOnAccent` knob. Knob and track move Motion.fast
// with ease-standard. The row that holds it owns the click and the keys (↵ / Space toggle).
Item {
  id: root
  property bool checked: false
  // A 2 px focus ring, 2 px out, when the row that holds the switch has the keyboard.
  property bool focusRing: false
  implicitWidth: Tokens.px(30)
  implicitHeight: Tokens.px(18)

  Rectangle {
    visible: root.focusRing
    anchors.fill: parent
    anchors.margins: -4
    radius: height / 2
    color: "transparent"
    border.width: 2
    border.color: Tokens.focus
  }

  Rectangle {
    anchors.fill: parent
    radius: height / 2
    color: root.checked ? Tokens.accent : Tokens.borderStrong
    Behavior on color {
      ColorAnimation {
        duration: Motion.fast
        easing.type: Easing.Bezier
        easing.bezierCurve: Motion.easeStandard
      }
    }
  }

  Rectangle {
    width: Tokens.px(14)
    height: width
    radius: width / 2
    y: (root.height - height) / 2
    x: root.checked ? root.width - width - 2 : 2
    color: root.checked ? Tokens.textOnAccent : Tokens.text
    Behavior on x {
      NumberAnimation {
        duration: Motion.fast
        easing.type: Easing.Bezier
        easing.bezierCurve: Motion.easeStandard
      }
    }
  }
}
