import QtQuick
import QtQuick.Controls

// Phase 17.F (`.tw-detail-scroll`): the content of the detail card that ViewBase draws (inset 6 px, 4 on the list side,
// `surface1`, `radiusMd`). 16 × 20 padding, children stacked 12 px apart, scrolling on its own with the 4 px
// `borderStrong` thumb. A change of `swapKey` brings the new content in (03-motion → Detail swap: opacity 0 → 1 and
// y 4 → 0, fast, ease-out) and scrolls back to the top.
Item {
  id: root
  default property alias content: col.data
  property alias spacing: col.spacing
  property var swapKey: null
  readonly property alias flickable: flick
  readonly property real contentWidth: col.width
  // The height the content can take without scrolling.
  readonly property real viewHeight: flick.height - Tokens.px(32)
  readonly property int padX: Tokens.px(20)
  readonly property int padY: Tokens.px(16)

  Flickable {
    id: flick
    anchors.fill: parent
    anchors.topMargin: 6
    anchors.leftMargin: 4
    anchors.rightMargin: 6
    anchors.bottomMargin: 6
    contentWidth: width
    contentHeight: col.implicitHeight + root.padY * 2
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar {
      id: vbar
      policy: ScrollBar.AsNeeded
      visible: vbar.size < 1
      implicitWidth: Tokens.px(8)
      padding: 2
      contentItem: Rectangle {
        implicitWidth: Tokens.px(4)
        radius: width / 2
        color: Tokens.borderStrong
        opacity: vbar.active || vbar.hovered ? 1 : 0.45
      }
      background: Item {}
    }

    Column {
      id: col
      x: root.padX
      y: root.padY
      width: flick.width - root.padX * 2
      spacing: Tokens.px(12)
    }
  }

  onSwapKeyChanged: {
    flick.contentY = 0
    if (!Motion.reduceMotion)
      swap.restart()
  }
  ParallelAnimation {
    id: swap
    NumberAnimation {
      target: col
      property: "opacity"
      from: 0
      to: 1
      duration: Motion.fast
      easing.type: Easing.Bezier
      easing.bezierCurve: Motion.easeOut
    }
    NumberAnimation {
      target: col
      property: "y"
      from: root.padY + 4
      to: root.padY
      duration: Motion.fast
      easing.type: Easing.Bezier
      easing.bezierCurve: Motion.easeOut
    }
  }
}
