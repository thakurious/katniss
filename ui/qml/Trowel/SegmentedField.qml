pragma ComponentBehavior: Bound
import QtQuick

// Phase 17.E (component SegmentedControl → `.tw-seg-ctl`): two to five short options, all visible. A 30 px track
// (`window`, 1 px `borderStrong`, `radiusSm`, 2 px padding) of 24 px segments; the chosen one is `accent` with
// `textOnAccent`, and the fill slides to it (Motion.fast). Focused, the chosen segment carries a 2 px `focus` ring.
// It wraps to another line rather than shrinking labels. One Tab stop; the form gives it ← → (Keys on the instance).
Item {
  id: root
  // [{id, label}] (ExtModel.uniqueOptions) and the chosen index (-1: none).
  property var options: []
  property int current: -1
  signal picked(int index)
  activeFocusOnTab: true
  implicitHeight: track.height
  implicitWidth: track.width

  readonly property int segHeight: Tokens.px(24)
  // The label of the segment drawn as chosen (what the offscreen checks read).
  readonly property string shownLabel: current >= 0 && current < options.length ? options[current].label : ""

  Rectangle {
    id: track
    width: Math.min(root.width, flow.implicitWidth + 4)
    height: flow.implicitHeight + 4
    radius: Tokens.radiusSm
    color: Tokens.window
    border.width: 1
    border.color: Tokens.borderStrong

    // The chosen fill, sliding between segments.
    Rectangle {
      // segs.count: re-read once the Repeater has made its segments.
      readonly property Item target: root.current >= 0 && root.current < segs.count ? segs.itemAt(root.current) : null
      visible: target !== null
      x: target ? flow.x + target.x : 0
      y: target ? flow.y + target.y : 0
      width: target ? target.width : 0
      height: root.segHeight
      radius: Tokens.radiusXs
      color: Tokens.accent
      Behavior on x {
        NumberAnimation {
          duration: Motion.fast
          easing.type: Easing.OutCubic
        }
      }
      Behavior on width {
        NumberAnimation {
          duration: Motion.fast
          easing.type: Easing.OutCubic
        }
      }
      // .tw-seg-ctl span.focus: 2 px focus ring around the chosen segment.
      Rectangle {
        visible: root.activeFocus
        anchors.fill: parent
        anchors.margins: -2
        radius: parent.radius + 2
        color: "transparent"
        border.width: 2
        border.color: Tokens.focus
      }
    }

    Flow {
      id: flow
      x: 2
      y: 2
      width: root.width - 4
      spacing: 2
      Repeater {
        id: segs
        model: root.options
        delegate: Item {
          id: seg
          required property var modelData
          required property int index
          readonly property bool on: index === root.current
          width: label.implicitWidth + 20
          height: root.segHeight
          Text {
            id: label
            anchors.centerIn: parent
            text: seg.modelData.label
            color: seg.on ? Tokens.textOnAccent : (mouse.containsMouse ? Tokens.text : Tokens.textSecondary)
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: Type.label.size
            font.weight: Type.label.weight
            Behavior on color {
              ColorAnimation {
                duration: Motion.fast
              }
            }
          }
          MouseArea {
            id: mouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: {
              root.forceActiveFocus()
              root.picked(seg.index)
            }
          }
        }
      }
    }
  }
}
