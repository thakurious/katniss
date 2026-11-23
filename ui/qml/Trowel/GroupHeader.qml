import QtQuick

// SearchPanelView.swift GroupHeader: 10 semibold uppercase tracking 0.6.
Text {
  id: root
  property string title: ""
  // Phase 14: how many rows the group holds, shown at the right edge (-1: none).
  property int count: -1
  // A group that needs attention (overdue) is drawn in the warn tone.
  property string tone: ""
  text: title.toUpperCase()
  color: root.tone.length ? Theme.tone(root.tone) : Theme.secondary
  font.family: Theme.fontFamily
  font.pixelSize: Theme.groupSize
  font.weight: Font.DemiBold
  font.letterSpacing: 0.6
  leftPadding: 10
  rightPadding: 10
  topPadding: 10
  bottomPadding: 3

  Text {
    visible: root.count >= 0
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.baseline: parent.baseline
    text: root.count
    color: Theme.secondary
    font.family: Theme.fontFamily
    font.pixelSize: Theme.groupSize
    font.features: {
      "tnum": 1
    }
  }
}
