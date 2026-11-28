pragma ComponentBehavior: Bound
import QtQuick

// Component Properties (`.tw-props`) for an extension's preview `properties` and the v5 `properties` block: labels in a
// 96-128 px column, values that wrap (never elide), a tone drawn as a tag, a note after it in 12 px.
// items: [{label, value, tone?, note?}].
Column {
  id: root
  property var items: []
  spacing: Tokens.px(8)

  readonly property real labelWidth: {
    var w = 0
    for (var i = 0; i < (root.items || []).length; i++)
      w = Math.max(w, labelMetrics.advanceWidth(root.items[i].label || ""))
    return Math.max(Tokens.px(96), Math.min(Tokens.px(128), Math.ceil(w) + Tokens.px(4)))
  }

  // The design system's tag tones by the protocol's names (ok, warn, blue, muted, …).
  function toneName(t) {
    return ({
        "ok": "success",
        "warn": "warning",
        "blue": "info",
        "accent": "accent",
        "danger": "danger",
        "success": "success",
        "warning": "warning",
        "info": "info"
      })[t] || ""
  }

  FontMetrics {
    id: labelMetrics
    font.family: Type.label.family
    font.pixelSize: Type.label.size
    font.weight: Type.label.weight
  }

  Repeater {
    model: root.items || []
    delegate: Item {
      id: propRow
      required property var modelData
      readonly property string tone: root.toneName(propRow.modelData.tone || "")
      readonly property bool tagged: !!modelData.tone
      readonly property string value: propRow.modelData.value === undefined || propRow.modelData.value === null ? "" : String(propRow.modelData.value)
      width: root.width
      height: Math.max(labelText.implicitHeight, valueFlow.implicitHeight)
      Text {
        id: labelText
        width: root.labelWidth
        text: propRow.modelData.label || ""
        textFormat: Text.PlainText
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
        width: propRow.width - x
        spacing: Tokens.px(6)
        // A tag: 20 px, the tone's soft fill and colour (component Accessory).
        Rectangle {
          visible: propRow.tagged
          width: Math.min(tagText.implicitWidth + Tokens.px(12), valueFlow.width)
          height: Type.body.lineHeight
          color: "transparent"
          Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            height: Tokens.px(20)
            radius: Tokens.radiusXs
            color: Tokens.toneSoft(propRow.tone)
            Text {
              id: tagText
              anchors.centerIn: parent
              width: Math.min(implicitWidth, valueFlow.width - Tokens.px(12))
              elide: Text.ElideRight
              text: propRow.value
              textFormat: Text.PlainText
              color: Tokens.tone(propRow.tone)
              font.family: Type.sans
              font.pixelSize: Tokens.px(11)
              font.weight: Font.Medium
              font.features: Type.features
            }
          }
        }
        Text {
          visible: !propRow.tagged
          width: Math.min(implicitWidth, valueFlow.width)
          text: propRow.value
          textFormat: Text.PlainText
          wrapMode: Text.WrapAtWordBoundaryOrAnywhere
          color: Tokens.text
          font.family: Type.body.family
          font.pixelSize: Type.body.size
          font.features: Type.features
          lineHeightMode: Text.FixedHeight
          lineHeight: Type.body.lineHeight
        }
        Text {
          visible: !!propRow.modelData.note
          width: Math.min(implicitWidth, valueFlow.width)
          text: propRow.modelData.note || ""
          textFormat: Text.PlainText
          wrapMode: Text.WrapAtWordBoundaryOrAnywhere
          color: Tokens.textSecondary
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
