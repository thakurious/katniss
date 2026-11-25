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
  // Phase 17.B: no chips, no scope strip (the Ask view used to keep an empty one).
  toolbarShown: (view.decl.chips || []).length > 0
  // The crumb's icon: the view's own `icon`, else the icon of the command that opens it.
  readonly property string crumbIcon: {
    if (view.decl.icon)
      return view.decl.icon
    var exts = view.client.extensions || []
    for (var i = 0; i < exts.length; i++) {
      if (exts[i].id !== view.ext)
        continue
      var cs = exts[i].commands || []
      for (var j = 0; j < cs.length; j++)
        if (view.lastParams && cs[j].opens_view === view.lastParams.view_id && cs[j].icon)
          return cs[j].icon
    }
    return "layout-grid"
  }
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
  // Phase 17.B: `empty.by_chip` gives each chip its own reason to be empty (else the view's).
  readonly property var emptyNow: {
    var e = view.decl.empty || {}
    var byChip = e.by_chip || e.by_scope || {}
    return byChip[view.filter] || e
  }
  emptyTitle: view.closed ? view.extName + " stopped" : (view.emptyNow.title || "Nothing here")
  emptyDetail: view.closed ? "Its rows are gone until it runs again." : (view.emptyNow.subtitle || "")
  statusText: view.closed ? view.extName + " is not running" : view.status
  footerKeys: {
    // Phase 17.E: a form's submit is the action bar's primary ("Save ↵"); the form draws no button of its own.
    if (extPane.kind === "form")
      return [["↵", extPane.form.submitLabel], ["ctrl K", "Actions"]]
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
    view.send(a)
    return true
  }

  // Phase 17.B: an action with `confirm` asks first (ConfirmSheet); one that `opens` a form shows the form skeleton
  // at once instead of a blank pane while the extension prepares it.
  function send(a) {
    var itemId = view.panel.selectedRow.itemId
    var go = function () {
      if (a.opens === "form")
        extPane.waitForForm()
      view.client.extRun(view.ext, itemId, a.id, view.session, null)
    }
    if (a.confirm && a.confirm.title)
      view.panel.confirm({
        "title": a.confirm.title,
        "message": a.confirm.message || "",
        "confirm_label": a.confirm.confirm_label || a.label,
        "destructive": a.style === "destructive" || a.confirm.destructive !== false
      }, go)
    else
      go()
  }

  function primary() {
    // A form is showing: ↵ from the list steps into it (↵ then saves from inside); the action bar's primary button,
    // clicked while the form has the keys, submits it.
    if (extPane.kind === "form" && extPane.form.activeFocus)
      return extPane.form.send()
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
    if (view.panel.selectedType !== "extrow")
      return
    var acts = view.panel.selectedRow.actions || []
    for (var i = 0; i < acts.length; i++)
      if (acts[i].id === id)
        return view.send(acts[i])
    view.client.extRun(view.ext, view.panel.selectedRow.itemId, id, view.session, null)
  }

  function key(event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    var name = ExtModel.keyName(event.key, ctrl, event.modifiers & Qt.ShiftModifier)
    // Ctrl+Z runs the toast's button (Undo) while it is up.
    if (name === "ctrl+z")
      return view.panel.toast.triggerKey("ctrl+z")
    if (name === "" || name === "enter" || name === "ctrl+enter" || name === "shift+enter" || name === "ctrl+delete")
      return event.key === Qt.Key_Tab && !ctrl && extPane.focusForm()
    return view.runKey(name)
  }

  function cycleTabs(step) {
    var chips = view.decl.chips || []
    if (!chips.length)
      return false
    // Phase 17.B: no hidden "no chip" state; Tab walks the chips the view declares, wrapping.
    var ids = chips.map(function (c) {
      return c.id
    })
    var at = ids.indexOf(view.filter)
    if (at < 0)
      at = step > 0 ? -1 : 0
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
      anchors.leftMargin: 10
      anchors.verticalCenter: parent.verticalCenter
      spacing: 2
      Repeater {
        model: view.decl.chips || []
        delegate: ScopeTab {
          id: chip
          required property var modelData
          on: view.filter === modelData.id
          label: modelData.label
          count: view.counts[modelData.id]
          onClicked: view.pickChip(chip.modelData.id)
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
