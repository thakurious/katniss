import QtQuick

// A problem above the list that needs the reader (the daemon is down): a `danger` callout (`.tw-callout`) with its
// icon, the text in `body`, and an optional action on the right in `accentText` ("Start").
Rectangle {
  id: root
  property string text: ""
  property string action: ""
  signal actionClicked
  implicitHeight: Math.max(Tokens.px(36), label.implicitHeight + Tokens.px(20))
  implicitWidth: Tokens.listWidth
  radius: Tokens.radiusSm
  color: Tokens.dangerSoft

  Icon {
    id: glyph
    x: Tokens.px(12)
    anchors.verticalCenter: parent.verticalCenter
    name: "circle-alert"
    color: Tokens.danger
  }
  Text {
    id: label
    anchors.left: glyph.right
    anchors.leftMargin: Tokens.px(10)
    anchors.right: act.visible ? act.left : parent.right
    anchors.rightMargin: Tokens.px(12)
    anchors.verticalCenter: parent.verticalCenter
    text: root.text
    color: Tokens.text
    wrapMode: Text.WordWrap
    font.family: Type.body.family
    font.pixelSize: Type.body.size
    font.features: Type.features
  }
  Rectangle {
    id: act
    visible: root.action.length > 0
    anchors.right: parent.right
    anchors.rightMargin: Tokens.px(6)
    anchors.verticalCenter: parent.verticalCenter
    width: actText.implicitWidth + Tokens.px(16)
    height: Tokens.px(26)
    radius: Tokens.radiusSm
    color: actMouse.containsMouse ? Tokens.surface2 : "transparent"
    Text {
      id: actText
      anchors.centerIn: parent
      text: root.action
      color: Tokens.accentText
      font.family: Type.label.family
      font.pixelSize: Type.label.size
      font.weight: Font.DemiBold
      font.features: Type.features
    }
    MouseArea {
      id: actMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.actionClicked()
    }
  }
}
