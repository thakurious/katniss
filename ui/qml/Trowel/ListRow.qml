import QtQuick

// A row in the Phase 9 views (Timer, Snippets, Omarchy Commands, themes): AppRow's 46 px frame,
// a glyph tile, title over an optional subtitle, and an accessory on the right (Raycast's list
// accessory: a countdown, a keyword, "Current").
Rectangle {
  id: root
  property string glyph: "doc"
  // A Nerd Font glyph (Omarchy's menu icons, D35) instead of the KindIcon.
  property string textGlyph: ""
  property string title: ""
  property string subtitle: ""
  property string accessory: ""
  property bool accent: false
  // ok, warn, danger or muted (an extension row's accessory tone).
  property string tone: ""
  property bool mono: false
  // Phase 14: several capsules on the right, `[{text, tone}]` (replaces `accessory` when present).
  property var accessories: []
  // A todo's circle is drawn bare, without the glyph tile.
  readonly property bool bare: root.glyph === "circle" || root.glyph === "checkcircle"
  property bool selected: false
  signal clicked
  signal opened
  implicitHeight: 46
  implicitWidth: 314
  radius: Theme.innerRadius(Theme.panelRadius()) || 8
  color: selected ? Theme.selectedFill : (mouse.containsMouse ? Theme.hoverFill : "transparent")

  SelectBar {
    on: root.selected
  }

  // A todo's box: a ring, or a filled disc with a tick. Drawn with rectangles, not a Shape: a Shape
  // can paint outside its list's clip, which showed the box of a row that was scrolled out of sight.
  Rectangle {
    id: bareIcon
    visible: root.bare
    anchors.left: parent.left
    anchors.leftMargin: 13
    anchors.verticalCenter: parent.verticalCenter
    width: 18
    height: 18
    radius: 9
    color: root.glyph === "checkcircle" ? Theme.tone("ok") : "transparent"
    border.width: root.glyph === "checkcircle" ? 0 : 1.5
    border.color: root.selected ? Theme.accentText : Theme.secondary
    Text {
      visible: root.glyph === "checkcircle"
      anchors.centerIn: parent
      text: "✓"
      color: Theme.background
      font.pixelSize: 12
      font.weight: Font.Bold
    }
  }

  Rectangle {
    id: tile
    visible: !root.bare
    anchors.left: parent.left
    anchors.leftMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    width: 28
    height: 28
    radius: Theme.innerRadius(Theme.panelRadius()) + 1
    color: root.selected ? Theme.alpha(Theme.accent, 0.22) : Theme.keycapFill
    KindIcon {
      anchors.centerIn: parent
      visible: root.textGlyph.length === 0
      kind: root.glyph
      side: 16
      color: root.selected ? Theme.accentText : Theme.secondary
    }
    Text {
      anchors.centerIn: parent
      visible: root.textGlyph.length > 0
      text: root.textGlyph
      color: root.selected ? Theme.accentText : Theme.secondary
      font.family: Theme.monoFamily
      font.pixelSize: 15
    }
  }

  Column {
    anchors.left: root.bare ? bareIcon.right : tile.right
    anchors.leftMargin: root.bare ? 11 : 10
    anchors.right: root.accessories.length ? chips.left : value.left
    anchors.rightMargin: 8
    anchors.verticalCenter: parent.verticalCenter
    spacing: 1
    Text {
      width: parent.width
      text: root.title
      elide: Text.ElideRight
      horizontalAlignment: Text.AlignLeft
      color: Theme.foreground
      font.family: Theme.fontFamily
      font.pixelSize: Theme.rowTitleSize
    }
    Text {
      width: parent.width
      visible: root.subtitle.length > 0
      text: root.subtitle
      elide: Text.ElideRight
      color: Theme.secondary
      font.family: Theme.fontFamily
      font.pixelSize: Theme.captionSize
    }
  }

  Row {
    id: chips
    visible: root.accessories.length > 0
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    spacing: 4
    layoutDirection: Qt.LeftToRight
    Repeater {
      model: root.accessories
      delegate: AccessoryChip {
        required property var modelData
        text: modelData.text || ""
        tone: modelData.tone || ""
      }
    }
  }

  Text {
    id: value
    visible: root.accessories.length === 0
    anchors.right: parent.right
    anchors.rightMargin: 12
    anchors.verticalCenter: parent.verticalCenter
    width: Math.min(implicitWidth, root.width * 0.4)
    horizontalAlignment: Text.AlignRight
    text: root.accessory
    elide: Text.ElideLeft
    color: root.tone.length ? Theme.tone(root.tone) : (root.accent ? Theme.accentText : Theme.secondary)
    font.family: root.mono ? Theme.monoFamily : Theme.fontFamily
    font.pixelSize: Theme.captionSize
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
