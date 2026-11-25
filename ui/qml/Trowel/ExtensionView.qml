import QtQuick
import "ExtModel.js" as ExtModel

// A view an extension declared (EXTENSIONS.md): a list with optional chips and a preview pane.
// The extension pushes the rows; typing, chips and keys go back to it as the protocol's events.
DeskView {
  id: view
  viewId: "ext"
  property string ext: ""
  property int session: 0
  property var decl: ({})
  property var held: []
  property string status: ""
  // Chip id → the number drawn on it (the extension's `counts`).
  property var counts: ({})
  property string filter: ""
  readonly property alias pane: extPane
  property bool closed: false
  readonly property string extName: view.nameOf(view.ext)
  crumb: view.decl.title || ""
  placeholder: view.decl.placeholder || "Search"
  tabHint: (view.decl.chips || []).length ? "Filter" : ""
  emptyTitle: view.closed ? view.extName + " stopped" : (view.decl.empty && view.decl.empty.title ? view.decl.empty.title : "Nothing here")
  emptyDetail: view.closed ? "Its rows are gone until it runs again." : (view.decl.empty && view.decl.empty.subtitle ? view.decl.empty.subtitle : "")
  statusText: view.closed ? view.extName + " is not running" : view.status
  footerKeys: {
    if (extPane.kind === "form")
      return extPane.form.activeFocus ? [["↵", "Save"], ["tab", "Next field"], view.panel.backKey] : [["↵", "Fill in the form"], view.panel.backKey]
    var r = view.panel.selectedRow
    var first = r && r.actions && r.actions.length ? r.actions[0].label : ""
    var keys = []
    if (view.panel.selectedType === "extrow") {
      if (first.length)
        keys.push(["↵", first])
      if (r.actions.length > 1)
        keys.push(["ctrl K", "Actions"])
    }
    return keys.concat([view.panel.backKey])
  }

  function nameOf(id) {
    for (var i = 0; i < view.client.extensions.length; i++)
      if (view.client.extensions[i].id === id)
        return view.client.extensions[i].name
    return id
  }

  function setup(params) {
    view.ext = params.ext || ""
    view.session = 0
    view.decl = ({})
    view.held = []
    view.status = ""
    view.filter = ""
    view.closed = false
    view.open(params)
  }

  function open(params) {
    view.lastParams = params
    view.client.extViewOpen(view.ext, params.view_id || "", params.params || ({}))
  }
  property var lastParams: ({})

  function build(q) {
    return ExtModel.grouped(view.ext, view.held, view.session)
  }

  function ask() {
    if (view.session)
      view.client.extViewQuery(view.session, view.query.text, view.filter)
  }

  // The panel reopened on this view: a closed session starts again, a live one asks afresh.
  function refresh() {
    if (view.session === 0)
      view.open(view.lastParams)
    else
      view.ask()
  }

  function leave() {
    if (view.session)
      view.client.extViewClose(view.session)
    view.session = 0
  }

  function actionFor(name) {
    var r = view.panel.selectedRow
    return view.panel.selectedType === "extrow" ? ExtModel.actionForKey(r, name) : null
  }

  function runKey(name) {
    var a = view.actionFor(name)
    if (!a)
      return false
    view.client.extRun(view.ext, view.panel.selectedRow.itemId, a.id, view.session, null)
    return true
  }

  function primary() {
    // A form is showing: ↵ steps into it (↵ then saves from inside).
    if (extPane.kind === "form" && extPane.focusForm())
      return
    view.runKey("enter")
  }
  function secondary() {
    view.runKey("ctrl+enter")
  }
  function tertiary() {
    view.runKey("shift+enter")
  }
  function deleteRow() {
    view.runKey("ctrl+delete")
  }

  function actionsFor() {
    return view.panel.selectedType === "extrow" ? ExtModel.panelActions(view.panel.selectedRow) : []
  }

  function runAction(id) {
    if (view.panel.selectedType === "extrow")
      view.client.extRun(view.ext, view.panel.selectedRow.itemId, id, view.session, null)
  }

  function key(event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    var name = ExtModel.keyName(event.key, ctrl, event.modifiers & Qt.ShiftModifier)
    // Ctrl+Z runs the toast's button (Undo) while it is up.
    if (name === "ctrl+z")
      return view.panel.toast.triggerKey("ctrl+z")
    if (name === "space" && view.query.text.length)
      return false
    if (name === "" || name === "enter" || name === "ctrl+enter" || name === "shift+enter" || name === "ctrl+delete")
      return event.key === Qt.Key_Tab && !ctrl && extPane.focusForm()
    return view.runKey(name)
  }

  function cycleTabs(step) {
    var chips = view.decl.chips || []
    if (!chips.length)
      return false
    var ids = [""].concat(chips.map(function (c) {
      return c.id
    }))
    var at = Math.max(0, ids.indexOf(view.filter))
    view.pickChip(ids[(at + step + ids.length) % ids.length])
    return true
  }

  function pickChip(id) {
    view.filter = id
    view.panel.selection = ""
    view.panel.navigated = false
    view.ask()
  }

  Connections {
    target: view.client
    function onOpDone(op, msg) {
      if (op === "ext_view_open" && view.active && view.session === 0) {
        view.session = msg.view_session
        view.decl = msg.view || ({})
        // A view may open on one of its chips (`default_chip`), which the toolbar then shows.
        view.filter = view.decl.default_chip || ""
        view.sync()
      }
    }
    function onOpFailed(op, error) {
      if (op === "ext_view_open" && view.active) {
        view.closed = true
        view.panel.toast.show(error.message || "Couldn't open it")
      }
    }
    function onExtViewRows(msg) {
      if (msg.view_session !== view.session)
        return
      view.held = msg.rows || []
      if (msg.clear_query && view.query.text.length)
        view.query.text = ""
      view.counts = msg.counts || ({})
      view.status = msg.status || ""
      view.sync()
    }
    function onExtViewClosed(n) {
      if (n === view.session) {
        view.session = 0
        view.closed = true
        view.held = []
        view.sync()
      }
    }
  }

  toolbar: Item {
    width: parent ? parent.width : 0
    height: parent ? parent.height : 0
    Row {
      anchors.left: parent.left
      anchors.leftMargin: 14
      anchors.verticalCenter: parent.verticalCenter
      spacing: 6
      Repeater {
        model: view.decl.chips || []
        delegate: Rectangle {
          id: chip
          required property var modelData
          readonly property bool on: view.filter === modelData.id
          readonly property var count: view.counts[modelData.id]
          implicitHeight: 26
          implicitWidth: chipRow.implicitWidth + 20
          radius: Theme.radiusM + 1
          color: on ? Theme.selectedFill : (chipMouse.containsMouse ? Theme.hoverFill : "transparent")
          Row {
            id: chipRow
            anchors.centerIn: parent
            spacing: 6
            Text {
              anchors.verticalCenter: parent.verticalCenter
              text: chip.modelData.label
              color: chip.on ? Theme.foreground : Theme.secondary
              font.family: Theme.fontFamily
              font.pixelSize: Theme.captionSize
              font.weight: chip.on ? Font.DemiBold : Font.Medium
            }
            Text {
              visible: chip.count !== undefined
              anchors.verticalCenter: parent.verticalCenter
              text: chip.count !== undefined ? chip.count : ""
              color: Theme.secondary
              font.family: Theme.fontFamily
              font.pixelSize: Theme.captionSize - 1
              font.features: {
                "tnum": 1
              }
            }
          }
          MouseArea {
            id: chipMouse
            anchors.fill: parent
            hoverEnabled: true
            onClicked: view.pickChip(view.filter === chip.modelData.id ? "" : chip.modelData.id)
          }
        }
      }
    }
  }

  ExtPane {
    id: extPane
    anchors.fill: parent
    client: view.client
    session: view.session
    // Only while this view is on screen (the search view's pane asks for the same row otherwise).
    row: view.active && view.panel.selectedType === "extrow" ? view.panel.selectedRow : null
    onEscaped: view.query.forceActiveFocus()
  }
}
