import QtQuick

// Phase 17.F: the detail of Katniss's own list-detail views (Omarchy commands, Extensions) on the shared detail parts:
// DetailHead (title, a meta line, tags), PropGrid (Properties), a divider, then Prose blocks (a description, what it
// runs as a code block, recent errors).
Item {
  id: root
  property string title: ""
  property string subtitle: ""
  property var tags: []
  // [{label, value, tone?, mono?, note?}]
  property var properties: []
  // Prose blocks (contract §1).
  property var blocks: []
  property var swapKey: null

  function esc(s) {
    return String(s || "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;")
  }

  DetailFrame {
    anchors.fill: parent
    visible: root.title.length > 0
    swapKey: root.swapKey

    DetailHead {
      width: parent.width
      title: root.title
      subtitle: root.subtitle
      tags: root.tags
    }
    PropGrid {
      visible: root.properties.length > 0
      width: parent.width
      items: root.properties
    }
    Rectangle {
      visible: root.properties.length > 0 && root.blocks.length > 0
      width: parent.width
      height: 1
      color: Tokens.border
    }
    Prose {
      visible: root.blocks.length > 0
      width: parent.width
      blocks: root.blocks
    }
  }
}
