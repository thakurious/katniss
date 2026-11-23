import QtQuick

// A row's small capsule (Phase 14): a date, a project, a ticket. `tone` is "", muted, ok, warn,
// accent, blue or danger; a tone fills the capsule with its own colour at 16 %.
Rectangle {
  id: root
  property string text: ""
  property string tone: ""
  implicitHeight: Theme.captionSize + 9
  implicitWidth: label.implicitWidth + 16
  radius: implicitHeight / 2
  color: Theme.toneFill(root.tone)

  Text {
    id: label
    anchors.centerIn: parent
    text: root.text
    color: root.tone.length && root.tone !== "muted" ? Theme.tone(root.tone) : Theme.secondary
    font.family: Theme.fontFamily
    font.pixelSize: Theme.captionSize - 1
    font.weight: Font.Medium
    font.features: {
      "tnum": 1
    }
  }
}
