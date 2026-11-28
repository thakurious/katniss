import QtQuick

// Phase 17.E (component Toggle): a form's on/off field. `switch` draws `.tw-toggle` (30 × 18, knob 14, `accent`
// when on), `checkbox` draws `.tw-check` (16 px, `radiusXs`, a check on `accent`). The label sits beside it. One Tab
// stop; Space toggles (the form wires the keys on the instance), a click toggles. Focus: 2 px `focus` ring, 2 px out.
Item {
  id: root
  property bool checked: false
  property bool checkbox: false
  property string label: ""
  signal toggled
  activeFocusOnTab: true
  implicitHeight: Math.max(Tokens.px(20), labelText.implicitHeight)
  implicitWidth: control.width + 10 + labelText.implicitWidth

  Item {
    id: control
    anchors.verticalCenter: parent.verticalCenter
    width: root.checkbox ? Tokens.px(16) : Tokens.px(30)
    height: root.checkbox ? Tokens.px(16) : Tokens.px(18)

    Rectangle {
      visible: root.activeFocus
      anchors.fill: parent
      anchors.margins: -4
      radius: root.checkbox ? Tokens.radiusXs + 4 : height / 2
      color: "transparent"
      border.width: 2
      border.color: Tokens.focus
    }
    Rectangle {
      anchors.fill: parent
      radius: root.checkbox ? Tokens.radiusXs : height / 2
      color: root.checked ? Tokens.accent : (root.checkbox ? "transparent" : Tokens.borderStrong)
      border.width: root.checkbox && !root.checked ? 1.5 : 0
      border.color: Tokens.borderStrong
      Behavior on color {
        ColorAnimation {
          duration: Motion.fast
        }
      }
    }
    Rectangle {
      visible: !root.checkbox
      width: Tokens.px(14)
      height: width
      radius: width / 2
      y: 2
      x: root.checked ? parent.width - width - 2 : 2
      color: root.checked ? Tokens.textOnAccent : Tokens.text
      Behavior on x {
        NumberAnimation {
          duration: Motion.fast
          easing.type: Easing.OutCubic
        }
      }
    }
    Icon {
      visible: root.checkbox && root.checked
      anchors.centerIn: parent
      name: "check"
      size: Tokens.px(11)
      stroke: 3
      color: Tokens.textOnAccent
    }
  }
  Text {
    id: labelText
    anchors.left: control.right
    anchors.leftMargin: 10
    anchors.right: parent.right
    anchors.verticalCenter: parent.verticalCenter
    text: root.label
    wrapMode: Text.WordWrap
    color: Tokens.text
    font.family: Type.sans
    font.features: Type.features
    font.pixelSize: Type.body.size
  }
  MouseArea {
    anchors.fill: parent
    cursorShape: Qt.PointingHandCursor
    onClicked: {
      root.forceActiveFocus()
      root.toggled()
    }
  }
}
