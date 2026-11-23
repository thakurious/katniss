import QtQuick

// A short confirmation at the bottom of the panel ("Copied", "Pinned", "Deleted"). Phase 14: an
// extension's toast may carry one button (Undo, with Ctrl+Z); it stays up longer and sends the
// extension `ext_action` with row_id "toast".
Rectangle {
  id: root
  property int holdMs: 1400
  readonly property alias text: label.text
  property var action: null
  property string ext: ""
  readonly property bool hasAction: root.action !== null && root.visible
  signal actionTriggered(string ext, string actionId)
  visible: opacity > 0
  opacity: 0
  implicitWidth: label.implicitWidth + 24 + (root.action ? actionRow.implicitWidth + 14 : 0)
  implicitHeight: Math.max(label.implicitHeight + 10, root.action ? actionRow.implicitHeight + 10 : 0)
  radius: implicitHeight / 2
  color: Theme.alpha(Theme.background, 0.92)
  border.width: Theme.hairlineWidth()
  border.color: Theme.hairline

  function show(text, action, ext) {
    label.text = text
    root.action = action && action.id && action.label ? action : null
    root.ext = ext || ""
    hold.interval = root.action ? 6000 : root.holdMs
    root.opacity = 1
    hold.restart()
  }

  // The key a toast's button claims (Ctrl+Z); true when it ran.
  function triggerKey(name) {
    if (!root.hasAction || !root.action.keys || root.action.keys !== name)
      return false
    root.run()
    return true
  }

  function run() {
    if (!root.action)
      return
    root.actionTriggered(root.ext, root.action.id)
    root.opacity = 0
    root.action = null
  }

  Behavior on opacity {
    NumberAnimation {
      duration: Motion.swapMs
    }
  }

  Text {
    id: label
    anchors.left: parent.left
    anchors.leftMargin: 12
    anchors.verticalCenter: parent.verticalCenter
    color: Theme.foreground
    font.family: Theme.fontFamily
    font.pixelSize: Theme.captionSize
    font.weight: Font.Medium
  }

  Row {
    id: actionRow
    visible: root.action !== null
    anchors.right: parent.right
    anchors.rightMargin: 12
    anchors.verticalCenter: parent.verticalCenter
    spacing: 6
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: root.action ? root.action.label : ""
      color: Theme.accentText
      font.family: Theme.fontFamily
      font.pixelSize: Theme.captionSize
      font.weight: Font.DemiBold
    }
    Keycap {
      visible: root.action !== null && !!root.action.keys
      anchors.verticalCenter: parent.verticalCenter
      label: root.action && root.action.keys === "ctrl+z" ? "ctrl Z" : ""
    }
  }

  MouseArea {
    anchors.fill: actionRow
    anchors.margins: -4
    enabled: root.action !== null
    cursorShape: Qt.PointingHandCursor
    onClicked: root.run()
  }

  Timer {
    id: hold
    interval: root.holdMs
    onTriggered: {
      root.opacity = 0
      root.action = null
    }
  }
}
