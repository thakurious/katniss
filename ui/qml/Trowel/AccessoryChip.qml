import QtQuick

// Phase 17.C (component Accessory): a row's tag. 20 px, radiusXs, 11 px medium, the tone on its soft fill; neutral is
// surface2 + textSecondary; `outline` is a 1 px borderStrong edge with no fill. Max 112 px with an ellipsis.
// Protocol v4 tones map: ok → success, warn → warning, blue → info, muted → neutral.
Rectangle {
  id: root
  property string text: ""
  property string tone: ""
  property bool outline: false
  readonly property string mapped: ({
      "ok": "success",
      "warn": "warning",
      "blue": "info",
      "muted": ""
    })[root.tone] !== undefined ? ({
      "ok": "success",
      "warn": "warning",
      "blue": "info",
      "muted": ""
    })[root.tone] : root.tone
  implicitHeight: Tokens.px(20)
  implicitWidth: Math.min(Tokens.px(112), label.implicitWidth + 12)
  radius: Tokens.radiusXs
  color: root.outline ? "transparent" : Tokens.toneSoft(root.mapped)
  border.width: root.outline ? 1 : 0
  border.color: Tokens.borderStrong
  Text {
    id: label
    anchors.verticalCenter: parent.verticalCenter
    x: 6
    width: root.width - 12
    elide: Text.ElideRight
    horizontalAlignment: Text.AlignHCenter
    text: root.text
    color: Tokens.tone(root.mapped)
    font.family: Type.sans
    font.pixelSize: Type.section.size
    font.weight: Font.Medium
    font.features: {
      "tnum": 1
    }
  }
}
