import QtQuick

// The calculator and converter answer in search (component CalcCard, `.tw-calc`): full width above the list, inset
// 6 px, `surface1` (selected: `selected`), `radiusMd`, 14 × 20 padding. Three columns 16 px apart: the expression on
// the left in 24/32 mono `textSecondary`, "=" (or "≈") centred in `textTertiary`, the result on the right in `text`
// with its kind caption. The result crossfades when it changes.
Rectangle {
  id: root
  property var result: null
  property bool selected: true
  signal clicked
  signal opened
  implicitHeight: Tokens.px(14) * 2 + Tokens.px(32) + 2 + Tokens.px(16)
  radius: Tokens.radiusMd
  color: selected ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : Tokens.surface1)

  readonly property string expr: (result && result.pretty_expr) ? result.pretty_expr : ((result && result.expr) ? result.expr : "")
  readonly property string display: (result && result.display) ? result.display : ""
  readonly property string caption: {
    if (!result)
      return ""
    switch (result.kind) {
    case "unit":
      return "Conversion"
    case "base":
      return "Number base"
    case "date":
      return "Date"
    case "duration":
      return "Duration"
    case "currency":
      return "Currency"
    default:
      return "Math"
    }
  }

  // `.tw-calc .v`: mono 24/32, medium, tabular.
  component Value: Text {
    textFormat: Text.PlainText
    font.family: Type.mono
    font.pixelSize: Tokens.px(24)
    font.weight: Font.Medium
    font.features: {
      "tnum": 1
    }
    lineHeightMode: Text.FixedHeight
    lineHeight: Tokens.px(32)
  }

  Item {
    id: grid
    anchors.fill: parent
    anchors.leftMargin: Tokens.px(20)
    anchors.rightMargin: Tokens.px(20)
    anchors.topMargin: Tokens.px(14)
    anchors.bottomMargin: Tokens.px(14)
    readonly property real side: (width - eq.width - Tokens.px(16) * 2) / 2

    Value {
      id: exprText
      anchors.left: parent.left
      anchors.verticalCenter: parent.verticalCenter
      width: grid.side
      text: root.expr
      color: Tokens.textSecondary
      elide: Text.ElideRight
    }
    Text {
      id: eq
      anchors.centerIn: parent
      text: (root.result && root.result.approx) ? "≈" : "="
      color: Tokens.textTertiary
      font.family: Type.mono
      font.pixelSize: Tokens.px(24)
    }
    Column {
      id: answer
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      width: grid.side
      spacing: 2
      Value {
        width: parent.width
        horizontalAlignment: Text.AlignRight
        text: root.display
        color: Tokens.text
        elide: Text.ElideLeft
      }
      Text {
        width: parent.width
        horizontalAlignment: Text.AlignRight
        text: root.caption
        color: Tokens.textSecondary
        font.family: Type.sans
        font.pixelSize: Tokens.px(11)
        font.features: Type.features
        lineHeightMode: Text.FixedHeight
        lineHeight: Tokens.px(16)
      }
    }
  }

  onDisplayChanged: if (!Motion.reduceMotion)
    swap.restart()
  NumberAnimation {
    id: swap
    target: answer
    property: "opacity"
    from: 0.35
    to: 1
    duration: Motion.fast
    easing.type: Easing.Bezier
    easing.bezierCurve: Motion.easeStandard
  }

  MouseArea {
    id: mouse
    anchors.fill: parent
    hoverEnabled: true
    onClicked: root.clicked()
    onDoubleClicked: root.opened()
  }
}
