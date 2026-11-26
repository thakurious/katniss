pragma ComponentBehavior: Bound
import QtQuick
import "ExtModel.js" as ExtModel

// ext-ui-4 (design system → Anatomy, Search-bar accessory): one control at the right end of the query band. A
// `dropdown` ("Apps ▾") opens a menu (MenuField), a `date` ("Pick a day") opens the calendar (CalendarField, the
// 17.E popover), a `status` is a word with its icon and opens nothing. The query keeps the keys: while a popover is
// open, `key(event)` takes them (↑↓ / ↵ / Esc in the menu, typing filters a menu of more than eight; arrows, PgUp /
// PgDn, T / M / W / X and ↵ in the calendar). A pick emits `valuePicked(value)` (an option id, YYYY-MM-DD, or null).
Item {
  id: root
  property var spec: null
  readonly property var acc: ExtModel.accessoryOf(root.spec)
  readonly property var trigger: ExtModel.accessoryTrigger(root.spec, new Date())
  readonly property string kind: root.acc ? root.acc.kind : ""
  readonly property bool shown: root.acc !== null
  property bool open: false
  property int at: 0
  property string filterText: ""
  property string cursor: ""
  readonly property var items: ExtModel.accessoryItems(root.acc, root.filterText)
  // What the harness clicks (a real pointer event): the trigger, the menu, the calendar.
  readonly property alias triggerItem: pill
  readonly property alias menuItem: menu
  readonly property alias calendarItem: calendar
  signal valuePicked(var value)

  implicitWidth: root.shown ? pill.width : 0
  implicitHeight: Tokens.px(24)
  // Parented into the query band (QueryField.accessoryHost): as tall as the band, the trigger centred in it.
  height: parent ? parent.height : implicitHeight
  width: implicitWidth
  visible: root.shown

  onSpecChanged: if (!root.acc || (root.open && root.acc.kind === "status"))
    root.close()

  function todayIso() {
    return ExtModel.iso(new Date())
  }

  function openPopover() {
    if (!root.acc || root.kind === "status")
      return false
    root.filterText = ""
    if (root.kind === "dropdown") {
      root.at = Math.max(0, ExtModel.optionIndex(root.acc.options, root.acc.value))
    } else {
      root.cursor = root.acc.value || root.todayIso()
    }
    root.open = true
    return true
  }

  function close() {
    if (!root.open)
      return false
    root.open = false
    root.filterText = ""
    return true
  }

  function toggle() {
    if (root.open)
      root.close()
    else
      root.openPopover()
  }

  function pick(value) {
    root.close()
    root.valuePicked(value)
  }

  // Keys while a popover is open; true when used. Every key is the popover's then (a typed letter never reaches the
  // query behind it), except Ctrl combinations, which close it and go on.
  function key(event) {
    if (!root.open)
      return false
    var k = event.key
    var ctrl = event.modifiers & Qt.ControlModifier
    if (k === Qt.Key_Escape)
      return root.close()
    if (ctrl) {
      root.close()
      return false
    }
    if (root.kind === "dropdown")
      return root.menuKey(event)
    return root.calendarKey(event)
  }

  function menuKey(event) {
    var k = event.key
    var n = root.items.length
    if (k === Qt.Key_Down || k === Qt.Key_Up) {
      if (n)
        root.at = Math.max(0, Math.min(n - 1, root.at + (k === Qt.Key_Down ? 1 : -1)))
      return true
    }
    if (k === Qt.Key_Return || k === Qt.Key_Enter) {
      if (n)
        root.pick(root.items[Math.min(root.at, n - 1)].id)
      return true
    }
    if (k === Qt.Key_Backspace) {
      root.filterText = root.filterText.slice(0, -1)
      root.at = 0
      return true
    }
    if (k === Qt.Key_Tab || k === Qt.Key_Backtab) {
      root.close()
      return false
    }
    var t = event.text || ""
    if (t.length === 1 && t >= " " && t !== "\u007f" && root.acc.options.length > 8) {
      root.filterText += t
      root.at = 0
    }
    return true
  }

  function calendarKey(event) {
    var k = event.key
    var move = 0
    var months = 0
    if (k === Qt.Key_Left)
      move = -1
    else if (k === Qt.Key_Right)
      move = 1
    else if (k === Qt.Key_Up)
      move = -7
    else if (k === Qt.Key_Down)
      move = 7
    else if (k === Qt.Key_PageUp)
      months = -1
    else if (k === Qt.Key_PageDown)
      months = 1
    if (move !== 0 || months !== 0) {
      root.cursor = months !== 0 ? ExtModel.shiftMonth(root.cursor, months) : ExtModel.shiftDay(root.cursor, move)
      return true
    }
    if (k === Qt.Key_Return || k === Qt.Key_Enter) {
      root.pick(root.cursor)
      return true
    }
    var quick = {
      "t": "today",
      "m": "tomorrow",
      "w": "next week"
    }[String(event.text || "").toLowerCase()]
    if (quick) {
      root.pick(ExtModel.parseDate(quick, new Date()).iso)
      return true
    }
    if (String(event.text || "").toLowerCase() === "x") {
      root.pick(null)
      return true
    }
    if (k === Qt.Key_Tab || k === Qt.Key_Backtab) {
      root.close()
      return false
    }
    return true
  }

  // The trigger: a 24 px pill on `surface-1` for a dropdown or a date (label + chevron), a plain word for a status.
  Rectangle {
    id: pill
    anchors.verticalCenter: parent.verticalCenter
    readonly property bool control: root.kind === "dropdown" || root.kind === "date"
    width: row.implicitWidth + (pill.control ? 16 : 0)
    height: Tokens.px(24)
    radius: Tokens.radiusSm
    color: !pill.control ? "transparent" : (root.open ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : Tokens.surface1))
    Row {
      id: row
      anchors.centerIn: parent
      spacing: 6
      Icon {
        visible: !!root.trigger && root.trigger.icon.length > 0
        anchors.verticalCenter: parent.verticalCenter
        name: root.trigger && root.trigger.icon ? root.trigger.icon : "circle"
        size: Tokens.px(14)
        color: pill.control ? Tokens.textSecondary : Tokens.textTertiary
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: root.trigger ? root.trigger.text : ""
        color: pill.control && !(root.trigger && root.trigger.placeholder) ? Tokens.text : Tokens.textSecondary
        font.features: {
          "tnum": 1
        }
        Component.onCompleted: Type.apply(this, pill.control ? Type.label : Type.caption)
      }
      Icon {
        visible: pill.control
        anchors.verticalCenter: parent.verticalCenter
        name: "chevron-down"
        size: Tokens.px(14)
        color: Tokens.textTertiary
      }
    }
    MouseArea {
      id: mouse
      anchors.fill: parent
      enabled: pill.control
      hoverEnabled: true
      onClicked: root.toggle()
    }
  }

  // The popovers hang under the query band (its bottom hairline + 4 px), right-aligned with the trigger. They live in
  // `popoverParent` (the panel's overlay layer, above the body): an item outside its parent's bounds gets no clicks.
  property Item popoverParent: null
  property point popAt: Qt.point(0, 0)
  function place() {
    var host = root.popoverParent || root
    root.popAt = root.mapToItem(host, root.width, root.height + 4)
  }
  onOpenChanged: if (root.open)
    root.place()

  MenuField {
    id: menu
    parent: root.popoverParent || root
    z: 3
    visible: root.visible && root.open && root.kind === "dropdown"
    y: root.popAt.y
    x: root.popAt.x - width
    width: Tokens.px(220)
    items: root.items
    at: root.at
    filterable: root.acc !== null && root.kind === "dropdown" && root.acc.options.length > 8
    filterText: root.filterText
    filterHint: "Filter " + String(root.acc && root.acc.label ? root.acc.label : "options").toLowerCase()
    onPicked: function (i) {
      root.pick(root.items[i].id)
    }
  }

  CalendarField {
    id: calendar
    parent: root.popoverParent || root
    z: 3
    visible: root.visible && root.open && root.kind === "date"
    y: root.popAt.y
    x: root.popAt.x - width
    grid: visible ? ExtModel.monthGrid(root.cursor, root.acc && root.acc.value ? root.acc.value : "", root.todayIso()) : ({
        "title": "",
        "weeks": []
      })
    cursor: root.cursor
    onPicked: function (iso) {
      root.pick(iso)
    }
    onMonth: function (step) {
      root.cursor = ExtModel.shiftMonth(root.cursor, step)
    }
  }
}
