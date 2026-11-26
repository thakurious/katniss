pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "ListMerge.js" as ListMerge

// Phase 17.B (component ActionPanel): the Ctrl+K popover. `actions` is [{id, label, keys, icon?, destructive?}];
// they are listed in the design system's order (↵, Ctrl ↵, Shift ↵, Ctrl 1–9, the search accessory's "<label>…" in
// its own group (`group: "accessory"`, ext-ui-4), the rest (copy actions), destructive last in a separate group in
// danger), each with its keys. A hairline separates the groups. The title is the selection's name; the filter sits at the bottom.
// Esc or Ctrl+K closes; it never opens empty (Panel.qml checks).
Rectangle {
  id: root
  property var actions: []
  property string title: ""
  property int current: 0
  signal triggered(string id)
  signal closed
  visible: false
  width: Tokens.px(340)
  height: head.height + Math.min(list.contentHeight, Tokens.px(320)) + filter.height + 10
  radius: Tokens.radiusLg
  color: Tokens.raised
  border.width: 1
  border.color: Tokens.border
  transformOrigin: Item.BottomRight

  // ↵ first, then Ctrl ↵, Shift ↵, the numbered keys in order, everything else, destructive actions last.
  function rank(a) {
    if (a.destructive || a.style === "destructive")
      return 900
    var k = String(a.keys || "").toLowerCase()
    if (k === "↵" || k === "enter")
      return 0
    if (/^ctrl\s*↵$|^ctrl\+enter$/.test(k))
      return 1
    if (/^shift\s*↵$|^shift\+enter$/.test(k))
      return 2
    var n = k.match(/^ctrl[\s+]([1-9])$/)
    if (n)
      return 10 + Number(n[1])
    if (a.group === "accessory")
      return 50
    return 100
  }
  // The group a hairline sets apart: the accessory's, the destructive one, or none.
  function groupOf(a) {
    if (!a)
      return ""
    if (a.destructive || a.style === "destructive")
      return "danger"
    return a.group === "accessory" ? "accessory" : ""
  }
  readonly property var ordered: root.actions.map(function (a, i) {
    return {
      "a": a,
      "i": i
    }
  }).sort(function (x, y) {
    return (root.rank(x.a) - root.rank(y.a)) || (x.i - y.i)
  }).map(function (x) {
    return x.a
  })
  readonly property var shown: ListMerge.filterActions(root.ordered, field.text)

  function open() {
    field.text = ""
    root.current = 0
    root.visible = true
    root.opacity = 0
    root.scale = 0.96
    appear.restart()
    field.forceActiveFocus()
  }
  function close() {
    if (!root.visible)
      return
    root.visible = false
    root.closed()
  }
  function run(i) {
    var a = root.shown[i]
    if (!a)
      return
    root.visible = false
    root.triggered(a.id)
  }

  ParallelAnimation {
    id: appear
    NumberAnimation {
      target: root
      property: "opacity"
      to: 1
      duration: Motion.fast
      easing.type: Easing.Bezier
      easing.bezierCurve: Motion.easeOut
    }
    NumberAnimation {
      target: root
      property: "scale"
      to: 1
      duration: Motion.fast
      easing.type: Easing.Bezier
      easing.bezierCurve: Motion.easeOut
    }
  }

  Text {
    id: head
    x: 12
    width: parent.width - 24
    height: root.title.length ? Tokens.px(30) : 6
    verticalAlignment: Text.AlignBottom
    bottomPadding: 4
    text: root.title
    visible: root.title.length > 0
    elide: Text.ElideRight
    color: Tokens.textSecondary
    Component.onCompleted: Type.apply(this, Type.section)
  }

  ListView {
    id: list
    anchors.top: head.bottom
    anchors.topMargin: 4
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: filter.top
    anchors.leftMargin: 6
    anchors.rightMargin: 6
    anchors.bottomMargin: 4
    clip: true
    model: root.shown
    currentIndex: root.current
    boundsBehavior: Flickable.StopAtBounds
    delegate: Item {
      id: item
      required property var modelData
      required property int index
      readonly property bool danger: !!(item.modelData.destructive || item.modelData.style === "destructive")
      readonly property string group: root.groupOf(item.modelData)
      readonly property bool newGroup: item.index > 0 && item.group !== root.groupOf(root.shown[item.index - 1])
      width: list.width
      height: Tokens.px(32) + (item.newGroup ? 9 : 0)

      Rectangle {
        visible: item.newGroup
        x: 6
        width: parent.width - 12
        y: 4
        height: 1
        color: Tokens.border
      }
      Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Tokens.px(32)
        radius: Tokens.radiusMd
        color: item.index === root.current ? (item.danger ? Tokens.dangerSoft : Tokens.selected) : (rowMouse.containsMouse ? Tokens.surface2 : "transparent")
        Icon {
          id: ic
          visible: !!item.modelData.icon
          x: 8
          anchors.verticalCenter: parent.verticalCenter
          name: item.modelData.icon || "circle"
          color: item.danger ? Tokens.danger : Tokens.textSecondary
        }
        Text {
          anchors.left: ic.visible ? ic.right : parent.left
          anchors.leftMargin: ic.visible ? 10 : 10
          anchors.right: keys.left
          anchors.rightMargin: 8
          anchors.verticalCenter: parent.verticalCenter
          text: item.modelData.label
          color: item.danger ? Tokens.danger : Tokens.text
          elide: Text.ElideRight
          Component.onCompleted: Type.apply(this, Type.body)
        }
        Keycap {
          id: keys
          visible: !!item.modelData.keys
          anchors.right: parent.right
          anchors.rightMargin: 6
          anchors.verticalCenter: parent.verticalCenter
          label: item.modelData.keys || ""
        }
        MouseArea {
          id: rowMouse
          anchors.fill: parent
          hoverEnabled: true
          onClicked: root.run(item.index)
        }
      }
    }
  }

  Text {
    anchors.centerIn: list
    visible: root.shown.length === 0
    text: "No matching actions"
    color: Tokens.textSecondary
    Component.onCompleted: Type.apply(this, Type.caption)
  }

  // The filter, at the bottom as in the design system, behind a hairline.
  Item {
    id: filter
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    height: Tokens.px(38)
    Rectangle {
      anchors.left: parent.left
      anchors.right: parent.right
      height: 1
      color: Tokens.border
    }
    Icon {
      id: searchIcon
      x: 12
      anchors.verticalCenter: parent.verticalCenter
      name: "search"
      color: Tokens.textTertiary
    }
    TextField {
      id: field
      anchors.left: searchIcon.right
      anchors.leftMargin: 8
      anchors.right: parent.right
      anchors.rightMargin: 8
      anchors.verticalCenter: parent.verticalCenter
      leftPadding: 0
      placeholderText: "Search actions"
      color: Tokens.text
      placeholderTextColor: Tokens.textTertiary
      font.family: Type.sans
      font.pixelSize: Type.body.size
      background: Item {}
      onTextChanged: root.current = 0
      Keys.onPressed: function (event) {
        var ctrl = event.modifiers & Qt.ControlModifier
        if (event.key === Qt.Key_Escape || (ctrl && event.key === Qt.Key_K)) {
          root.close()
          event.accepted = true
        } else if (event.key === Qt.Key_Down || (ctrl && event.key === Qt.Key_N)) {
          root.current = Math.min(root.shown.length - 1, root.current + 1)
          event.accepted = true
        } else if (event.key === Qt.Key_Up || (ctrl && event.key === Qt.Key_P)) {
          root.current = Math.max(0, root.current - 1)
          event.accepted = true
        } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
          root.run(root.current)
          event.accepted = true
        } else if (ctrl && event.key >= Qt.Key_1 && event.key <= Qt.Key_9) {
          // Ctrl+1…9 still run their action directly while the panel is open.
          var want = "ctrl " + String.fromCharCode(event.key)
          for (var i = 0; i < root.shown.length; i++)
            if (String(root.shown[i].keys || "").toLowerCase() === want) {
              root.run(i)
              break
            }
          event.accepted = true
        }
      }
    }
  }
}
