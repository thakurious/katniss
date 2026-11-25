import QtQuick

// Phase 17.F (`.tw-dtitle` + `.tw-dsub`): the top of a detail. The title in `titleLg` (wraps, never elides unless
// `titleLines` caps it), then 4 px under it a meta line in 12 px `textSecondary` with tags after it, wrapping.
Column {
  id: root
  property string title: ""
  property string subtitle: ""
  property bool monoSubtitle: false
  // [{text, tone, outline}] drawn as Accessory tags after the subtitle.
  property var tags: []
  property int titleLines: 3
  spacing: Tokens.px(4)

  Text {
    width: parent.width
    visible: root.title.length > 0
    text: root.title
    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
    maximumLineCount: root.titleLines
    elide: Text.ElideRight
    color: Tokens.text
    font.family: Type.titleLg.family
    font.pixelSize: Type.titleLg.size
    font.weight: Type.titleLg.weight
    font.letterSpacing: Type.titleLg.tracking * Type.titleLg.size
    font.features: Type.features
    lineHeightMode: Text.FixedHeight
    lineHeight: Type.titleLg.lineHeight
  }

  Flow {
    id: sub
    width: parent.width
    visible: root.subtitle.length > 0 || (root.tags || []).length > 0
    spacing: Tokens.px(6)
    Text {
      visible: root.subtitle.length > 0
      width: Math.min(implicitWidth, sub.width)
      height: Math.max(implicitHeight, Tokens.px(20))
      verticalAlignment: Text.AlignVCenter
      text: root.subtitle
      wrapMode: Text.WrapAtWordBoundaryOrAnywhere
      color: Tokens.textSecondary
      font.family: root.monoSubtitle ? Type.mono : Type.sans
      font.pixelSize: Type.caption.size
      font.features: root.monoSubtitle ? ({}) : Type.features
    }
    Repeater {
      model: root.tags || []
      delegate: AccessoryChip {
        required property var modelData
        text: modelData.text || ""
        tone: modelData.tone || ""
        outline: !!modelData.outline
      }
    }
  }
}
