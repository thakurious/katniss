import QtQuick
import "ListMerge.js" as ListMerge

// Phase 17.C (component ListItem; Trowel views → Clipboard): one 36 px line: the kind icon, a 20 px thumbnail or a
// 14 px colour swatch, the clip's first line, and on the right the age (or a one-time code's countdown) and a pin.
// The source app and the domain live in the detail.
Item {
  id: root
  property var row: ({})
  property bool selected: false
  // Seconds; the panel ticks it so "2 m ago" stays true while it is open.
  property real now: Date.now() / 1000
  signal clicked
  signal opened
  implicitHeight: Tokens.rowHeight
  implicitWidth: Tokens.listWidth

  readonly property string kind: (row && row.kind) ? row.kind : "text"
  readonly property string thumb: (row && row.thumb) ? String(row.thumb) : ""
  readonly property string age: {
    var r = root.row || {}
    if (r.expiresAt) {
      // A one-time code (D38): it leaves history by itself.
      const left = Math.max(0, Math.round(r.expiresAt - root.now))
      return Math.floor(left / 60) + ":" + (left % 60 < 10 ? "0" : "") + (left % 60)
    }
    return r.lastUsed ? ListMerge.ago(r.lastUsed, root.now).replace(/ ago$/, "") : ""
  }

  Rectangle {
    anchors.fill: parent
    radius: Tokens.radiusMd
    color: root.selected ? Tokens.selected : (rowMouse.containsMouse ? Tokens.surface2 : "transparent")
  }

  Item {
    id: lead
    anchors.left: parent.left
    anchors.leftMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    width: Tokens.rowIconSize
    height: Tokens.rowIconSize
    Icon {
      anchors.centerIn: parent
      name: ({
          "text": "text",
          "code": "code",
          "html": "code",
          "link": "link",
          "image": "image",
          "files": "copy",
          "color": "palette"
        })[root.kind] || "clipboard"
      visible: root.kind !== "color" && thumbImg.status !== Image.Ready
      color: root.selected ? Tokens.text : Tokens.textSecondary
    }
    Rectangle {
      anchors.centerIn: parent
      visible: root.kind === "color"
      width: Tokens.px(14)
      height: width
      radius: Tokens.radiusXs
      color: (root.row && root.row.color) ? root.row.color : "transparent"
      border.width: 1
      border.color: Tokens.borderStrong
    }
    Image {
      id: thumbImg
      anchors.fill: parent
      source: root.thumb.length ? "file://" + root.thumb : ""
      sourceSize.width: 40
      sourceSize.height: 40
      asynchronous: true
      cache: true
      fillMode: Image.PreserveAspectCrop
      visible: status === Image.Ready
    }
  }

  Text {
    anchors.left: lead.right
    anchors.leftMargin: 10
    anchors.right: meta.left
    anchors.rightMargin: 8
    anchors.verticalCenter: parent.verticalCenter
    text: (root.row && root.row.title) ? root.row.title : ""
    // A right-to-left title stays flush left like its neighbours.
    horizontalAlignment: Text.AlignLeft
    color: Tokens.text
    font.family: root.kind === "code" ? Type.mono : Type.sans
    font.pixelSize: root.kind === "code" ? Type.code.size : Type.rowTitle.size
    font.weight: root.kind === "code" ? Font.Normal : Type.rowTitle.weight
    elide: Text.ElideRight
    maximumLineCount: 1
    textFormat: Text.PlainText
  }

  Row {
    id: meta
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    spacing: 6
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: root.age
      color: (root.row && root.row.expiresAt) ? Tokens.warning : Tokens.textTertiary
      font.family: Type.sans
      font.pixelSize: Type.caption.size
      font.features: {
        "tnum": 1
      }
    }
    Icon {
      visible: (root.row && root.row.pinned) === true
      anchors.verticalCenter: parent.verticalCenter
      name: "pin"
      size: Tokens.px(14)
      color: Tokens.textTertiary
    }
  }

  MouseArea {
    id: rowMouse
    anchors.fill: parent
    hoverEnabled: true
    onClicked: root.clicked()
    onDoubleClicked: root.opened()
  }
}
