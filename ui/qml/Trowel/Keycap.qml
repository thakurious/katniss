pragma ComponentBehavior: Bound
import QtQuick

// Phase 17.B (component Keycap): a key name in a 20 px cap; a chord ("ctrl K", "ctrl shift N") draws one cap per key,
// 2 px apart. Names are normalised: Ctrl, Shift, Alt, Super, Esc, Tab, Del, Space, PgUp, PgDn, letters in capitals, ↵.
Row {
  id: root
  property string label: ""
  // Kept for callers; the cap height is Tokens.keycapHeight.
  property int size: 11
  // A keycap inside a filled button takes the button's text colour.
  property color ink: Tokens.textSecondary
  property bool onFill: false
  spacing: 2

  function pretty(k) {
    var names = {
      "ctrl": "Ctrl",
      "shift": "Shift",
      "alt": "Alt",
      "super": "Super",
      "esc": "Esc",
      "tab": "Tab",
      "del": "Del",
      "delete": "Del",
      "space": "Space",
      "enter": "↵",
      "return": "↵",
      "↩": "↵",
      "pgup": "PgUp",
      "pgdn": "PgDn",
      "backspace": "⌫"
    }
    var low = String(k).toLowerCase()
    if (names[low] !== undefined)
      return names[low]
    return k.length === 1 ? k.toUpperCase() : k
  }
  readonly property var keys: String(root.label).split(/[\s+]+/).filter(function (k) {
    return k.length > 0
  }).map(root.pretty)

  Repeater {
    model: root.keys
    delegate: Rectangle {
      required property string modelData
      height: Tokens.keycapHeight
      width: Math.max(height, capText.implicitWidth + 10)
      radius: Tokens.radiusXs
      color: root.onFill ? "transparent" : Tokens.surface2
      border.width: 1
      border.color: root.onFill ? root.ink : Tokens.borderStrong
      opacity: root.onFill ? 0.75 : 1
      Text {
        id: capText
        anchors.centerIn: parent
        text: parent.modelData
        color: root.ink
        Component.onCompleted: Type.apply(this, Type.keycap)
      }
    }
  }
}
