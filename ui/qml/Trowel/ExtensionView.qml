pragma ComponentBehavior: Bound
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
//
// ext-ui-4: `ext_view_state` drives the loading bar (and a list skeleton while the list is empty), replaces the action
// bar's status (null: the view's own again) and the search accessory; the view's `search_accessory` (dropdown, date,
// status) sits at the right end of the query band and is in Ctrl+K as "<label>…" (a change is `ext_action` with
// `row_id: "accessory"` and `value`); view-level `actions` from the declaration run with `row_id: ""`; layout `grid`
// draws the rows as tiles (4 a row; ←/→ on an empty field and ↑/↓ move in 2D, ↵ runs the primary, Ctrl+→ opens the
// selected tile's detail beside a 3-column grid with the keys in its reading zone; Esc / ← close it).
DeskView {
  id: view
  viewId: "ext"
  property string ext: ""
  property int session: 0
  property var decl: ({})
  readonly property string layout: view.decl.layout || "list-detail"
  readonly property bool isDetail: view.layout === "detail"
  readonly property bool listOnly: view.layout === "list"
  readonly property bool isGrid: view.layout === "grid"
  // A grid's detail: Ctrl+→ shows the selected tile's preview beside the grid (3 columns then), in reading focus.
  property bool gridDetail: false
  property bool gridWantsRead: false
  readonly property int gridCols: view.gridDetail ? 3 : 4
  rowStep: view.isGrid ? view.gridCols : 1
  listView: view.isGrid ? extGrid : view.plainList
  hasList: !view.isDetail
  fieldShown: true
  paneShown: view.isGrid ? view.gridDetail : !view.listOnly
  detailCard: view.isDetail
  // ext-ui-4 `ext_view_state`: the loading bar; the status that replaces the view's own (null: none); the accessory.
  property bool loading: false
  property var stateStatus: null
  // Round 2 (`ext_view_state.empty`): the empty text that replaces the declared one ({title, subtitle?, icon?}; null:
  // the declaration's). `scope: null` clears `filter` (no scope tab selected until the user picks one).
  property var stateEmpty: null
  property var accessory: null
  searchAccessory: accessoryItem
  accessoryShown: accessoryItem.shown
  showEmpty: !view.isDetail && view.model !== null && view.model.count === 0 && !view.calcShown && !view.loading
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
  readonly property alias accessoryControl: accessoryItem
  readonly property alias grid: extGrid
  readonly property alias skeleton: listSkeleton
  property bool closed: false
  readonly property string extName: view.nameOf(view.ext)
  crumb: view.decl.title || ""
  placeholder: view.decl.placeholder || "Search"
  tabHint: (view.decl.chips || []).length ? "Filter" : ""
  // Phase 17.B: `empty.by_chip` gives each chip its own reason to be empty (else the view's); `ext_view_state.empty`
  // replaces both while it is set.
  readonly property var emptyNow: ExtModel.emptyText(view.decl, view.filter, view.stateEmpty)
  emptyTitle: view.closed ? view.extName + " stopped" : view.emptyNow.title
  emptyDetail: view.closed ? "Its rows are gone until it runs again." : view.emptyNow.subtitle
  emptyGlyph: view.closed ? "" : view.emptyNow.icon
  statusText: view.closed ? view.extName + " is not running" : (view.stateStatus !== null && view.stateStatus !== undefined ? String(view.stateStatus) : (view.isDetail ? (view.detailStatus || extPane.answerStatus) : view.status))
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
    view.loading = false
    view.stateStatus = null
    view.stateEmpty = null
    view.accessory = null
    view.gridDetail = false
    view.gridWantsRead = false
    accessoryItem.close()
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
    if (view.isGrid)
      return ExtModel.tiles(view.ext, view.held, view.session)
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
    accessoryItem.close()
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
        "pane": extPane.snapshot(),
        "accessory": view.accessory,
        "loading": view.loading,
        "stateStatus": view.stateStatus,
        "stateEmpty": view.stateEmpty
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
    view.accessory = f.accessory
    view.loading = f.loading
    view.stateStatus = f.stateStatus
    view.stateEmpty = f.stateEmpty
    view.gridDetail = false
    view.gridWantsRead = false
    accessoryItem.close()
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
    var a = null
    if (view.isDetail)
      a = ExtModel.actionForKey({
        "actions": view.detailActions
      }, name)
    else if (view.panel.selectedType === "extrow")
      a = ExtModel.actionForKey(view.panel.selectedRow, name)
    return a
  }

  // ext-ui-4: the view's own actions (`actions` on its declaration): no row; only an exact key runs one.
  readonly property var viewActions: view.decl.actions || []
  function viewActionFor(name) {
    for (var i = 0; i < view.viewActions.length; i++)
      if (view.viewActions[i].keys === name)
        return view.viewActions[i]
    return null
  }

  function runKey(name) {
    var a = view.actionFor(name)
    if (a) {
      view.send(a, null)
      return true
    }
    var va = view.viewActionFor(name)
    if (!va)
      return false
    view.send(va, null, true)
    return true
  }

  // Phase 17.B: an action with `confirm` asks first (ConfirmSheet); one that `opens` a form shows the form skeleton
  // at once instead of a blank pane while the extension prepares it. v5: one that carries `push` pushes its view with
  // no round trip; in a detail view the row id is "" and ↵ sends the field's text as `query`.
  function send(a, query, rowless) {
    var itemId = view.isDetail || rowless ? "" : (view.panel.selectedRow ? view.panel.selectedRow.itemId : "")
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

  // Ctrl+K: the selection's (or the detail's) actions, the view's own, then the search accessory as "<label>…" in its
  // own group (ActionPanel puts it above the copy actions). With nothing selected only the view's own are listed.
  function actionsFor() {
    var out = []
    if (view.isDetail)
      out = ExtModel.detailActions(view.detailActions, extPane.sources)
    else if (view.panel.selectedType === "extrow")
      out = ExtModel.detailActions(view.panel.selectedRow.actions, extPane.sources)
    var ids = out.map(function (a) {
      return a.id
    })
    var own = ExtModel.panelActions({
      "actions": view.viewActions
    }).filter(function (a) {
      return ids.indexOf(a.id) < 0
    })
    var acc = ExtModel.accessoryAction(view.accessory)
    return out.concat(own).concat(acc ? [acc] : [])
  }

  // The accessory's popover: from a click on it, or Ctrl+K → "<label>…".
  function openAccessory() {
    return accessoryItem.openPopover()
  }

  // Esc's first step (design system → Keyboard): the accessory's popover, then a grid's open detail.
  function closePopover() {
    if (accessoryItem.close())
      return true
    if (view.isGrid && view.gridDetail) {
      view.gridDetail = false
      view.gridWantsRead = false
      return true
    }
    return false
  }

  // A pick in the accessory: shown at once, sent as `ext_action {row_id: "accessory", action_id: <its id>, value,
  // query}`; the extension answers with rows, a push or `ext_view_state`.
  function accessoryPicked(value) {
    if (!view.accessory)
      return
    view.accessory = ExtModel.withAccessoryValue(view.accessory, value)
    view.client.extRun(view.ext, "accessory", view.accessory.id, view.session, null, view.query.text, value === undefined ? null : value)
  }

  // Ctrl+→ in a grid: the selected tile's detail beside the grid, the keys in its reading zone once it is there.
  function openGridDetail() {
    if (view.panel.selectedType !== "extrow")
      return false
    view.gridDetail = true
    if (!extPane.read())
      view.gridWantsRead = true
    return true
  }

  function runAction(id) {
    if (String(id).indexOf("accessory:") === 0)
      return view.openAccessory()
    for (var v = 0; v < view.viewActions.length; v++)
      if (view.viewActions[v].id === id && !(view.isDetail && view.detailActions.some(function (d) {
          return d.id === id
        })) && !(view.panel.selectedType === "extrow" && (view.panel.selectedRow.actions || []).some(function (r) {
          return r.id === id
        })))
        return view.send(view.viewActions[v], null, true)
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

  // ---- What the global keys mean here (KeyRouter; design system → Keyboard). The keys an action claims run it. ----
  focusZone: extPane.reading ? "reading" : (extPane.form.activeFocus ? "form" : "query")
  popoverOpen: accessoryItem.open
  copiesWithoutRow: view.isDetail
  scopeIds: (view.decl.chips || []).map(function (c) {
    return c.id
  })
  scopeNow: view.filter
  scopeHome: view.decl.default_chip || ""
  function popoverKey(event) {
    return accessoryItem.key(event)
  }
  // A detail view has no list: ↑↓ scroll it from the field, or, while the query has hits in a transcript, move
  // between them (as in the reading zone); PgUp / PgDn scroll a page.
  function layoutKey(name, event) {
    if (!view.isDetail)
      return false
    if (name === "up" || name === "down") {
      if (view.query.text.length && extPane.showHit(extPane.hitAt + (name === "up" ? -1 : 1)))
        return "hit"
      return extPane.scrollBy((name === "up" ? -3 : 3) * Type.body.lineHeight) && "scroll"
    }
    if (name === "pageup" || name === "pagedown")
      return extPane.page(name === "pageup" ? -1 : 1) && "scroll"
    return false
  }
  // → on an empty query or Ctrl+→ anywhere: the reading zone; in a grid, Ctrl+→ opens the tile's detail beside it.
  function focusDetail(ctrl) {
    if (view.isGrid)
      return ctrl && view.openGridDetail()
    return extPane.read()
  }
  // Ctrl+n opens source n of the detail on screen before any action claims the key.
  function numbered(n) {
    return extPane.openSource(n) || view.runKey("ctrl+" + n)
  }
  function editRow() {
    return view.runKey("ctrl+e")
  }
  function copyLink() {
    return view.runKey("ctrl+shift+c")
  }
  function lookKey() {
    return view.runKey("ctrl+y")
  }
  function viewKey(name) {
    return view.runKey(name)
  }
  // Ctrl+C: the selection's `ctrl+c` action; else a detail view's answer, or the row's title ("Copied").
  function copyKey() {
    if (view.runKey("ctrl+c"))
      return
    if (view.isDetail) {
      if (extPane.readable) {
        extPane.copy()
        view.panel.toast.show("Copied")
      }
      return
    }
    var r = view.panel.selectedRow
    if (view.panel.selectedType === "extrow" && r && r.title) {
      extPane.copyPlain(String(r.title))
      view.panel.toast.show("Copied")
    }
  }
  // Esc's scope step: back to the view's default scope (its `default_chip`; none selected counts as away from it).
  function leaveScope() {
    var chips = view.decl.chips || []
    var home = view.decl.default_chip || ""
    if (!chips.length || view.filter === home)
      return false
    view.pickChip(home)
    return true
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
        view.accessory = view.decl.search_accessory || null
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
    // ext-ui-4: only the fields sent change; a view below in the trail keeps its state current while hidden.
    function onExtViewState(msg) {
      var target = msg.view_session === view.session ? view : view.frameFor(msg.view_session)
      if (!target)
        return
      if (msg.hasOwnProperty("loading"))
        target.loading = !!msg.loading
      if (msg.hasOwnProperty("status"))
        target.stateStatus = msg.status === undefined ? null : msg.status
      if (msg.hasOwnProperty("search_accessory"))
        target.accessory = msg.search_accessory || null
      if (msg.hasOwnProperty("empty"))
        target.stateEmpty = msg.empty || null
      // A scope id selects that tab; null selects none (the strip stays, with no tab on, until the user picks one).
      if (msg.hasOwnProperty("scope")) {
        target.filter = msg.scope === null || msg.scope === undefined ? "" : String(msg.scope)
        if (target === view)
          view.sync()
      }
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
    row: view.active && !view.isDetail && !view.listOnly && (!view.isGrid || view.gridDetail) && view.panel.selectedType === "extrow" ? view.panel.selectedRow : null
    keyFallback: view.panel.router.readingKey
    formKeyFallback: view.panel.router.zoneKey
    onEscaped: {
      // A grid's detail closes with its reading zone: the grid takes the whole body again.
      if (view.isGrid)
        view.gridDetail = false
      view.query.forceActiveFocus()
    }
    onTyped: function (t) {
      if (view.isGrid)
        view.gridDetail = false
      view.query.text = view.query.text + t
      view.query.forceActiveFocus()
    }
    // The tile's preview arrived: its reading zone takes the keys (after the pane's bindings settle on the new kind).
    onKindChanged: {
      if (view.gridWantsRead)
        Qt.callLater(function () {
          if (view.gridWantsRead && view.gridDetail && extPane.read())
            view.gridWantsRead = false
        })
    }
  }

  SearchAccessory {
    id: accessoryItem
    spec: view.accessory
    onValuePicked: function (value) {
      view.accessoryPicked(value)
    }
  }

  // ext-ui-4: while the extension says it is loading and the list is still empty, rows' shapes instead of the
  // empty state (component Loading: after 150 ms, shimmering unless Reduce Motion).
  overlayData: [
    Column {
      id: listSkeleton
      readonly property bool want: view.loading && !view.isDetail && view.model !== null && view.model.count === 0
      visible: listSkeleton.want && listSkeleton.shown
      property bool shown: false
      onWantChanged: {
        if (listSkeleton.want)
          skeletonDelay.restart()
        else {
          skeletonDelay.stop()
          listSkeleton.shown = false
        }
      }
      Timer {
        id: skeletonDelay
        interval: 150
        onTriggered: listSkeleton.shown = listSkeleton.want
      }
      x: 6
      y: 6
      width: (view.paneShown ? view.panel.listWidth : view.width) - 12
      spacing: 0
      Repeater {
        model: [0.62, 0.48, 0.7, 0.55, 0.4, 0.66]
        delegate: Item {
          id: skRow
          required property real modelData
          width: listSkeleton.width
          height: Tokens.rowHeight
          Rectangle {
            x: 10
            anchors.verticalCenter: parent.verticalCenter
            width: Tokens.px(16)
            height: width
            radius: Tokens.radiusXs
            color: Tokens.surface2
          }
          Rectangle {
            x: 10 + Tokens.px(16) + 10
            anchors.verticalCenter: parent.verticalCenter
            width: (skRow.width - x - 10) * skRow.modelData
            height: Tokens.px(10)
            radius: height / 2
            color: Tokens.surface2
            clip: true
            Rectangle {
              width: parent.width * 0.4
              height: parent.height
              color: Tokens.selected
              opacity: 0.8
              visible: !Motion.reduceMotion
              NumberAnimation on x {
                running: listSkeleton.visible && !Motion.reduceMotion
                loops: Animation.Infinite
                from: -skRow.width * 0.25
                to: skRow.width
                duration: Motion.loopShimmer
              }
            }
          }
        }
      }
    }
  ]

  // ext-ui-4 layout `grid`: tiles, 4 a row (3 while the detail is open). Each tile is the row's `image` (a local path)
  // or its icon on `surface-1`, then the title and the subtitle; the selected tile has the `selected` fill.
  listData: [
    GridView {
      id: extGrid
      visible: view.isGrid
      anchors.fill: parent
      model: view.isGrid ? view.rows : null
      clip: true
      leftMargin: 8
      rightMargin: 8
      topMargin: 8
      bottomMargin: 6
      cellWidth: Math.floor((width - 16) / view.gridCols)
      cellHeight: cellWidth
      cacheBuffer: 400
      boundsBehavior: Flickable.StopAtBounds

      Connections {
        target: view.panel
        function onSelectionChanged() {
          if (!view.active || !view.isGrid)
            return
          for (var i = 0; i < view.rows.count; i++)
            if (view.rows.get(i).rowId === view.panel.selection) {
              extGrid.positionViewAtIndex(i, GridView.Contain)
              return
            }
        }
      }

      delegate: Item {
        id: tile
        required property string rowId
        required property string title
        readonly property var item: view.index[rowId] || ({})
        readonly property var raw: tile.item.raw || ({})
        readonly property bool chosen: view.panel.selection === tile.rowId
        width: extGrid.cellWidth
        height: extGrid.cellHeight

        Rectangle {
          anchors.fill: parent
          anchors.margins: 4
          radius: Tokens.radiusMd
          color: tile.chosen ? Tokens.selected : (tileMouse.containsMouse ? Tokens.surface2 : "transparent")
        }

        Rectangle {
          id: thumb
          x: 10
          y: 10
          width: tile.width - 20
          height: tile.height - 20 - Tokens.px(38)
          radius: Tokens.radiusSm
          color: Tokens.surface1
          border.width: 1
          border.color: Tokens.border
          clip: true
          Image {
            id: pic
            anchors.fill: parent
            anchors.margins: 1
            source: tile.raw.image ? "file://" + tile.raw.image : ""
            sourceSize.width: width * 2
            fillMode: Image.PreserveAspectCrop
            asynchronous: true
            smooth: true
            visible: status === Image.Ready
          }
          Icon {
            visible: pic.status !== Image.Ready
            anchors.centerIn: parent
            name: tile.raw.icon || "image"
            size: Tokens.px(28)
            color: Tokens.textTertiary
          }
        }

        Column {
          anchors.left: thumb.left
          anchors.right: thumb.right
          anchors.top: thumb.bottom
          anchors.topMargin: 6
          spacing: 1
          Text {
            width: parent.width
            text: tile.title
            elide: Text.ElideRight
            color: Tokens.text
            font.family: Type.sans
            font.pixelSize: Type.rowTitle.size
            font.weight: Type.rowTitle.weight
            font.features: Type.features
          }
          Text {
            visible: text.length > 0
            width: parent.width
            text: tile.raw.subtitle || ""
            elide: Text.ElideRight
            color: Tokens.textSecondary
            Component.onCompleted: Type.apply(this, Type.caption)
          }
        }

        MouseArea {
          id: tileMouse
          anchors.fill: parent
          hoverEnabled: true
          onClicked: view.panel.choose(tile.rowId, true)
          onDoubleClicked: view.panel.openSelected()
        }
      }
    }
  ]

  Component.onCompleted: {
    view.plainList.visible = Qt.binding(function () {
      return !view.isGrid
    })
  }
}
