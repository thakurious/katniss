pragma ComponentBehavior: Bound
import QtQuick

// Protocol v5 (17.G, component AskAnswer `.tw-thinking`): the line above an answer. While the extension works and no
// text has arrived (`phase: "active"`) a 16 px spinner and the status words with a shimmer running through them
// (`.tw-shimmer`, 1.6 s); once text arrives (`"done"`) it collapses to a caption with a check ("Read 12 notes in 2.1 s").
// 12/16, text-secondary, 8 px gap. Reduce Motion: no shimmer, the words in text-secondary.
Item {
  id: root
  property string phase: "none"
  property string text: ""
  readonly property bool active: root.phase === "active"
  visible: root.phase !== "none" && root.text.length > 0
  implicitWidth: line.implicitWidth
  implicitHeight: Tokens.px(16)

  function mix(a, b, t) {
    return Qt.rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, 1)
  }

  Row {
    id: line
    spacing: Tokens.px(8)
    anchors.verticalCenter: parent.verticalCenter
    Item {
      width: Tokens.iconSize
      height: Tokens.iconSize
      anchors.verticalCenter: parent.verticalCenter
      Spinner {
        anchors.centerIn: parent
        visible: root.active
        running: visible
        size: Tokens.px(14)
        color: Tokens.textSecondary
      }
      Icon {
        anchors.centerIn: parent
        visible: !root.active
        name: "check"
        size: Tokens.px(14)
        color: Tokens.textSecondary
      }
    }
    Item {
      id: words
      width: base.implicitWidth
      height: Tokens.px(16)
      anchors.verticalCenter: parent.verticalCenter
      readonly property bool shimmer: root.active && !Motion.reduceMotion
      Text {
        id: base
        anchors.verticalCenter: parent.verticalCenter
        text: root.text
        textFormat: Text.PlainText
        color: words.shimmer ? Tokens.textTertiary : Tokens.textSecondary
        font.family: Type.caption.family
        font.pixelSize: Type.caption.size
        font.features: Type.features
      }
      // The shimmer: three nested windows over the words, each showing them a step brighter, sliding across. Three
      // steps of the gradient tertiary → text → tertiary, without a shader.
      Item {
        id: band
        visible: words.shimmer
        readonly property real span: Math.max(Tokens.px(60), base.implicitWidth * 0.5)
        property real center: -band.span
        anchors.fill: parent
        NumberAnimation on center {
          running: words.shimmer && root.visible
          loops: Animation.Infinite
          from: -band.span / 2
          to: base.implicitWidth + band.span / 2
          duration: Motion.loopThinking
        }
        Repeater {
          model: 3
          delegate: Item {
            id: win
            required property int index
            readonly property real w: band.span * (3 - win.index) / 3
            x: band.center - w / 2
            width: w
            height: parent.height
            clip: true
            Text {
              x: -win.x
              anchors.verticalCenter: parent.verticalCenter
              text: root.text
              textFormat: Text.PlainText
              color: root.mix(Tokens.textTertiary, Tokens.text, (win.index + 1) / 3)
              font: base.font
            }
          }
        }
      }
    }
  }
}
