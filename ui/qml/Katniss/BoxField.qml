import QtQuick

// Phase 17.E (component TextField → `.tw-input`): the box every form field is drawn in. `window` fill, 1 px
// `borderStrong` inset, `radiusSm`. Focused: 1 px `focus` inset plus a 3 px `accentSoft` halo outside. Invalid:
// 1 px `danger` inset. Used as a TextField's background and as the frame of the dropdown, tags and notes boxes.
Item {
  id: root
  property bool focused: false
  property bool invalid: false

  // The halo sits outside the box and never covers it, so a translucent `window` shows no ring through it.
  Rectangle {
    visible: root.focused && !root.invalid
    anchors.fill: parent
    anchors.margins: -3
    radius: Tokens.radiusSm + 3
    color: "transparent"
    border.width: 3
    border.color: Tokens.accentSoft
  }
  Rectangle {
    anchors.fill: parent
    radius: Tokens.radiusSm
    color: Tokens.window
    border.width: 1
    border.color: root.invalid ? Tokens.danger : (root.focused ? Tokens.focus : Tokens.borderStrong)
  }
}
