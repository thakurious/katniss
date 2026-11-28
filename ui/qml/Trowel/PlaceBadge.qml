import QtQuick

// Where in a file the match is ("p. 3", "02:13"): a tag (component Accessory): 20 px, `radiusXs`, 11 px medium
// tabular `textSecondary` on `surface2`; on a picture (`onImage`) white on a dark scrim.
Rectangle {
  id: root
  property string text: ""
  property bool onImage: false
  visible: text.length > 0
  implicitWidth: label.implicitWidth + 12
  implicitHeight: Tokens.px(20)
  radius: Tokens.radiusXs
  color: onImage ? Qt.rgba(0, 0, 0, 0.6) : Tokens.surface2 // ds-allow: over an image, not a theme surface
  Text {
    id: label
    anchors.centerIn: parent
    text: root.text
    color: root.onImage ? "white" : Tokens.textSecondary
    font.family: Type.sans
    font.pixelSize: Tokens.px(11)
    font.weight: Font.Medium
    font.features: {
      "tnum": 1
    }
  }
}
