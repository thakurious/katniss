import QtQuick
import "Keys.js" as Keys

// One screen of the panel (PHASE11-PLAN 11.1). A view owns its list, its right-hand pane and the
// rules for its rows; the Panel owns the field, footer, selection and routing, and talks to
// whichever view is `current` through the members below. Declare the list in `listData` and the
// right pane as ordinary children.
Item {
  id: view
  required property var panel
  property string viewId: ""
  readonly property var client: panel.client
  readonly property var query: panel.query
  readonly property bool active: panel.current === view
  anchors.fill: parent
  visible: view.active

  // ---- What the shell reads. ----
  // The breadcrumb chip in the field, its placeholder, the footer's left text and keycaps.
  property string crumb: ""
  property string placeholder: ""
  property string statusText: ""
  property var footerKeys: []
  // `panel.phase` while this view is on screen with an empty field ("" keeps the view's own).
  property string phaseName: viewId
  // The rows ↑/↓ walk (a ListModel of {rowType, rowId, title}); null when the view has none.
  property var model: null
  property bool hasList: true
  // Protocol v5 layouts (17.G): the field shows while there is a list, or always in a detail view (its query stays
  // live); `paneShown: false` gives the list the full width (layout `list`); `detailCard` draws the detail card at
  // full width when there is no list (layout `detail`).
  property bool fieldShown: view.hasList
  property bool paneShown: true
  property bool detailCard: false
  // The icon before the action bar's status (an extension's detail view shows its own).
  property string statusIcon: ""
  // Views pushed inside this one (an extension's `ext_push` trail): Esc and ⌫ go back through them first.
  property int innerDepth: 0
  // The strip under the field: an Item the view parents into the shell; `tabHint` labels Tab.
  property Item toolbar: null
  // ext-ui-4: the search accessory at the right end of the query band (an Item the view parents into the field;
  // `accessoryShown` says whether it takes room now).
  property var searchAccessory: null
  property bool accessoryShown: false
  property bool toolbarShown: true
  property string tabHint: ""
  // What the shell's debugState/harness read.
  property var listView: null
  property string debugList: "list"
  // ↑/↓ step (a thumbnail grid walks three; a step over 1 also makes ←/→ on an empty query move one tile).
  property int rowStep: 1
  // PgUp / PgDn move this many rows (of `rowStep`): what the list shows, less one.
  property int pageRows: view.listView && view.listView.height > 0 ? Math.max(1, Math.floor(view.listView.height / (view.rowStep > 1 ? Tokens.px(150) : Tokens.rowHeight)) - 1) : 8
  // ---- The focus model (KeyRouter): which zone has the keys while this view is on screen. ----
  // "query" (default), "reading" (a detail's reading zone), "form" (a form or a pane editor has the keys).
  property string focusZone: "query"
  // A popover hangs from the query band (the search accessory's menu or calendar): it takes the keys first.
  property bool popoverOpen: false
  // The scope strip as Tab walks it (ids in order), the one selected ("" = none) and the view's default (Esc's scope
  // step goes back to it). Views without scopes leave them empty.
  property var scopeIds: []
  property string scopeNow: ""
  property string scopeHome: ""
  // Ctrl C copies something even with no row selected (a detail view's answer).
  property bool copiesWithoutRow: false
  // A card above the list (the calculator): its height pushes the list down; it can be selected.
  property real topInset: 0
  property bool calcShown: false
  property string emptyTitle: ""
  property string emptyDetail: ""
  // The empty state's icon (a Lucide name; "" = the default dashed circle).
  property string emptyGlyph: ""
  property bool showEmpty: view.model !== null && view.model.count === 0 && !view.calcShown
  property bool bodyVisible: view.hasList ? (view.model !== null && view.model.count > 0) : true
  // Desk views reuse one model; the shell treats them alike where it must.
  property bool isDesk: false

  default property alias paneData: paneHost.data
  property alias listData: listHost.data
  property alias overlayData: overlay.data

  // ---- What a view implements (all optional). ----
  // Called once the shell has navigated here: the field is empty and `panel.phase` is set.
  function enter(params) {
  }
  // The view is left, or the panel closes.
  function leave() {
  }
  // The panel reopened on this view: ask for fresh data.
  function refresh() {
  }
  function queryEdited() {
  }
  // The selection moved: set `panel.selectedRow`.
  function pick() {
    panel.selectedRow = null
  }
  // Ctrl+K: [{id, label, keys?}] for the selection, and what the choice does.
  function actionsFor() {
    return []
  }
  function runAction(id) {
  }
  // ↵, Ctrl+↵ and Shift+↵ on the selection.
  function primary() {
  }
  function secondary() {
  }
  // Shift+↵: the selection's tertiary action, when it has one (none by default: Shift+↵ never runs the primary).
  function tertiary() {
  }
  function enterKey(how) {
    if (how === "ctrl")
      view.secondary()
    else if (how === "shift")
      view.tertiary()
    else
      view.panel.openSelected()
  }
  // ---- What the global keys mean here (KeyRouter calls these; a view never handles a key event itself). ----
  // Ctrl+C with a row picked: the selection's primary text.
  function copyKey() {
    view.secondary()
  }
  // Ctrl+Shift+P (pool: pin / unpin).
  function togglePin() {
  }
  // Ctrl+Delete.
  function deleteRow() {
  }
  // Ctrl+1…9: the selection's numbered action, as the action panel lists it. True when one ran.
  function numbered(n) {
    return view.runLabelled("ctrl+" + n)
  }
  // Ctrl+E: edit the selection when it can be edited.
  function editRow() {
    return view.runLabelled("ctrl+e")
  }
  // Ctrl+Shift+C: copy a link to the selection.
  function copyLink() {
    return view.runLabelled("ctrl+shift+c")
  }
  // Ctrl+Y: Quick Look the selection. True when it did.
  function lookKey() {
    return view.runLabelled("ctrl+y")
  }
  // A View keys pool key (Keys.POOL): the view's own meaning for it, else the selection's action that shows it.
  function viewKey(name) {
    if (name === "ctrl+shift+p") {
      view.togglePin()
      return true
    }
    return view.runLabelled(name)
  }
  // → on an empty query (`ctrl` false) or Ctrl+→: give the detail the keys (reading). True when it took them.
  function focusDetail(ctrl) {
    return false
  }
  // A layout's own use of a global key before the map (a detail view scrolls with ↑↓): true, or a meaning to log.
  function layoutKey(name, event) {
    return false
  }
  // The open popover's keys (`popoverOpen`): true when used.
  function popoverKey(event) {
    return false
  }
  // Esc's scope step: back to the view's default scope tab; true when it moved.
  function leaveScope() {
    return false
  }
  // Runs the selection's action whose shortcut (as the action panel shows it) is `name`; true when there was one.
  function runLabelled(name) {
    var acts = view.actionsFor() || []
    for (var i = 0; i < acts.length; i++)
      if (Keys.labelName(acts[i].keys) === name) {
        view.panel.runAction(acts[i].id)
        return true
      }
    return false
  }
  // Tab and Shift+Tab (±1), when the view has tabs or chips; true when a tab was picked.
  function cycleTabs(step) {
    return false
  }
  // The view's own step back (a submenu level); false = the shell pops the stack.
  function back() {
    return false
  }
  function focusField() {
    view.query.forceActiveFocus()
  }
  // The panel reopened: focus lands back in the field with its text selected.
  function refocus() {
    view.focusField()
    view.query.selectAll()
  }
  // Esc's first step: close an open popover (the search accessory's menu or calendar); true when one was closed.
  function closePopover() {
    return false
  }
  // ↑/↓ drops a ↵ the view was holding back.
  function cancelEnter() {
  }

  // The first rows of the model, and what each visible delegate draws (debugState, the harness).
  function debugRows() {
    var lv = view.listView
    var m = lv.model
    var shown = []
    for (var i = 0; i < Math.min(m ? m.count : 0, 12); i++)
      shown.push(m.get(i).rowType + ":" + (m.get(i).title || m.get(i).rowId))
    var delegates = []
    for (var j = 0; j < lv.contentItem.children.length && delegates.length < 12; j++) {
      var d = lv.contentItem.children[j]
      if (!d || !d.visible || d.height < 30)
        continue
      for (var k = 0; k < d.children.length; k++)
        if (d.children[k].visible && d.children[k].row)
          delegates.push(Math.round(d.y) + ":" + (d.children[k].row.title || d.children[k].row.name || "?"))
    }
    return {
      "rows": shown,
      "delegates": delegates
    }
  }

  Item {
    id: overlay
    anchors.fill: parent
  }

  EmptyState {
    visible: view.showEmpty
    anchors.centerIn: parent
    width: parent.width - 48
    title: view.emptyTitle
    detail: view.emptyDetail
    icon: view.emptyGlyph.length ? view.emptyGlyph : "circle-dashed"
  }

  Row {
    visible: view.bodyVisible
    anchors.top: parent.top
    anchors.topMargin: view.topInset
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom

    // Phase 17.B: the list clips at its own edges, so its last row never runs under the action bar.
    Item {
      id: listHost
      width: view.hasList ? (view.paneShown ? view.panel.listWidth : parent.width) : 0
      height: parent.height
      clip: true
    }

    Item {
      width: view.hasList && view.paneShown ? 1 : 0
      height: parent.height
    }

    Item {
      id: paneHost
      width: !view.paneShown ? 0 : (view.hasList ? parent.width - view.panel.listWidth - 1 : parent.width)
      height: parent.height
      visible: view.paneShown

      // The preview's card (Phase 13): the pane sits on its own surface instead of a rule. A detail view's card spans
      // the body with 6 px all round (design system `.tw-body.detail-only .tw-detail`).
      Rectangle {
        visible: view.hasList || view.detailCard
        anchors.fill: parent
        anchors.margins: 6
        anchors.leftMargin: view.hasList ? 4 : 6
        radius: Tokens.radiusMd
        color: Tokens.surface1
      }
    }
  }

  Component.onCompleted: {
    if (view.searchAccessory) {
      view.searchAccessory.parent = view.panel.accessoryHost
      if ("popoverParent" in view.searchAccessory)
        view.searchAccessory.popoverParent = view.panel.popoverHost
      view.searchAccessory.visible = Qt.binding(function () {
        return view.active && view.accessoryShown
      })
    }
    if (view.toolbar) {
      view.toolbar.parent = view.panel.toolbarHost
      view.toolbar.visible = Qt.binding(function () {
        return view.active
      })
    }
  }
}
