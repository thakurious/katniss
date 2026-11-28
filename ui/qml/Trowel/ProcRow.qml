import QtQuick
import "DeskModel.js" as DeskModel

// A process (or app) in the Process Monitor (05-views-trowel → Process Monitor, Rows): the process icon (a lock for a
// protected one), the name, how many processes inline, and the sorted-by metric on the right in `numeric`.
// The other metrics are in the detail.
Rectangle {
  id: root
  property var row: ({})
  property string sort: "cpu"
  property bool selected: false
  signal clicked
  signal opened
  implicitHeight: Tokens.rowHeight
  implicitWidth: Tokens.listWidth
  radius: Tokens.radiusMd
  color: selected ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : "transparent")

  readonly property int count: root.row && root.row.pids ? root.row.pids.length : 0

  Icon {
    id: lead
    anchors.left: parent.left
    anchors.leftMargin: 10 + (Tokens.rowIconSize - Tokens.iconSize) / 2
    anchors.verticalCenter: parent.verticalCenter
    name: (root.row && (root.row.protected || root.row.kill_refused)) ? "lock" : "activity"
    color: root.selected ? Tokens.text : Tokens.textSecondary
  }

  Item {
    id: textBox
    anchors.left: parent.left
    anchors.leftMargin: 10 + Tokens.rowIconSize + 10
    anchors.right: big.left
    anchors.rightMargin: 8
    anchors.verticalCenter: parent.verticalCenter
    height: title.implicitHeight
    Text {
      id: title
      width: Math.min(implicitWidth, textBox.width)
      text: root.row ? root.row.name || "" : ""
      elide: Text.ElideRight
      color: Tokens.text
      font.family: Type.rowTitle.family
      font.pixelSize: Type.rowTitle.size
      font.weight: Type.rowTitle.weight
      font.features: Type.features
    }
    Text {
      readonly property real room: textBox.width - title.width - 8
      visible: root.count > 1 && room >= Tokens.px(56)
      x: title.width + 8
      width: Math.max(0, room)
      anchors.baseline: title.baseline
      text: root.count + " processes"
      elide: Text.ElideRight
      color: Tokens.textSecondary
      font.family: Type.body.family
      font.pixelSize: Type.body.size
      font.features: Type.features
    }
  }

  Text {
    id: big
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    text: DeskModel.metric(root.row, root.sort)
    color: Tokens.textSecondary
    font.family: Type.numeric.family
    font.pixelSize: Type.numeric.size
    font.weight: Type.numeric.weight
    font.features: {
      "tnum": 1
    }
  }

  MouseArea {
    id: mouse
    anchors.fill: parent
    hoverEnabled: true
    onClicked: root.clicked()
    onDoubleClicked: root.opened()
  }
}
