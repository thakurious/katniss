import QtQuick
import Quickshell
import "KeyLockModel.js" as KeyLockModel

// Lock Keyboard: pick how long in the list (or type it), ↵ locks and the panel closes.
ViewBase {
  id: view
  viewId: "keylock"
  crumb: "Lock Keyboard"
  placeholder: "How long? Pick one, or type 45 or 3m"
  emptyTitle: "Type a duration, like 45 or 3m"
  emptyDetail: "Up to 30 minutes."
  showEmpty: false
  overlayData: [
    ViewEmpty {
      host: view
      icon: "keyboard"
    }
  ]
  statusText: "Locks every keyboard; the mouse keeps working"
  footerKeys: [["↵", "Lock"], ["esc", view.panel.backKey[1]]]
  model: lockRows
  listView: lockList

  ListModel {
    id: lockRows
  }

  function enter(params) {
    view.sync()
  }

  function queryEdited() {
    view.sync()
  }

  function sync() {
    var rows = KeyLockModel.rows(view.query.text)
    lockRows.clear()
    for (var i = 0; i < rows.length; i++)
      lockRows.append(rows[i])
    // A typed duration is what the user meant: select it even after moving.
    if (rows.length && rows[0].custom)
      view.panel.navigated = false
    view.panel.settle()
  }

  function pick() {
    view.panel.selectedRow = null
    for (var k = 0; k < lockRows.count; k++)
      if (lockRows.get(k).rowId === view.panel.selection)
        view.panel.selectedRow = {
          "rowType": "duration",
          "rowId": view.panel.selection,
          "seconds": lockRows.get(k).seconds
        }
  }

  function primary() {
    if (view.panel.selectedType !== "duration")
      return
    view.panel.dismiss()
    // The daemon's op (Scriptable by design): any client can lock the keyboard the same way.
    view.client.sendRouted("keyboard_lock", {
      "seconds": view.panel.selectedRow.seconds
    })
  }

  Connections {
    target: view.client
    function onOpFailed(op, error) {
      // The panel is closed by then: say it where the person is looking.
      if (op === "keyboard_lock")
        Quickshell.execDetached(["notify-send", "-a", "Trowel", "Couldn't lock the keyboard", String((error && error.message) || "")])
    }
  }

  listData: [
    SelectList {
      id: lockList
      anchors.fill: parent
      panel: view.panel
      model: lockRows
      // A clock icon and the duration (05-views-trowel → Lock keyboard); a typed one says so.
      delegate: Item {
        id: lockCell
        required property string rowId
        required property string title
        required property bool custom
        width: lockList.width
        height: Tokens.rowHeight
        ListRow {
          anchors.fill: parent
          glyph: "clock"
          title: lockCell.title
          accessory: lockCell.custom ? "Typed" : ""
          selected: view.panel.selection === lockCell.rowId
          onClicked: view.panel.choose(lockCell.rowId, true)
          onOpened: view.panel.openSelected()
        }
      }
    }
  ]

  KeyLockPane {
    anchors.fill: parent
    row: view.panel.selectedType === "duration" ? view.panel.selectedRow : null
  }
}
