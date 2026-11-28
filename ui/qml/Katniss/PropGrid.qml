pragma ComponentBehavior: Bound
import QtQuick

// Phase 17.F (component Properties, `.tw-props`): label/value rows at a glance. Labels in a 96–128 px column
// (`label`, `textSecondary`), values in `body` `text` that wrap and never elide, 12 px between the columns, 8 px between
// rows. Items: [{label, value, note?, tone?, mono?}]; a `tone` draws the value as a tag, `note` follows it in 12 px
// `textSecondary`, `mono` sets paths and ids in `code`. Rows with an empty value are left out.
Column {
  id: root
  property var items: []
  spacing: Tokens.px(8)
  readonly property var shown: (root.items || []).filter(function (p) {
    return p && p.value !== undefined && p.value !== null && String(p.value).length > 0
  })
  readonly property real labelWidth: {
    var w = 0
    for (var i = 0; i < root.shown.length; i++)
      w = Math.max(w, metrics.advanceWidth(root.shown[i].label || ""))
    return Math.max(Tokens.px(96), Math.min(Tokens.px(128), Math.ceil(w) + Tokens.px(4)))
  }
  FontMetrics {
    id: metrics
    font.family: Type.label.family
    font.pixelSize: Type.label.size
    font.weight: Type.label.weight
  }

  Repeater {
    model: root.shown
    delegate: Item {
      id: prop
      required property var modelData
      readonly property bool tagged: !!modelData.tone
      width: root.width
      height: Math.max(labelText.implicitHeight, valueFlow.implicitHeight)
      Text {
        id: labelText
        width: root.labelWidth
        text: prop.modelData.label || ""
        // 12 px on the values' 13 px line: one pixel down puts both on one baseline.
        topPadding: Math.round(Type.body.size - Type.label.size)
        wrapMode: Text.Wrap
        color: Tokens.textSecondary
        font.family: Type.label.family
        font.pixelSize: Type.label.size
        font.weight: Type.label.weight
        font.features: Type.features
        lineHeightMode: Text.FixedHeight
        lineHeight: Type.body.lineHeight
      }
      Flow {
        id: valueFlow
        x: root.labelWidth + Tokens.px(12)
        width: prop.width - x
        spacing: Tokens.px(6)
        Item {
          visible: prop.tagged
          width: tag.width
          height: Type.body.lineHeight
          AccessoryChip {
            id: tag
            anchors.verticalCenter: parent.verticalCenter
            text: String(prop.modelData.value)
            tone: prop.modelData.tone || ""
          }
        }
        Text {
          visible: !prop.tagged
          width: Math.min(implicitWidth, valueFlow.width)
          text: String(prop.modelData.value)
          textFormat: Text.PlainText
          wrapMode: prop.modelData.mono ? Text.WrapAnywhere : Text.WrapAtWordBoundaryOrAnywhere
          color: Tokens.text
          font.family: prop.modelData.mono ? Type.mono : Type.body.family
          font.pixelSize: prop.modelData.mono ? Type.code.size : Type.body.size
          font.features: prop.modelData.mono ? ({
              "tnum": 1
            }) : Type.features
          lineHeightMode: Text.FixedHeight
          lineHeight: Type.body.lineHeight
        }
        Text {
          visible: !!prop.modelData.note
          width: Math.min(implicitWidth, valueFlow.width)
          text: prop.modelData.note || ""
          wrapMode: Text.WrapAtWordBoundaryOrAnywhere
          color: prop.modelData.noteTone ? Tokens.tone(prop.modelData.noteTone) : Tokens.textSecondary
          font.family: Type.caption.family
          font.pixelSize: Type.caption.size
          font.features: Type.features
          lineHeightMode: Text.FixedHeight
          lineHeight: Type.body.lineHeight
        }
      }
    }
  }
}
