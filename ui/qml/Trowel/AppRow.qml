import QtQuick
import Quickshell

// Phase 17.C (component ListItem): an application, command or snippet in the merged list. One 36 px line: the 20 px app
// icon (radius 5) or a line icon, the name, the generic name inline, and on the right only a real value (a toggle's
// On/Off, a snippet's keyword). No "N actions" or "Command" badges: the action panel lists actions, the section says kind.
Item {
  id: root
  property var row: ({})
  property bool selected: false
  signal clicked
  signal opened
  implicitHeight: Tokens.rowHeight
  implicitWidth: Tokens.listWidth

  // The daemon resolves the icon file; the theme lookup is the fallback for an Icon= it missed.
  readonly property string iconSource: {
    var r = root.row || {}
    if (r.icon && String(r.icon).length)
      return "file://" + r.icon
    if (r.iconName && String(r.iconName).length)
      return Quickshell.iconPath(r.iconName, true)
    return ""
  }
  readonly property string subtitle: {
    var r = root.row || {}
    return r.generic || r.comment || r.subtitle || ""
  }
  readonly property string value: (root.row && root.row.accessory) ? String(root.row.accessory) : ""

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
    Image {
      id: icon
      anchors.fill: parent
      source: root.iconSource
      sourceSize.width: 40
      sourceSize.height: 40
      asynchronous: true
      cache: true
      smooth: true
      mipmap: true
      fillMode: Image.PreserveAspectFit
      visible: status === Image.Ready
    }
    // Omarchy's menu rows carry its Nerd Font glyph (D35).
    Text {
      id: glyphText
      anchors.centerIn: parent
      visible: icon.status !== Image.Ready && text.length > 0
      text: (root.row && root.row.textGlyph) ? root.row.textGlyph : ""
      color: Tokens.textSecondary
      font.family: Theme.monoFamily
      font.pixelSize: Tokens.px(15)
    }
    Icon {
      anchors.centerIn: parent
      visible: icon.status !== Image.Ready && !glyphText.visible
      name: (root.row && root.row.glyph) ? root.row.glyph : "app"
      color: root.selected ? Tokens.text : Tokens.textSecondary
    }
  }

  Item {
    id: textBox
    anchors.left: lead.right
    anchors.leftMargin: 10
    anchors.right: tag.visible ? tag.left : parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    height: nameText.implicitHeight
    Text {
      id: nameText
      width: Math.min(implicitWidth, textBox.width)
      text: (root.row && root.row.name) ? root.row.name : ""
      elide: Text.ElideRight
      color: Tokens.text
      font.family: Type.sans
      font.pixelSize: Type.rowTitle.size
      font.weight: Type.rowTitle.weight
      font.features: Type.features
    }
    Text {
      readonly property real room: textBox.width - nameText.width - 8
      visible: root.subtitle.length > 0 && room >= Tokens.px(56)
      x: nameText.width + 8
      width: Math.max(0, room)
      anchors.baseline: nameText.baseline
      text: root.subtitle
      elide: Text.ElideRight
      color: Tokens.textSecondary
      font.family: Type.sans
      font.pixelSize: Type.body.size
      font.features: Type.features
    }
  }

  AccessoryChip {
    id: tag
    visible: root.value.length > 0
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    text: root.value
    tone: root.value === "On" ? "accent" : ""
    outline: root.row && root.row.rowType === "snippet"
  }

  MouseArea {
    id: rowMouse
    anchors.fill: parent
    hoverEnabled: true
    onClicked: root.clicked()
    onDoubleClicked: root.opened()
  }
}
