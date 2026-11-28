pragma ComponentBehavior: Bound
import QtQuick
import "ListMerge.js" as ListMerge

// Phase 17.C (component ListItem): one 36 px line: a 20 px lead (a status glyph, an icon, or a Nerd Font glyph), the
// title, the subtitle inline after it (it drops first when space runs out), and at most two tags on the right (the
// title keeps at least 55 % of the row: tags that don't fit shrink and elide, one narrower than ~36 px is dropped, never
// clipped mid-word; ListMerge.fitTags). Selection is the neutral `selected` fill, no rail. The API is the one the
// views already use; `glyphSpec` (the protocol's row `glyph`) and `iconName` (a Lucide name) are new.
Item {
  id: root
  property string glyph: "doc"
  // A Nerd Font glyph (Omarchy's menu icons, D35) instead of an icon.
  property string textGlyph: ""
  property string title: ""
  property string subtitle: ""
  property string accessory: ""
  property bool accent: false
  // ok, warn, danger or muted (an extension row's accessory tone).
  property string tone: ""
  property bool mono: false
  // Several tags on the right, `[{text, tone}]` (replaces `accessory` when present); at most `maxTags` are drawn.
  property var accessories: []
  property int maxTags: 2
  // {kind, tone, value}: a status glyph (contract §2); a todo's old "circle"/"checkcircle" icons map to it too.
  property var glyphSpec: null
  property string iconName: ""
  property bool selected: false
  signal clicked
  signal opened
  implicitHeight: Tokens.rowHeight
  implicitWidth: Tokens.listWidth

  readonly property var status: {
    if (root.glyphSpec && root.glyphSpec.kind)
      return root.glyphSpec
    if (root.glyph === "circle")
      return {
        "kind": "ring",
        "tone": ""
      }
    if (root.glyph === "checkcircle")
      return {
        "kind": "tick",
        "tone": ""
      }
    return null
  }
  readonly property var tags: (root.accessories || []).slice(0, root.maxTags)

  Rectangle {
    anchors.fill: parent
    anchors.leftMargin: 0
    radius: Tokens.radiusMd
    color: root.selected ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : "transparent")
  }

  Item {
    id: lead
    anchors.left: parent.left
    anchors.leftMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    width: Tokens.rowIconSize
    height: Tokens.rowIconSize
    StatusGlyph {
      visible: root.status !== null
      anchors.centerIn: parent
      kind: root.status ? root.status.kind : "ring"
      tone: root.status && root.status.tone ? root.status.tone : ""
      value: root.status && root.status.value !== undefined ? root.status.value : 0
    }
    Icon {
      visible: root.status === null && root.textGlyph.length === 0
      anchors.centerIn: parent
      name: root.iconName || root.glyph
      color: root.selected ? Tokens.text : Tokens.textSecondary
    }
    Text {
      visible: root.status === null && root.textGlyph.length > 0
      anchors.centerIn: parent
      text: root.textGlyph
      color: root.selected ? Tokens.text : Tokens.textSecondary
      font.family: Theme.monoFamily
      font.pixelSize: Tokens.px(15)
    }
  }

  // Title, then the subtitle on the same line; the subtitle hides when fewer than ~8 characters of it would show.
  Item {
    id: textBox
    anchors.left: lead.right
    anchors.leftMargin: 10
    anchors.right: rightSide.left
    anchors.rightMargin: 8
    anchors.verticalCenter: parent.verticalCenter
    height: titleText.implicitHeight
    Text {
      id: titleText
      width: Math.min(implicitWidth, textBox.width)
      text: root.title
      elide: Text.ElideRight
      color: Tokens.text
      font.family: root.mono ? Type.mono : Type.sans
      font.pixelSize: Type.rowTitle.size
      font.weight: root.mono ? Font.Normal : Type.rowTitle.weight
      font.features: root.mono ? ({}) : Type.features
    }
    Text {
      id: subText
      readonly property real room: textBox.width - titleText.width - 8
      visible: root.subtitle.length > 0 && room >= Tokens.px(56)
      x: titleText.width + 8
      width: Math.max(0, room)
      anchors.baseline: titleText.baseline
      text: root.subtitle
      elide: Text.ElideRight
      color: Tokens.textSecondary
      font.family: Type.sans
      font.pixelSize: Type.body.size
      font.features: Type.features
    }
  }

  // The right side: up to two tags, or a lone accessory as plain tabular text. Never more than 45 % of the row; tags
  // that don't fit shrink and elide, and one that would be narrower than 36 px is dropped (ListMerge.fitTags).
  readonly property real rightBudget: Math.max(0, root.width * 0.45)
  readonly property var tagWidths: {
    var nat = []
    for (var i = 0; i < tagRepeater.count; i++) {
      var it = tagRepeater.itemAt(i) as AccessoryChip
      nat.push(it ? it.naturalWidth : 0)
    }
    return ListMerge.fitTags(nat, root.rightBudget, tagRow.spacing, Tokens.px(36))
  }
  // What the harness reads: the tags drawn and their widths.
  readonly property var shownTags: root.tags.map(function (t, i) {
    return (t.text || "") + ":" + (root.tagWidths[i] || 0)
  })
  Item {
    id: rightSide
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    width: Math.min(root.rightBudget, root.tags.length ? tagRow.implicitWidth : (root.accessory.length ? value.implicitWidth : 0))
    height: Tokens.px(20)
    Row {
      id: tagRow
      visible: root.tags.length > 0
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      spacing: 6
      Repeater {
        id: tagRepeater
        model: root.tags
        delegate: AccessoryChip {
          required property var modelData
          required property int index
          text: modelData.text || ""
          tone: modelData.tone || ""
          maxWidth: root.tagWidths[index] !== undefined ? root.tagWidths[index] : Tokens.px(112)
          visible: root.tagWidths[index] === undefined || root.tagWidths[index] > 0
        }
      }
    }
    Text {
      id: value
      visible: root.tags.length === 0 && root.accessory.length > 0
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      width: Math.min(implicitWidth, rightSide.width)
      horizontalAlignment: Text.AlignRight
      text: root.accessory
      elide: Text.ElideLeft
      color: root.tone.length ? Tokens.tone(({
          "ok": "success",
          "warn": "warning",
          "blue": "info",
          "muted": ""
        })[root.tone] !== undefined ? ({
          "ok": "success",
          "warn": "warning",
          "blue": "info",
          "muted": ""
        })[root.tone] : root.tone) : (root.accent ? Tokens.accentText : Tokens.textSecondary)
      font.family: root.mono ? Type.mono : Type.sans
      font.pixelSize: Type.caption.size
      font.features: {
        "tnum": 1
      }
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
