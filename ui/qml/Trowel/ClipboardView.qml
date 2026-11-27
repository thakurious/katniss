import QtQuick
import Quickshell

// Clipboard history (LAUNCHER-PLAN.md L4): grouped by day, a kind chip row, a grid for images.
ViewBase {
  id: view
  viewId: "clipboard"
  crumb: "Clipboard History"
  placeholder: "Search clipboard history"
  tabHint: "Type"
  model: view.client.clipModel
  listView: clipList
  debugList: "clipList"
  rowStep: view.gridMode ? 3 : 1
  emptyTitle: view.query.text.length ? "No matches in your clipboard history" : "Nothing copied yet"
  emptyDetail: view.query.text.length ? "Try other words, or another tab." : "Copy something and it appears here."
  showEmpty: false
  overlayData: [
    ViewEmpty {
      host: view
      icon: view.query.text.length ? "search" : "clipboard"
    }
  ]
  // The Images chip shows the history as a 3-column thumbnail grid (Raycast does this).
  readonly property bool gridMode: view.active && chips.current === "image"
  readonly property alias chips: chips
  scopeIds: chips.ids
  scopeNow: chips.current
  scopeHome: "all"
  property var content: ({})
  readonly property bool paused: view.client.clipPausedAt(view.panel.now)
  statusText: {
    var n = view.client.clipTotal
    return (n === 1 ? "1 item" : n + " items") + (view.paused ? " · capture paused" : "")
  }
  footerKeys: view.panel.selectedType === "clip" ? [["↵", "Paste"], ["ctrl ↵", "Copy"], ["ctrl del", "Remove"], ["ctrl K", "Actions"]].concat(view.panel.stack.depth > 0 ? [["esc", "Back"]] : []) : [view.panel.backKey]

  function enter(params) {
    view.content = ({})
    chips.current = "all"
    view.client.clipHeaders = true
    view.client.clipQuery("", [])
  }

  function refresh() {
    view.client.clipRefresh()
  }

  function queryEdited() {
    view.panel.phase = "clipboard"
    view.client.clipQuery(view.query.text.replace(/^\s+|\s+$/g, ""), chips.kindsFor(chips.current))
  }

  function pick() {
    var clip = view.client.clipIndex[view.panel.selection]
    if (clip && clip.rowType === "clip") {
      if (!view.panel.selectedRow || view.panel.selectedRow.rowId !== clip.rowId)
        view.client.clipGet(clip.clipId)
      view.panel.selectedRow = clip
    } else
      view.panel.selectedRow = null
  }

  function cycleTabs(step) {
    chips.cycle(step)
    return true
  }
  // Esc's scope step: back to the All chip.
  function leaveScope() {
    if (chips.current === "all")
      return false
    chips.pick("all")
    return true
  }

  function actionsFor() {
    var r = view.panel.selectedRow
    if (view.panel.selectedType !== "clip")
      return []
    var cl = [{
        "id": "paste",
        "label": "Paste",
        "keys": "↵"
      }, {
        "id": "copy",
        "label": "Copy",
        "keys": "ctrl ↵"
      }]
    if (r.kind === "html" || r.kind === "files")
      cl.push({
        "id": "plain",
        "label": r.kind === "files" ? "Paste the paths as text" : "Paste as plain text",
        "keys": "shift ↵"
      })
    if (r.kind === "link")
      cl.push({
        "id": "browser",
        "label": "Open in browser"
      })
    if (r.kind === "text" || r.kind === "code" || r.kind === "link" || r.kind === "html")
      cl.push({
        "id": "snippet",
        "label": "Save as snippet"
      })
    cl.push({
      "id": "pin",
      "label": r.pinned ? "Unpin" : "Pin",
      "keys": "ctrl shift P"
    }, {
      "id": "delete",
      "label": "Remove from history",
      "keys": "ctrl del"
    }, {
      "id": "clear",
      "label": "Clear history (pinned stay)"
    }, {
      "id": "pause",
      "label": view.paused ? "Resume capturing" : "Pause capturing for an hour"
    })
    return cl
  }

  function runAction(id) {
    var r = view.panel.selectedRow
    if (view.panel.selectedType !== "clip")
      return
    if (id === "paste")
      view.primary()
    else if (id === "copy")
      view.secondary()
    else if (id === "plain")
      view.tertiary()
    else if (id === "browser") {
      view.client.sendRouted("open_url", {
        "url": String(r.title)
      })
      view.panel.dismiss()
    } else if (id === "pin")
      view.togglePin()
    else if (id === "delete")
      view.deleteRow()
    else if (id === "clear") {
      view.client.clipClear(true)
      view.panel.toast.show("History cleared")
    } else if (id === "pause") {
      view.client.clipPause(view.paused ? 0 : 60)
      view.panel.toast.show(view.paused ? "Capturing again" : "Paused for an hour")
    } else if (id === "snippet") {
      var body = view.content && view.content.text ? view.content.text : r.title
      view.panel.openSnippetEditor({
        "name": String(body).replace(/\s+/g, " ").slice(0, 40),
        "body": body
      })
    }
  }

  // A clip pastes into the app below (D21: the panel hides first, the daemon sends Shift+Insert
  // after 150 ms).
  function primary() {
    if (view.panel.selectedType !== "clip")
      return
    var id = view.panel.selectedRow.clipId
    view.panel.dismiss()
    view.client.clipPaste(id, "paste")
  }

  // Ctrl+Enter: back on the clipboard only, nothing typed.
  function secondary() {
    if (view.panel.selectedType !== "clip")
      return
    view.client.clipPaste(view.panel.selectedRow.clipId, "copy")
    view.panel.closeWithToast("Copied")
  }

  function tertiary() {
    if (view.panel.selectedType !== "clip")
      return
    var id = view.panel.selectedRow.clipId
    view.panel.dismiss()
    view.client.clipPaste(id, "plain")
  }

  function togglePin() {
    if (view.panel.selectedType !== "clip")
      return
    var pinned = !(view.panel.selectedRow.pinned === true)
    view.client.clipPin(view.panel.selectedRow.clipId, pinned)
    view.panel.toast.show(pinned ? "Pinned" : "Unpinned")
  }

  function deleteRow() {
    if (view.panel.selectedType !== "clip")
      return
    // The next row takes the selection.
    var ids = view.panel.selectableIds(false)
    var at = ids.indexOf(view.panel.selection)
    var next = ids[at + 1] || ids[at - 1] || ""
    view.client.clipDelete(view.panel.selectedRow.clipId)
    view.panel.selection = next
    view.panel.toast.show("Removed")
  }

  Connections {
    target: view.client
    function onClipsArrived() {
      if (view.active)
        view.panel.settle()
    }
    function onClipContentArrived(msg) {
      view.content = msg
    }
    function onClipboardChanged(msg) {
      if (view.panel.opened && view.active)
        view.client.clipRefresh()
    }
    function onOpFailed(op, error) {
      var code = error.code || ""
      if (op === "clip_paste")
        view.panel.toast.show(code === "not_found" ? "That item is no longer available" : "Couldn't use the clipboard")
      else if (op === "clip_delete" || op === "clip_pin")
        view.client.clipRefresh()
    }
    function onOpDone(op, msg) {
      if ((op === "clip_pin" || op === "clip_delete") && view.active)
        view.client.clipRefresh()
    }
  }

  toolbar: Item {
    width: parent ? parent.width : 0
    height: parent ? parent.height : 0
    KindChips {
      id: chips
      anchors.left: parent.left
      anchors.leftMargin: 10
      anchors.verticalCenter: parent.verticalCenter
      onPicked: function (id) {
        view.panel.actions.visible = false
        view.panel.selection = ""
        view.panel.navigated = false
        view.client.clipHeaders = id !== "image"
        view.panel.queryEdited()
      }
    }
  }

  listData: [
    // Images (component ImageGrid): square `radiusMd` cells on `surface1`, three across the list column with 8 px
    // gaps, the image cropped to fill; the selected cell has the 2 px `focus` ring and its caption.
    GridView {
      id: grid
      anchors.fill: parent
      visible: view.gridMode
      model: view.gridMode ? view.client.clipModel : null
      clip: true
      cellWidth: Math.floor((view.panel.listWidth - 8) / 3)
      cellHeight: cellWidth
      leftMargin: 4
      topMargin: 4
      bottomMargin: 4
      cacheBuffer: 240
      reuseItems: true

      Connections {
        target: view.panel
        function onSelectionChanged() {
          if (!view.gridMode)
            return
          var m = view.client.clipModel
          for (var i = 0; i < m.count; i++)
            if (m.get(i).rowId === view.panel.selection) {
              grid.positionViewAtIndex(i, GridView.Contain)
              return
            }
        }
      }

      delegate: Item {
        id: cell
        required property string rowId
        required property string thumb
        required property string kind
        required property string title
        readonly property bool on: view.panel.selection === cell.rowId
        width: grid.cellWidth
        height: grid.cellHeight
        // The focus ring sits 2 px outside the cell.
        Rectangle {
          anchors.fill: tile
          anchors.margins: -2
          visible: cell.on
          radius: Tokens.radiusMd + 2
          color: "transparent"
          border.width: 2
          border.color: Tokens.focus
        }
        Rectangle {
          id: tile
          anchors.fill: parent
          anchors.margins: 4
          radius: Tokens.radiusMd
          color: cellMouse.containsMouse && !cell.on ? Tokens.surface2 : Tokens.surface1
          Icon {
            anchors.centerIn: parent
            name: "image"
            size: Tokens.px(20)
            color: Tokens.textTertiary
            visible: cellImg.status !== Image.Ready
          }
          // The image, cropped to the cell, with the cell's `radiusMd` corners.
          RoundedImage {
            id: cellImg
            anchors.fill: parent
            radius: tile.radius
            source: cell.thumb.length ? "file://" + cell.thumb : ""
          }
          // The caption, on selection or hover (11 px `textSecondary`).
          Rectangle {
            visible: (cell.on || cellMouse.containsMouse) && cell.title.length > 0
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: 6
            height: capText.implicitHeight + 4
            radius: Tokens.radiusXs
            color: Qt.rgba(Tokens.window.r, Tokens.window.g, Tokens.window.b, 0.85)
            Text {
              id: capText
              anchors.verticalCenter: parent.verticalCenter
              x: 4
              width: parent.width - 8
              text: cell.title
              elide: Text.ElideRight
              color: Tokens.textSecondary
              font.family: Type.sans
              font.pixelSize: Tokens.px(11)
              font.features: Type.features
            }
          }
        }
        MouseArea {
          id: cellMouse
          anchors.fill: parent
          hoverEnabled: true
          onClicked: view.panel.choose(cell.rowId, false)
          onDoubleClicked: view.panel.openSelected()
        }
      }
    },
    SelectList {
      id: clipList
      anchors.fill: parent
      panel: view.panel
      visible: view.active && !view.gridMode
      model: view.client.clipModel
      delegate: Item {
        id: clipCell
        required property string rowType
        required property string rowId
        required property string title
        width: clipList.width
        height: rowType === "header" ? Tokens.sectionHeight : Tokens.rowHeight
        GroupHeader {
          visible: clipCell.rowType === "header"
          title: clipCell.title
          width: parent.width
        }
        ClipRow {
          visible: clipCell.rowType === "clip"
          width: parent.width
          row: clipCell.rowType === "clip" ? (view.client.clipIndex[clipCell.rowId] || ({})) : ({})
          now: view.panel.now
          selected: view.panel.selection === clipCell.rowId
          onClicked: view.panel.choose(clipCell.rowId, false)
          onOpened: view.panel.openSelected()
        }
      }
    }
  ]

  ClipPreview {
    anchors.fill: parent
    visible: view.panel.selectedType === "clip"
    row: view.panel.selectedType === "clip" ? view.panel.selectedRow : ({})
    content: view.content
    now: view.panel.now
    onOpenLink: function (url) {
      view.client.sendRouted("open_url", {
        "url": String(url)
      })
      view.panel.dismiss()
    }
    onCopyText: function (text) {
      view.client.calcCopy(text, "", "copy")
      view.panel.toast.show("Copied " + text)
    }
  }
}
