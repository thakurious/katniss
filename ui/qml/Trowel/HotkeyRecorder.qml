import QtQuick

// Phase 17.F: the shortcut recorder (design system: TextField metrics, Keycap). A 36 px field on `window` with a 1 px
// `borderStrong` edge; the chord as keycaps. Focused or recording, it carries the input focus ring (1 px `focus` plus a
// 3 px `accentSoft` halo); recording, it says "Press the new shortcut…" with Esc to cancel. `conflict` shows under it in
// `danger`. Standalone (onboarding) it records its own keys; with `external` the owner records them and drives
// `recording` (Settings), and a click only asks (`captureRequested`).
Item {
  id: root
  property string chord: "SUPER + D"
  property bool recording: false
  property string conflict: ""
  property bool external: false
  // The owner has put the keyboard here (Settings' cursor): the focus ring and the ↵ hint.
  property bool focused: false
  signal captureRequested
  signal captured(string chord)
  implicitWidth: Tokens.px(280)
  implicitHeight: box.height + (conflictText.visible ? conflictText.implicitHeight + 6 : 0)
  focus: recording && !external

  readonly property var parts: String(root.chord || "").split("+").map(function (s) {
    return s.replace(/^\s+|\s+$/g, "")
  }).filter(function (s) {
    return s.length
  })
  readonly property bool ringed: root.recording || root.focused || (root.activeFocus && !root.external)

  // The input focus halo: 3 px of accentSoft outside the field.
  Rectangle {
    visible: root.ringed
    x: -3
    y: -3
    width: box.width + 6
    height: box.height + 6
    radius: Tokens.radiusSm + 3
    color: "transparent"
    border.width: 3
    border.color: Tokens.accentSoft
  }

  Rectangle {
    id: box
    width: root.width
    height: Tokens.px(36)
    radius: Tokens.radiusSm
    color: Tokens.window
    border.width: 1
    border.color: root.ringed ? Tokens.focus : (root.conflict.length ? Tokens.danger : Tokens.borderStrong)

    Row {
      visible: !root.recording
      anchors.left: parent.left
      anchors.leftMargin: 8
      anchors.verticalCenter: parent.verticalCenter
      spacing: 4
      Repeater {
        model: root.parts
        delegate: Keycap {
          required property var modelData
          label: modelData
        }
      }
      Text {
        visible: root.parts.length === 0
        anchors.verticalCenter: parent.verticalCenter
        leftPadding: 2
        text: "No shortcut"
        color: Tokens.textTertiary
        Component.onCompleted: Type.apply(this, Type.body)
      }
    }
    Text {
      visible: root.recording
      anchors.left: parent.left
      anchors.leftMargin: 10
      anchors.verticalCenter: parent.verticalCenter
      text: "Press the new shortcut…"
      color: Tokens.accentText
      Component.onCompleted: Type.apply(this, Type.body)
    }

    Row {
      anchors.right: parent.right
      anchors.rightMargin: 8
      anchors.verticalCenter: parent.verticalCenter
      spacing: 6
      visible: root.recording || root.ringed || hover.hovered
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: root.recording ? "Cancel" : "Record"
        color: Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.caption)
      }
      Keycap {
        anchors.verticalCenter: parent.verticalCenter
        label: root.recording ? "esc" : "↵"
      }
    }

    HoverHandler {
      id: hover
    }
    MouseArea {
      anchors.fill: parent
      cursorShape: Qt.PointingHandCursor
      onClicked: {
        if (!root.external) {
          root.recording = !root.recording
          if (root.recording)
            root.forceActiveFocus()
        }
        root.captureRequested()
      }
    }
  }

  Text {
    id: conflictText
    visible: root.conflict.length > 0 && !root.recording
    anchors.top: box.bottom
    anchors.topMargin: 6
    width: root.width
    wrapMode: Text.WordWrap
    text: root.conflict
    color: Tokens.danger
    Component.onCompleted: Type.apply(this, Type.caption)
  }

  Keys.onPressed: function (event) {
    if (root.external)
      return
    if (!root.recording) {
      if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) {
        root.recording = true
        event.accepted = true
      }
      return
    }
    if (event.key === Qt.Key_Escape) {
      root.recording = false
      event.accepted = true
      return
    }
    var c = root.chordOf(event)
    if (!c.length)
      return
    root.chord = c
    root.recording = false
    root.captured(root.chord)
    event.accepted = true
  }

  // SUPER is added when no modifier was held (UI-DESIGN §8: a bare key is never a global bind).
  function chordOf(event) {
    var k = event.key
    if (k === Qt.Key_Control || k === Qt.Key_Shift || k === Qt.Key_Alt || k === Qt.Key_Meta || k === Qt.Key_Super_L || k === Qt.Key_Super_R)
      return ""
    var name = root.keyName(k)
    if (!name.length)
      return ""
    var out = []
    if (event.modifiers & Qt.MetaModifier)
      out.push("SUPER")
    if (event.modifiers & Qt.ControlModifier)
      out.push("CTRL")
    if (event.modifiers & Qt.AltModifier)
      out.push("ALT")
    if (event.modifiers & Qt.ShiftModifier)
      out.push("SHIFT")
    if (!out.length)
      out.push("SUPER")
    out.push(name)
    return out.join(" + ")
  }

  function keyName(key) {
    if (key >= Qt.Key_A && key <= Qt.Key_Z)
      return String.fromCharCode(key)
    if (key >= Qt.Key_0 && key <= Qt.Key_9)
      return String.fromCharCode(key)
    if (key >= Qt.Key_F1 && key <= Qt.Key_F12)
      return "F" + (key - Qt.Key_F1 + 1)
    if (key === Qt.Key_Space)
      return "SPACE"
    if (key === Qt.Key_Tab)
      return "TAB"
    if (key === Qt.Key_Return || key === Qt.Key_Enter)
      return "RETURN"
    if (key === Qt.Key_Slash)
      return "SLASH"
    if (key === Qt.Key_Period)
      return "PERIOD"
    if (key === Qt.Key_Comma)
      return "COMMA"
    return ""
  }
}
