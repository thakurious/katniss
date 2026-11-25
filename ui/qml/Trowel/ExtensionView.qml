import QtQuick
import "ExtModel.js" as ExtModel

// A view an extension declared (EXTENSIONS.md): a list with optional chips and a preview pane.
// The extension pushes the rows; typing, chips and keys go back to it as the protocol's events.
//
// Protocol v5 (17.G): a view's `layout` is `list-detail` (list and pane), `list` (the list at full width) or `detail` (one
// full-width reading surface fed by `ext_view_detail`, whose `actions` ↵ / Ctrl+1–9 / Ctrl+K run with `row_id: ""`;
// the field stays live: typing sends `ext_view_query`, ↵ with text runs the `enter` action with `query`). A view can
// be pushed on top of this one (`ext_push`, or an action's `push`): the one below keeps its session, rows, query,
// selection and detail in `trail`, and Esc / ⌫ on an empty field pops back to the exact row it came from. → on an empty
// field or Ctrl+→ hands the keys to the pane's reading zone. A form with `dirty_guard` asks before it is left.
DeskView {
  id: view
  viewId: "ext"
  property string ext: ""
  property int session: 0
  property var decl: ({})
  readonly property string layout: view.decl.layout || "list-detail"
  readonly property bool isDetail: view.layout === "detail"
  readonly property bool listOnly: view.layout === "list"
  hasList: !view.isDetail
  fieldShown: true
  paneShown: !view.listOnly
  detailCard: view.isDetail
  showEmpty: !view.isDetail && view.model !== null && view.model.count === 0 && !view.calcShown
  // A detail view's actions and the action bar's status it sent.
  property var detailActions: []
  property string detailStatus: ""
  // The views below this one (ExtModel.viewFrame each), the nearest last.
  property var trail: []
  innerDepth: view.trail.length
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
  statusText: view.closed ? view.extName + " is not running" : (view.isDetail ? (view.detailStatus || extPane.answerStatus) : view.status)
  statusIcon: view.isDetail && !view.closed && view.statusText.length ? view.crumbIcon : ""
  footerKeys: {
    // Phase 17.E: a form's submit is the action bar's primary ("Save ↵"); the form draws no button of its own.
    // A form that is a whole detail view has no row to act on: its submit, the detail's actions if any, and the way back.
    if (extPane.kind === "form" && view.isDetail)
      return [["↵", extPane.form.submitLabel]].concat(view.detailActions.length ? [["ctrl K", "Actions"]] : []).concat([view.panel.backKey])
    if (extPane.kind === "form")
      return [["↵", extPane.form.submitLabel], ["ctrl K", "Actions"]]
    if (view.isDetail) {
      var dk = []
      var enter = ExtModel.actionForKey({
        "actions": view.detailActions
      }, "enter")
      if (enter)
        dk.push(["↵", enter.label])
      if (view.detailActions.length > (enter ? 1 : 0) || extPane.sources.length)
        dk.push(["ctrl K", "Actions"])
      return dk.concat([view.panel.backKey])
    }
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

  // Ends every session the trail holds (a fresh open, the panel closing).
  function dropTrail() {
    for (var i = 0; i < view.trail.length; i++)
      if (view.trail[i].session)
        view.client.extViewClose(view.trail[i].session)
    view.trail = []
  }

  function reset() {
    view.session = 0
    view.decl = ({})
    view.held = []
    view.status = ""
    view.counts = ({})
    view.filter = ""
    view.closed = false
    view.detailActions = []
    view.detailStatus = ""
    extPane.clear()
  }

  function setup(params) {
    view.dropTrail()
    if (view.session)
      view.client.extViewClose(view.session)
    view.ext = params.ext || ""
    view.reset()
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
    view.dropTrail()
    if (view.session)
      view.client.extViewClose(view.session)
    view.session = 0
  }

  // ---- Push and pop (protocol v5). ----

  // `ext` (optional): another extension's view (a session-less `ext_push`); the frame below keeps its own.
  function pushView(viewId, params, ext) {
    view.trail = view.trail.concat([ExtModel.viewFrame({
        "ext": view.ext,
        "session": view.session,
        "decl": view.decl,
        "held": view.held,
        "status": view.status,
        "counts": view.counts,
        "filter": view.filter,
        "lastParams": view.lastParams,
        "query": view.query.text,
        "selection": view.panel.selection,
        "navigated": view.panel.navigated,
        "detail": {
          "actions": view.detailActions,
          "status": view.detailStatus
        },
        "pane": extPane.snapshot()
      })])
    view.reset()
    if (ext)
      view.ext = ext
    view.panel.selection = ""
    view.panel.selectedRow = null
    view.panel.navigated = false
    view.query.text = ""
    view.sync()
    view.open({
      "ext": view.ext,
      "view_id": viewId,
      "params": params || ({})
    })
    view.query.forceActiveFocus()
  }

  // Esc / ⌫ on an empty field: a changed form asks first; then the view below comes back as it was, on its row.
  function back() {
    if (extPane.kind === "form" && extPane.form.guarded) {
      view.askDiscard(function () {
        view.panel.goBack()
      })
      return true
    }
    if (!view.trail.length)
      return false
    var f = view.trail[view.trail.length - 1]
    view.trail = view.trail.slice(0, -1)
    if (view.session)
      view.client.extViewClose(view.session)
    // The field gets the view's text back without asking the extension again (the frame is current).
    view.restoring = true
    view.query.text = f.query
    view.restoring = false
    view.ext = f.ext
    view.session = f.session
    view.decl = f.decl
    view.held = f.held
    view.status = f.status
    view.counts = f.counts
    view.filter = f.filter
    view.lastParams = f.lastParams
    view.detailActions = f.detail.actions
    view.detailStatus = f.detail.status
    view.closed = false
    extPane.restore(f.pane)
    view.panel.selection = f.selection
    view.panel.navigated = f.selection.length > 0 || f.navigated
    view.sync()
    // Its session ended while it was hidden (the extension restarted): open it again.
    if (view.session === 0)
      view.open(view.lastParams)
    view.query.forceActiveFocus()
    return true
  }
  property bool restoring: false

  function queryEdited() {
    if (view.restoring)
      return
    view.ask()
    view.sync()
  }

  function askDiscard(then) {
    view.panel.confirm({
      "title": "Discard your changes?",
      "message": "What you typed in this form is lost.",
      "confirm_label": "Discard",
      "destructive": true
    }, function () {
      extPane.form.discard()
      then()
    })
  }

  // The selection moved: a changed form with `dirty_guard` asks before its row is left.
  function pick() {
    var next = view.index[view.panel.selection] || null
    var cur = view.panel.selectedRow
    if (cur && next && cur.rowId !== next.rowId && extPane.kind === "form" && extPane.form.guarded) {
      var want = view.panel.selection
      view.panel.selection = cur.rowId
      view.askDiscard(function () {
        view.panel.selection = want
        view.panel.selectedRow = view.index[want] || null
      })
      return
    }
    view.panel.selectedRow = next
  }

  // ---- Actions. ----

  function actionFor(name) {
    if (view.isDetail)
      return ExtModel.actionForKey({
        "actions": view.detailActions
      }, name)
    var r = view.panel.selectedRow
    return view.panel.selectedType === "extrow" ? ExtModel.actionForKey(r, name) : null
  }

  function runKey(name) {
    var a = view.actionFor(name)
    if (!a)
      return false
    view.send(a, null)
    return true
  }

  // Phase 17.B: an action with `confirm` asks first (ConfirmSheet); one that `opens` a form shows the form skeleton
  // at once instead of a blank pane while the extension prepares it. v5: one that carries `push` pushes its view with
  // no round trip; in a detail view the row id is "" and ↵ sends the field's text as `query`.
  function send(a, query) {
    var itemId = view.isDetail ? "" : (view.panel.selectedRow ? view.panel.selectedRow.itemId : "")
    var go = function () {
      if (a.push && a.push.view_id)
        return view.pushView(a.push.view_id, a.push.params)
      if (a.opens === "form")
        extPane.waitForForm()
      view.client.extRun(view.ext, itemId, a.id, view.session, null, query)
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
    if (view.isDetail) {
      var a = view.actionFor("enter")
      if (a)
        view.send(a, view.query.text.length ? view.query.text : null)
      return
    }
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
    if (view.isDetail)
      return ExtModel.detailActions(view.detailActions, extPane.sources)
    return view.panel.selectedType === "extrow" ? ExtModel.detailActions(view.panel.selectedRow.actions, extPane.sources) : []
  }

  function runAction(id) {
    if (String(id).indexOf("source:") === 0)
      return extPane.openSource(parseInt(String(id).slice(7), 10))
    if (view.isDetail) {
      for (var d = 0; d < view.detailActions.length; d++)
        if (view.detailActions[d].id === id)
          return view.send(view.detailActions[d], null)
      return view.client.extRun(view.ext, "", id, view.session, null)
    }
    if (view.panel.selectedType !== "extrow")
      return
    var acts = view.panel.selectedRow.actions || []
    for (var i = 0; i < acts.length; i++)
      if (acts[i].id === id)
        return view.send(acts[i], null)
    view.client.extRun(view.ext, view.panel.selectedRow.itemId, id, view.session, null)
  }

  // Keys the reading zone passes on: Ctrl+K and the actions' keys.
  function readerFallback(event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    if (ctrl && event.key === Qt.Key_K) {
      view.panel.openActions()
      return true
    }
    var name = ExtModel.keyName(event.key, ctrl, event.modifiers & Qt.ShiftModifier)
    if (name === "ctrl+z")
      return view.panel.toast.triggerKey("ctrl+z")
    if (name === "" || name === "enter" || name === "shift+enter")
      return false
    return view.runKey(name)
  }

  function key(event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    var shift = event.modifiers & Qt.ShiftModifier
    // The reading zone: → on an empty field, or Ctrl+→ anywhere.
    if (event.key === Qt.Key_Right && !shift && (ctrl || view.query.text.length === 0) && extPane.read())
      return true
    // A detail view scrolls from the field: there is no list to walk.
    if (view.isDetail && !ctrl) {
      if (event.key === Qt.Key_Up || event.key === Qt.Key_Down)
        return extPane.scrollBy((event.key === Qt.Key_Up ? -3 : 3) * Type.body.lineHeight)
      if (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown)
        return extPane.page(event.key === Qt.Key_PageUp ? -1 : 1)
    }
    // Ctrl+n opens source n of the detail on screen before any action claims the key.
    if (ctrl && !shift && event.key >= Qt.Key_1 && event.key <= Qt.Key_9 && extPane.openSource(event.key - Qt.Key_0))
      return true
    var name = ExtModel.keyName(event.key, ctrl, shift)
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

  // A view below this one in the trail is kept current while it is hidden, so popping back shows it as it is now.
  function frameFor(session) {
    for (var i = 0; i < view.trail.length; i++)
      if (view.trail[i].session === session)
        return view.trail[i]
    return null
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
      if (msg.view_session !== view.session) {
        var f = view.frameFor(msg.view_session)
        if (f) {
          f.held = msg.rows || []
          f.counts = msg.counts || ({})
          f.status = msg.status || ""
        }
        return
      }
      view.held = msg.rows || []
      if (msg.clear_query && view.query.text.length)
        view.query.text = ""
      view.counts = msg.counts || ({})
      view.status = msg.status || ""
      view.sync()
    }
    function onExtViewDetail(msg) {
      if (msg.view_session !== view.session) {
        var f = view.frameFor(msg.view_session)
        if (f) {
          f.detail = {
            "actions": msg.actions || [],
            "status": msg.status || ""
          }
          var old = f.pane.preview
          var same = old && msg.preview && old.type === "text" && msg.preview.type === "text" && old.stream_id === msg.preview.stream_id
          f.pane = {
            "preview": msg.preview,
            "stream": same ? f.pane.stream : ExtModel.newStream(msg.preview),
            "contentY": f.pane.contentY,
            "shownKey": f.pane.shownKey
          }
        }
        return
      }
      view.detailActions = msg.actions || []
      view.detailStatus = msg.status || ""
      extPane.showDetail(msg.preview)
      // A follow-up was taken: the field is ready for the next.
      if (msg.clear_query && view.query.text.length) {
        view.restoring = true
        view.query.text = ""
        view.restoring = false
      }
    }
    function onExtText(msg) {
      for (var i = 0; i < view.trail.length; i++) {
        var p = view.trail[i].pane
        if (p && p.preview && p.preview.type === "text" && p.preview.stream_id === msg.stream_id && view.trail[i].ext === msg.ext)
          p.stream = ExtModel.applyText(p.stream, msg)
      }
    }
    function onExtPush(msg) {
      if (view.active && msg.view_session !== null && msg.view_session !== undefined && msg.view_session === view.session && msg.ext === view.ext)
        view.pushView(msg.view_id, msg.params)
    }
    function onExtViewClosed(n) {
      var f = view.frameFor(n)
      if (f)
        f.session = 0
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
    ext: view.ext
    detail: view.isDetail
    // Only while this view is on screen (the search view's pane asks for the same row otherwise).
    row: view.active && !view.isDetail && !view.listOnly && view.panel.selectedType === "extrow" ? view.panel.selectedRow : null
    keyFallback: view.readerFallback
    onEscaped: view.query.forceActiveFocus()
    onTyped: function (t) {
      view.query.text = view.query.text + t
      view.query.forceActiveFocus()
    }
  }
}
