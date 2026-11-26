import QtQuick

// Phase 17.F (component Callout, `.tw-callout`): a paragraph the reader must not miss. 10 × 12 padding, `radiusSm`,
// the tone's soft fill (neutral: `surface2`), a 16 px tone icon (info, triangle-alert, circle-x), an optional title
// in `subheading`, the text in `body`. One per detail, two at most.
Rectangle {
  id: root
  property string tone: "info"
  property string title: ""
  property string text: ""
  property string icon: ({
      "info": "info",
      "warning": "triangle-alert",
      "danger": "circle-x"
    })[root.tone] || "info"
  implicitHeight: body.implicitHeight + Tokens.px(20)
  radius: Tokens.radiusSm
  color: root.tone === "neutral" || root.tone === "" ? Tokens.surface2 : Tokens.toneSoft(root.tone)

  Icon {
    id: glyph
    x: Tokens.px(12)
    y: Tokens.px(10) + Tokens.px(2)
    name: root.icon
    color: root.tone === "neutral" || root.tone === "" ? Tokens.textSecondary : Tokens.tone(root.tone)
  }
  Column {
    id: body
    x: glyph.x + Tokens.iconSize + Tokens.px(10)
    y: Tokens.px(10)
    width: root.width - x - Tokens.px(12)
    spacing: Tokens.px(2)
    Text {
      visible: root.title.length > 0
      width: parent.width
      text: root.title
      wrapMode: Text.Wrap
      color: Tokens.text
      font.family: Type.subheading.family
      font.pixelSize: Type.subheading.size
      font.weight: Type.subheading.weight
      font.features: Type.features
      lineHeightMode: Text.FixedHeight
      lineHeight: Type.subheading.lineHeight
    }
    Text {
      visible: root.text.length > 0
      width: parent.width
      text: root.text
      wrapMode: Text.Wrap
      color: Tokens.text
      font.family: Type.body.family
      font.pixelSize: Type.body.size
      font.features: Type.features
      lineHeightMode: Text.FixedHeight
      lineHeight: Type.body.lineHeight
    }
  }
}
