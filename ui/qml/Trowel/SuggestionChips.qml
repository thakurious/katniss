pragma ComponentBehavior: Bound
import QtQuick

// Protocol v5 (17.G, component AskAnswer `.tw-suggest`): up to three follow-up questions under an answer. 26 px chips,
// 10 px padding, radius-sm, a 1 px border-strong ring, 12 px text-secondary with a sparkles icon, 6 px apart. A chip is
// a Tab stop in the reading zone; ↵ or a click sends `ext_action {action_id: "suggest:I"}` (`activated(i)`).
Flow {
  id: root
  property var items: []
  property int focusedIndex: -1
  signal activated(int index)
  spacing: Tokens.px(6)

  Repeater {
    model: (root.items || []).slice(0, 3)
    delegate: Rectangle {
      id: chip
      required property var modelData
      required property int index
      readonly property string stopKind: "suggest"
      readonly property int stopIndex: chip.index
      width: Math.min(Tokens.px(13) + Tokens.px(6) + label.implicitWidth + Tokens.px(20), root.width)
      height: Tokens.px(26)
      radius: Tokens.radiusSm
      color: root.focusedIndex === chip.index ? Tokens.selected : (hover.hovered ? Tokens.surface2 : "transparent")
      border.width: 1
      border.color: Tokens.borderStrong
      Row {
        id: row
        x: Tokens.px(10)
        anchors.verticalCenter: parent.verticalCenter
        spacing: Tokens.px(6)
        Icon {
          anchors.verticalCenter: parent.verticalCenter
          name: "sparkles"
          size: Tokens.px(13)
          color: Tokens.textSecondary
        }
        Text {
          id: label
          anchors.verticalCenter: parent.verticalCenter
          width: Math.min(implicitWidth, root.width - Tokens.px(39))
          text: String(chip.modelData)
          textFormat: Text.PlainText
          elide: Text.ElideRight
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
        onTapped: root.activated(chip.index)
      }
    }
  }
}
