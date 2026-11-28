import QtQuick

// Phase 17.B (component ScopeTabs): one text tab in the 36 px scope strip. Selected: the neutral `selected` fill and
// full text; others secondary; an empty scope reads tertiary but stays reachable. The count follows the label.
Rectangle {
  id: root
  property string label: ""
  property var count: undefined
  property bool on: false
  property bool dim: false
  signal clicked
  implicitHeight: Tokens.px(26)
  implicitWidth: tabRow.implicitWidth + 20
  radius: Tokens.radiusSm
  color: root.on ? Tokens.selected : (tabMouse.containsMouse ? Tokens.surface2 : "transparent")
  Behavior on color {
    ColorAnimation {
      duration: Motion.fast
    }
  }
  Row {
    id: tabRow
    anchors.centerIn: parent
    spacing: 6
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: root.label
      color: root.on ? Tokens.text : (root.dim ? Tokens.textTertiary : Tokens.textSecondary)
      Component.onCompleted: Type.apply(this, Type.label)
    }
    Text {
      visible: root.count !== undefined && root.count !== null && root.count !== ""
      anchors.verticalCenter: parent.verticalCenter
      text: visible ? String(root.count) : ""
      color: root.on ? Tokens.textSecondary : Tokens.textTertiary
      font.family: Type.sans
      font.pixelSize: Type.section.size
      font.features: {
        "tnum": 1
      }
    }
  }
  MouseArea {
    id: tabMouse
    anchors.fill: parent
    hoverEnabled: true
    onClicked: root.clicked()
  }
}
