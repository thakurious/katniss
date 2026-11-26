import QtQuick

// The Phase 9 views share one list: rows built from what the client holds, written in place (the
// process list changes every second; clearing it would reset the scroll and flash). A subclass
// supplies `build`, its pane and its rules.
ViewBase {
  id: desk
  isDesk: true
  property alias rows: deskRows
  // The plain list (a grid view draws its own and hides this one).
  readonly property alias plainList: deskList
  // Rows by rowId (the ListModel holds only rowType/rowId/title, as the clipboard does).
  property var index: ({})
  // Omarchy commands, themes and the menu follow the daemon's `system_commands` reply.
  property bool followsSystem: false
  // The extensions list changed (a connection came or went).
  property bool followsExtensions: false
  // The process view's sort key, for ProcRow's metric.
  property string sortKey: "cpu"
  model: deskRows
  listView: deskList

  ListModel {
    id: deskRows
  }

  // ---- A subclass overrides these. ----
  function build(q) {
    return []
  }
  // Ask the daemon for what the view shows (replies land in `sync`).
  function ask() {
  }
  function setup(params) {
  }
  function afterSync(rowList) {
  }

  function enter(params) {
    desk.setup(params)
    deskRows.clear()
    desk.index = ({})
    desk.refresh()
    desk.sync()
  }

  function queryEdited() {
    desk.ask()
    desk.sync()
  }

  function sync() {
    var list = desk.build(desk.query.text)
    var found = ({})
    for (var i = 0; i < list.length; i++) {
      found[list[i].rowId] = list[i]
      var item = {
        "rowType": list[i].rowType,
        "rowId": list[i].rowId,
        "title": list[i].title || ""
      }
      if (i < deskRows.count)
        deskRows.set(i, item)
      else
        deskRows.append(item)
    }
    if (deskRows.count > list.length)
      deskRows.remove(list.length, deskRows.count - list.length)
    desk.index = found
    desk.afterSync(list)
    desk.panel.settle()
  }

  function pick() {
    desk.panel.selectedRow = desk.index[desk.panel.selection] || null
  }

  Connections {
    target: desk.client
    function onOpDone(op, msg) {
      if (op === "system_commands" && desk.followsSystem && desk.active)
        desk.sync()
      else if (op === "ext_list" && desk.followsExtensions && desk.active)
        desk.sync()
    }
  }

  listData: [
    SelectList {
      id: deskList
      anchors.fill: parent
      panel: desk.panel
      model: deskRows
      delegate: Item {
        id: deskCell
        required property string rowType
        required property string rowId
        required property string title
        readonly property var item: desk.index[rowId] || ({})
        width: deskList.width
        height: rowType === "header" ? Tokens.sectionHeight : Tokens.rowHeight
        GroupHeader {
          visible: deskCell.rowType === "header"
          title: deskCell.title
          count: deskCell.item.showCount ? deskCell.item.count : -1
          tone: deskCell.item.tone || ""
          width: parent.width
        }
        ListRow {
          visible: deskCell.rowType !== "header" && deskCell.rowType !== "proc"
          width: parent.width
          glyph: deskCell.item.glyph || (deskCell.rowType === "snippet" ? "snippet" : "timer")
          glyphSpec: deskCell.item.raw && deskCell.item.raw.glyph ? deskCell.item.raw.glyph : null
          iconName: deskCell.item.raw && deskCell.item.raw.icon ? deskCell.item.raw.icon : ""
          textGlyph: deskCell.item.textGlyph || ""
          title: deskCell.item.title || ""
          subtitle: deskCell.item.subtitle || ""
          accessory: deskCell.item.accessory || ""
          accessories: deskCell.item.accessories || []
          accent: deskCell.rowType === "timer" && deskCell.item.state === "running" || deskCell.item.accessory === "Current"
          tone: deskCell.item.tone || ""
          mono: deskCell.rowType === "timer" || deskCell.rowType === "snippet"
          selected: desk.panel.selection === deskCell.rowId
          onClicked: desk.panel.choose(deskCell.rowId, true)
          onOpened: desk.panel.openSelected()
        }
        ProcRow {
          visible: deskCell.rowType === "proc"
          width: parent.width
          row: deskCell.rowType === "proc" ? (deskCell.item.raw || ({})) : ({})
          sort: desk.sortKey
          selected: desk.panel.selection === deskCell.rowId
          onClicked: desk.panel.choose(deskCell.rowId, true)
          onOpened: desk.panel.openSelected()
        }
      }
    }
  ]
}
