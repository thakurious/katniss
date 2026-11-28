pragma ComponentBehavior: Bound
import QtQuick

// Protocol v5 (17.G, component Sources `.tw-sources`): what an answer cited, under it. 32 px rows 2 px apart: the
// citation chip (16 px, accent-soft, accent-text 10 px semibold digits), the title on one line, the meta (kind · day)
// in 12 px text-secondary. A row is a Tab stop in the reading zone (`stopKind`); ↵ or a click opens it
// (`activated(n)`; the pane sends `ext_action {action_id: "source:N"}`). `focusedN` paints the reading focus.
Column {
  id: root
  property var items: []
  property int focusedN: -1
  signal activated(int n)
  spacing: 2

  Repeater {
    model: root.items || []
    delegate: Rectangle {
      id: src
      required property var modelData
      required property int index
      readonly property int n: modelData.n !== undefined ? Number(modelData.n) : index + 1
      // The reading zone walks these (ExtPane.collectStops).
      readonly property string stopKind: "source"
      readonly property int stopN: src.n
      width: root.width
      height: Tokens.px(32)
      radius: Tokens.radiusMd
      color: root.focusedN === src.n ? Tokens.selected : (hover.hovered ? Tokens.surface2 : "transparent")
      Row {
        x: Tokens.px(8)
        width: parent.width - Tokens.px(16)
        anchors.verticalCenter: parent.verticalCenter
        spacing: Tokens.px(10)
        Rectangle {
          anchors.verticalCenter: parent.verticalCenter
          width: Math.max(Tokens.px(16), num.implicitWidth + Tokens.px(8))
          height: Tokens.px(16)
          radius: Tokens.radiusXs
          color: Tokens.accentSoft
          Text {
            id: num
            anchors.centerIn: parent
            text: String(src.n)
            color: Tokens.accentText
            font.family: Type.sans
            font.pixelSize: Tokens.px(10)
            font.weight: Font.DemiBold
            font.features: ({
                "tnum": 1
              })
          }
        }
        Text {
          id: title
          anchors.verticalCenter: parent.verticalCenter
          width: Math.max(0, parent.width - Tokens.px(16) - meta.implicitWidth - Tokens.px(20))
          text: src.modelData.title || ""
          textFormat: Text.PlainText
          elide: Text.ElideRight
          maximumLineCount: 1
          color: Tokens.text
          font.family: Type.body.family
          font.pixelSize: Type.body.size
          font.features: Type.features
        }
        Text {
          id: meta
          anchors.verticalCenter: parent.verticalCenter
          text: src.modelData.meta || ""
          textFormat: Text.PlainText
          color: Tokens.textSecondary
          font.family: Type.caption.family
          font.pixelSize: Type.caption.size
          font.features: Type.features
        }
      }
      HoverHandler {
        id: hover
        cursorShape: Qt.PointingHandCursor
      }
      TapHandler {
        onTapped: root.activated(src.n)
      }
    }
  }
}
