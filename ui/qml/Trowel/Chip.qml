import QtQuick

// A small clickable chip (copy chips, "Open in browser"): 24 px, radiusSm, surface2 with a 1 px borderStrong edge,
// 12 px medium text (design system: Button, secondary, at chip size). Hover is the `selected` fill.
Rectangle {
  id: root
  property string label: ""
  property bool mono: false
  signal activated
  implicitWidth: text.implicitWidth + 20
  implicitHeight: Tokens.px(24)
  radius: Tokens.radiusSm
  color: hover.hovered ? Tokens.selected : Tokens.surface2
  border.width: 1
  border.color: Tokens.borderStrong

  Text {
    id: text
    anchors.centerIn: parent
    text: root.label
    color: Tokens.text
    font.family: root.mono ? Type.mono : Type.sans
    font.pixelSize: Type.label.size
    font.weight: Font.Medium
    font.features: root.mono ? ({}) : Type.features
  }

  HoverHandler {
    id: hover
  }

  MouseArea {
    anchors.fill: parent
    cursorShape: Qt.PointingHandCursor
    onClicked: root.activated()
  }
}
