import QtQuick

// Where the match sits in a recording (Components.swift MomentBar): a full-width track, the matched span (at least
// 4 px) in `accent`, an optional playhead. On a picture (`onImage`) it turns white over a dark track.
Item {
  id: root
  property real start: 0
  property real end: 0
  property real duration: 1
  property real playhead: -1
  property bool onImage: false
  implicitHeight: Tokens.px(6)
  implicitWidth: 120

  readonly property real from: duration > 0 ? Math.max(0, Math.min(1, start / duration)) : 0
  readonly property real to: duration > 0 ? Math.max(from, Math.min(1, end / duration)) : from

  Rectangle {
    anchors.fill: parent
    radius: height / 2
    color: root.onImage ? Qt.rgba(1, 1, 1, 0.3) : Tokens.borderStrong // ds-allow: over an image, not a theme surface
  }
  Rectangle {
    x: parent.width * root.from
    width: Math.max(4, parent.width * (root.to - root.from))
    height: parent.height
    radius: height / 2
    color: root.onImage ? "white" : Tokens.accent
  }
  Rectangle {
    visible: root.playhead >= 0 && root.duration > 0
    x: parent.width * Math.max(0, Math.min(1, root.playhead / root.duration)) - 1
    y: -2
    width: 2
    height: parent.height + 4
    radius: width / 2
    color: root.onImage ? "white" : Tokens.text
  }
}
