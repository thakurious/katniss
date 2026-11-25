import QtQuick
import "DeskModel.js" as DeskModel

// A process (or app) in the Process Monitor: name and PIDs, then the sorted-by number large and
// the other three small, so a re-sort never hides what the row was showing.
Rectangle {
  id: root
  property var row: ({})
  property string sort: "cpu"
  property bool selected: false
  signal clicked
  signal opened
  implicitHeight: Tokens.rowHeight
  implicitWidth: 314
  radius: Tokens.radiusMd
  color: selected ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : "transparent")

  SelectBar {
    on: root.selected
  }

  readonly property var others: DeskModel.SORTS.filter(function (s) {
    return s !== root.sort
  })

  Rectangle {
    id: tile
    anchors.left: parent.left
    anchors.leftMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    width: 28
    height: 28
    radius: Theme.innerRadius(Theme.panelRadius()) + 1
    color: "transparent"
    KindIcon {
      anchors.centerIn: parent
      kind: (root.row && (root.row.protected || root.row.kill_refused)) ? "lock" : "process"
      side: 15
      color: root.selected ? Tokens.text : Tokens.textSecondary
    }
  }

  Column {
    anchors.left: tile.right
    anchors.leftMargin: 10
    anchors.right: big.left
    anchors.rightMargin: 8
    anchors.verticalCenter: parent.verticalCenter
    spacing: 1
    Text {
      width: parent.width
      text: root.row ? root.row.name || "" : ""
      elide: Text.ElideRight
      color: Tokens.text
      font.family: Type.sans
      font.pixelSize: Type.rowTitle.size
    }
    Text {
      width: parent.width
      text: root.others.map(function (s) {
        return (s === "ram" ? "Mem" : DeskModel.SORT_LABELS[s]) + " " + DeskModel.metric(root.row, s)
      }).join(" · ")
      elide: Text.ElideRight
      color: Tokens.textSecondary
      font.family: Theme.monoFamily
      font.pixelSize: Math.round(Theme.fontBase * 0.8)
    }
  }

  Text {
    id: big
    anchors.right: parent.right
    anchors.rightMargin: 12
    anchors.verticalCenter: parent.verticalCenter
    text: DeskModel.metric(root.row, root.sort)
    color: Tokens.accentText
    font.family: Theme.monoFamily
    font.pixelSize: Type.rowTitle.size
    font.weight: Font.Medium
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
