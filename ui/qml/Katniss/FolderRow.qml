import QtQuick

// FolderChoices.swift FolderRow, on the design system (Phase 17.F): a 48 px row with a checkbox (16 px, `radiusXs`, a
// check on `accent`), a folder icon, the folder's name and under it the estimate (or why it's skipped, in `warning`).
// A click toggles it.
Item {
  id: root
  property bool checked: true
  property string path: ""
  property string estimate: ""
  property string skip: ""
  property bool busy: false
  signal toggled

  width: parent ? parent.width : 400
  implicitHeight: Tokens.richRowHeight

  readonly property string displayName: {
    var p = String(root.path || "").replace(/\/+$/, "")
    var i = p.lastIndexOf("/")
    var name = i >= 0 ? p.slice(i + 1) : p
    if (name === "" || name === "~")
      return "Home"
    return name
  }

  Rectangle {
    anchors.fill: parent
    radius: Tokens.radiusMd
    color: mouse.containsMouse ? Tokens.surface2 : "transparent"
  }

  MouseArea {
    id: mouse
    anchors.fill: parent
    hoverEnabled: true
    cursorShape: Qt.PointingHandCursor
    onClicked: root.toggled()
  }

  Rectangle {
    id: box
    x: 10
    anchors.verticalCenter: parent.verticalCenter
    width: Tokens.px(16)
    height: width
    radius: Tokens.radiusXs
    color: root.checked ? Tokens.accent : "transparent"
    border.width: root.checked ? 0 : 1.5
    border.color: Tokens.borderStrong
    Icon {
      visible: root.checked
      anchors.centerIn: parent
      name: "check"
      size: Tokens.px(12)
      stroke: 2.2
      color: Tokens.textOnAccent
    }
  }

  Icon {
    id: folder
    anchors.left: box.right
    anchors.leftMargin: 12
    anchors.verticalCenter: parent.verticalCenter
    name: "folder"
    color: Tokens.textSecondary
  }

  Column {
    anchors.left: folder.right
    anchors.leftMargin: 10
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    spacing: 0

    Text {
      width: parent.width
      text: root.displayName
      color: root.checked ? Tokens.text : Tokens.textSecondary
      elide: Text.ElideMiddle
      font.family: Type.sans
      font.pixelSize: Type.rowTitle.size
      font.weight: Type.rowTitle.weight
      font.features: Type.features
      lineHeightMode: Text.FixedHeight
      lineHeight: Type.rowTitle.lineHeight
    }
    Text {
      width: parent.width
      text: root.busy ? "Looking inside…" : (root.skip.length ? root.skip : (root.estimate.length ? root.estimate : root.path))
      color: root.skip.length ? Tokens.warning : Tokens.textSecondary
      elide: Text.ElideMiddle
      Component.onCompleted: Type.apply(this, Type.caption)
    }
  }
}
