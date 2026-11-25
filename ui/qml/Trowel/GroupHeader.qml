import QtQuick

// Phase 17.C (component SectionHeader): 28 px, sentence case (never uppercase), 11/16 semibold textSecondary, the
// count or meta right-aligned in textTertiary; `tone: warn|warning` for Overdue. Not selectable.
Item {
  id: root
  property string title: ""
  // How many rows the group holds, shown at the right edge (-1: none).
  property int count: -1
  property string tone: ""
  // Older callers set the left padding of what used to be a Text (AppPreview's "Actions": 0).
  property int leftPadding: 10
  implicitHeight: Tokens.sectionHeight
  implicitWidth: Tokens.listWidth
  readonly property bool warn: root.tone === "warn" || root.tone === "warning" || root.tone === "danger"
  // Older callers bound `text`; keep it readable.
  readonly property string text: root.title
  Text {
    anchors.left: parent.left
    anchors.leftMargin: root.leftPadding
    anchors.right: countText.left
    anchors.rightMargin: 8
    anchors.bottom: parent.bottom
    anchors.bottomMargin: 3
    // Headers from older code arrive in capitals ("PINNED"): show them in sentence case.
    text: root.title.length > 1 && root.title === root.title.toUpperCase() ? root.title.charAt(0) + root.title.slice(1).toLowerCase() : root.title
    elide: Text.ElideRight
    color: root.warn ? Tokens.warning : Tokens.textSecondary
    font.family: Type.sans
    font.pixelSize: Type.section.size
    font.weight: Font.DemiBold
    font.letterSpacing: Type.section.size * 0.02
  }
  Text {
    id: countText
    visible: root.count >= 0
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.bottom: parent.bottom
    anchors.bottomMargin: 3
    text: root.count >= 0 ? root.count : ""
    color: Tokens.textTertiary
    font.family: Type.sans
    font.pixelSize: Type.section.size
    font.weight: Font.Medium
    font.features: {
      "tnum": 1
    }
  }
}
