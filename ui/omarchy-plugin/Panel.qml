import QtQuick
import QtQuick.Controls
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.Commons
import qs.Ui
import "Trowel"
import "Trowel/ListMerge.js" as ListMerge
import "Trowel/ExtModel.js" as ExtModel

// UI-DESIGN §3 quick panel. Production plugin id (DECISIONS D12/D17). The panel is a shell: the
// layer surface, the field, the footer, the selection and the way back. Each screen is a view
// (Trowel/*View.qml, PHASE11-PLAN 11.1) that owns its list, its pane and the rules for its rows.
Item {
  id: root

  property var shell: null
  property var manifest: null
  property bool opened: false
  // The layer surface stays mapped until the close fade ends (UI-DESIGN §4: 90 ms).
  property bool mapped: false
  property bool navigated: false
  property string selection: ""
  property string phase: "empty"
  property var selectedRow: null
  property bool configKnown: false
  // Stays true until Done even after folders Continue sets onboarded (indexing starts then).
  property bool wizardOpen: false
  // The view on screen: "search", "clipboard", "settings", "keylock", the Phase 9 views
  // ("timers", "procs", "snippets", "snippet-edit", "omarchy", "themes") and Omarchy's "menu".
  property string view: "search"
  readonly property var views: ({
      "search": searchView,
      "clipboard": clipboardView,
      "settings": settingsView,
      "keylock": keylockView,
      "timers": timersView,
      "procs": procsView,
      "snippets": snippetsView,
      "snippet-edit": snippetEditView,
      "omarchy": omarchyView,
      "themes": themesView,
      "menu": menuView,
      "ext": extView,
      "extensions": extensionsView
    })
  readonly property var current: root.views[root.view]
  readonly property alias search: searchView
  readonly property alias client: daemon
  readonly property alias query: query
  readonly property alias toast: actionBar.toast
  readonly property alias actions: actions
  readonly property alias stack: viewStack
  readonly property alias toolbarHost: toolbarHost
  readonly property alias accessoryHost: query.accessoryHost
  // Popovers that hang over the body from the query band (the search accessory's menu and calendar).
  readonly property alias popoverHost: popoverHost
  // ext-ui-4: the search hit a pushed view came from, selected again once the search's rows are back.
  property string keepSelection: ""
  // Views a key binding or the bar can open directly.
  readonly property var summonable: ["clipboard", "settings", "timers", "procs", "snippets", "snippet-edit", "omarchy", "themes", "menu"]
  // The entry point that opened what's on screen (P-D36): "search" for Super+D, else the view a
  // direct summon named. Pop to root restores a session only for the same entry point, so Super+D
  // never lands in a view that was opened directly.
  property string entry: "search"
  // What the last ↵ acted on (debugState and the harness read it).
  property string lastOpened: ""
  // Pop to root (Raycast, oma-cast `LauncherWindow.qml`): reopening within this many seconds of
  // closing keeps the view, query and selection; after it, the panel opens blank. 0 = always blank.
  readonly property int popToRootSeconds: (client.config && client.config.ui && client.config.ui.pop_to_root_seconds !== undefined) ? client.config.ui.pop_to_root_seconds : 90
  property real closedAt: 0
  property real now: Date.now() / 1000
  readonly property string home: Quickshell.env("HOME") || ""

  readonly property string selectedType: {
    if (root.selection === "calc:")
      return "calc"
    var r = root.selectedRow
    return (r && r.rowType) ? r.rowType : ""
  }
  // The footer's Esc: back to the view it came from, or close.
  readonly property var backKey: ["esc", root.stack.depth > 0 || root.current.innerDepth > 0 ? "Back" : "Close"]

  // Field badge: what indexing is doing, not a result count (upstream AppModel.swift activityBadge).
  readonly property string activityBadge: {
    if (client.paused)
      return "Indexing paused"
    var pass = client.activePass
    if (pass)
      return (pass.code ? "Indexing code " : "Indexing ") + Math.floor(pass.done / pass.total * 100) + "%"
    return ""
  }

  readonly property bool needsOnboarding: root.wizardOpen || (root.configKnown && client.config && client.config.onboarded === false)
  readonly property string pluginId: (manifest && manifest.id) ? String(manifest.id) : "io.github.thakurious.trowel"
  // Phase 17.B (D4): one fixed size for every view, 820 × 520 at font base 12 (design system → Anatomy).
  readonly property int panelWidth: Tokens.windowWidth
  readonly property int listWidth: Tokens.listWidth
  readonly property real topFraction: 0.16
  readonly property int maxPanelHeight: Math.min(Tokens.windowHeight, Math.round(panel.height * 0.62))

  ViewStack {
    id: viewStack
  }

  // Settings → Panel Background.
  Binding {
    target: Theme
    property: "panelAlpha"
    value: ({
        "solid": 0.98,
        "clear": 0.80
      })[client.config && client.config.ui ? client.config.ui.panel_background : ""] || 0.94
  }

  // ---- Selection. ----
  // {rowType, rowId} of the list on screen, for ListMerge's selection rules.
  function shownRows() {
    var out = []
    var m = root.current.model
    for (var i = 0; i < m.count; i++) {
      var it = m.get(i)
      out.push({
        rowType: it.rowType,
        rowId: it.rowId
      })
    }
    return out
  }

  function selectableIds(withCalc) {
    return ListMerge.selectable(root.shownRows(), withCalc)
  }

  function selectionStillPresent() {
    if (root.selection === "calc:")
      return root.current.calcShown
    var m = root.current.model
    for (var i = 0; i < m.count; i++) {
      if (m.get(i).rowId === root.selection)
        return true
    }
    return false
  }

  // A reply landed: keep the user's pick if it is still there, else the default (the calculator
  // card, a strong app, or the first row).
  function settle() {
    if (root.keepSelection.length && root.view === "search") {
      var want = root.keepSelection
      var m = root.current.model
      for (var i = 0; i < m.count; i++)
        if (m.get(i).rowId === want) {
          root.keepSelection = ""
          root.selection = want
          root.navigated = true
          break
        }
    }
    if (!root.navigated || !root.selectionStillPresent())
      root.selection = ListMerge.defaultSelection(root.shownRows(), root.current.calcShown)
    root.pickSelected()
  }

  function moveSelection(step) {
    var ids = root.selectableIds(root.current.calcShown)
    if (ids.length === 0)
      return
    var idx = ids.indexOf(root.selection)
    if (idx < 0)
      idx = -1
    idx = Math.max(0, Math.min(ids.length - 1, idx + step))
    root.selection = ids[idx]
    root.navigated = true
    root.keepSelection = ""
    root.current.cancelEnter()
    root.pickSelected()
  }

  function pickSelected() {
    root.current.pick()
  }

  // A click on a row.
  function choose(rowId, focusField) {
    root.keepSelection = ""
    root.selection = rowId
    root.navigated = true
    root.pickSelected()
    if (focusField)
      query.forceActiveFocus()
  }

  // Enter: what the view does with the selection (a clip pastes into the app below, an app
  // launches, a file opens).
  function openSelected() {
    root.lastOpened = root.selection
    root.current.primary()
  }

  function pressEnter(how) {
    root.current.enterKey(how)
  }

  // Ctrl+K: everything the selection can do (ActionPanel), with the keys that do it directly.
  function actionsFor() {
    return root.current.actionsFor()
  }

  function runAction(id) {
    root.current.runAction(id)
    if (actions.visible === false && root.opened)
      query.forceActiveFocus()
  }

  // A confirmation the user can read, then the panel closes.
  function closeWithToast(text) {
    toast.show(text)
    toastClose.restart()
  }

  // ---- Opening, closing and the way back. ----
  // Whether the last session is still remembered (`popToRootSeconds`).
  function remembered() {
    return root.closedAt > 0 && root.popToRootSeconds > 0 && Date.now() / 1000 - root.closedAt < root.popToRootSeconds
  }

  function setView(id) {
    if (root.view !== id)
      root.current.leave()
    root.view = id
  }

  function open(payloadJson) {
    var keep = root.remembered()
    // The bar's "Clipboard history" summons with {"view": "clipboard"}.
    var wanted = ""
    try {
      wanted = JSON.parse(payloadJson || "{}").view || ""
    } catch (e) {}
    if (root.summonable.indexOf(wanted) >= 0) {
      if (keep && root.view === wanted)
        root.reopen()
      else {
        root.entry = wanted
        root.navigate(wanted, {}, "root")
      }
      return
    }
    if (keep && root.entry === "search") {
      root.reopen()
      return
    }
    unmapTimer.stop()
    root.entry = "search"
    actions.visible = false
    root.setView("search")
    viewStack.clear()
    searchView.armedCommand = ""
    root.mapped = true
    root.opened = true
    root.navigated = false
    root.now = Date.now() / 1000
    if (root.needsOnboarding)
      return
    client.panelOpened()
    // Popped to root: a blank search on the All tab.
    searchView.reset()
    Qt.callLater(function () {
      query.forceActiveFocus()
    })
  }

  // Back where the user left it: same view, query and selection, with fresh results.
  function reopen() {
    unmapTimer.stop()
    actions.visible = false
    root.mapped = true
    root.opened = true
    root.now = Date.now() / 1000
    if (root.needsOnboarding)
      return
    client.panelOpened()
    root.current.refresh()
    client.systemCommands()
    Qt.callLater(function () {
      root.current.refocus()
    })
  }

  // Go to a view. mode: "root" starts a fresh trail (a direct summon, Ctrl+, from another view);
  // "push" remembers the view it left so Esc returns to it; "replace" keeps the trail as it is.
  function navigate(id, params, mode) {
    var next = root.views[id]
    if (!next)
      return
    searchView.stopHybrid()
    unmapTimer.stop()
    actions.visible = false
    root.keepSelection = ""
    if (mode === "push")
      viewStack.push({
        "view": root.view,
        "query": query.text,
        "selection": root.selection
      })
    else if (mode === "root")
      viewStack.clear()
    root.setView(id)
    root.mapped = true
    root.opened = true
    root.navigated = false
    root.now = Date.now() / 1000
    root.selection = ""
    root.selectedRow = null
    searchView.armedCommand = ""
    if (root.needsOnboarding)
      return
    query.text = ""
    root.phase = next.phaseName
    client.clearApps()
    client.clearCalc()
    next.enter(params || {})
    Qt.callLater(function () {
      next.focusField()
    })
  }

  function openClipboard(fromSearch) {
    root.navigate("clipboard", {}, fromSearch === true ? "push" : "root")
  }

  function openMenu(node) {
    root.navigate("menu", {
      "node": node
    }, "push")
  }

  // Create/Edit Snippet from any view; Esc returns to that view.
  function openSnippetEditor(snippet) {
    root.navigate("snippet-edit", {
      "snippet": snippet
    }, "push")
  }

  // A snippet with blanks picked in the main list: its own view, filtered to it.
  function openSnippetsFor(text) {
    root.navigate("snippets", {}, "push")
    query.text = text
    root.queryEdited()
  }

  // Saving lands in Snippets with the new one.
  function afterSnippetSaved() {
    var top = viewStack.top()
    if (top && top.view === "snippets")
      root.goBack()
    else
      root.navigate("snippets", {}, "replace")
  }

  // Back to the search it came from, with its query; the row it left from is selected again once the answers that
  // hold it are back (an extension's hit comes after the apps).
  function returnToSearch(text, selection) {
    root.setView("search")
    root.selection = ""
    root.selectedRow = null
    root.navigated = false
    query.text = text
    root.queryEdited()
    root.keepSelection = selection || ""
    root.settle()
    query.forceActiveFocus()
  }

  // Esc / Backspace on an empty field inside a command: back to the view it came from.
  function goBack() {
    if (root.current.back())
      return true
    if (viewStack.depth === 0)
      return false
    actions.visible = false
    var frame = viewStack.pop()
    if (frame.view === "search")
      root.returnToSearch(frame.query, frame.selection)
    else
      root.navigate(frame.view, {}, "replace")
    return true
  }

  // An extension view summoned directly (the bar, the Island, `trowel ext`) has no trail behind it, so
  // Backspace on an empty filter goes to the search instead of doing nothing. Esc still closes.
  function extToSearch() {
    if (root.view !== "ext" || viewStack.depth > 0)
      return false
    root.navigate("search", {}, "root")
    return true
  }

  // Escape steps out one level at a time: the query, then the tab, then the view opened from
  // search, then the panel. Closing never leaves a tab to come back to.
  // A view's breadcrumb icon (design system → SearchBar); extension views use their command's icon.
  function crumbIconFor(v) {
    var icons = {
      "clipboard": "clipboard",
      "settings": "settings",
      "keylock": "keyboard",
      "timers": "timer",
      "procs": "activity",
      "snippets": "braces",
      "snippet-edit": "braces",
      "omarchy": "terminal",
      "themes": "palette",
      "menu": "layout-grid",
      "extensions": "puzzle",
      "ext": "layout-grid"
    }
    if (root.current.crumbIcon !== undefined && root.current.crumbIcon)
      return root.current.crumbIcon
    return icons[v] || ""
  }

  // Ctrl+K from anywhere a view hands the keys (the reading zone of a detail).
  function openActions() {
    actions.actions = root.actionsFor()
    if (actions.actions.length)
      actions.open()
  }

  // Phase 17.B: asks before something that cannot be undone (an extension action's `confirm`, ending a process…).
  function confirm(spec, fn) {
    actions.close()
    confirmSheet.ask(spec, fn)
  }

  // Esc, one step at a time (design system → Keyboard): close a sheet or the action panel, clear the query, leave
  // the kind tab, pop the view, close Trowel.
  function escapeStep() {
    if (confirmSheet.open)
      confirmSheet.cancel()
    else if (actions.visible)
      actions.close()
    else if (root.current.closePopover())
      query.forceActiveFocus()
    else if (query.text.length > 0)
      query.text = ""
    else if (!(root.view === "search" && searchView.leaveTab()) && !root.goBack())
      root.dismiss()
  }

  // Stamps the close for pop to root and re-reads the config (a timeout changed in Settings holds).
  function stampClose() {
    if (!root.opened)
      return
    root.closedAt = Date.now() / 1000
    client.configGet()
  }

  function close() {
    root.stampClose()
    root.opened = false
    unmapTimer.restart()
    root.current.leave()
  }

  function dismiss() {
    actions.visible = false
    // The process sampler runs only while the view is on screen (PHASE9-PLAN §1.2).
    root.current.leave()
    root.stampClose()
    root.opened = false
    unmapTimer.restart()
    if (root.shell && typeof root.shell.hide === "function")
      root.shell.hide(root.pluginId)
  }

  function toggle() {
    if (root.opened)
      root.dismiss()
    else
      root.open("{}")
  }

  // The field changed (or a view wants its rows rebuilt for the text on screen).
  function queryEdited() {
    client.filesExpanded = false
    root.navigated = false
    root.keepSelection = ""
    root.current.queryEdited()
  }

  function runCommand(id) {
    if (id === "clipboard" || id === "settings" || id === "timers" || id === "procs" || id === "snippets" || id === "omarchy" || id === "themes")
      root.navigate(id, {}, "push")
    else if (id === "extensions")
      root.navigate("extensions", {}, "push")
    else if (id.indexOf("ext:") === 0)
      root.runExtCommand(id)
    else if (id === "lock-keyboard")
      root.navigate("keylock", {}, "push")
    else if (id === "menu")
      root.openMenu("root")
    else if (id === "snippet-new")
      root.openSnippetEditor(null)
    else if (id === "timer-start") {
      var spec = client.mainTimerSpec
      if (spec) {
        client.timerStart("", spec.seconds, spec.label)
        root.dismiss()
      }
    } else if (id === "pause-indexing" || id === "resume-indexing") {
      if (id === "pause-indexing")
        client.pause()
      else
        client.resume()
      root.closeWithToast(id === "pause-indexing" ? "Indexing paused" : "Indexing resumed")
    } else if (id === "pause-clipboard" || id === "resume-clipboard") {
      client.clipPause(id === "pause-clipboard" ? 30 : 0)
      root.closeWithToast(id === "pause-clipboard" ? "Clipboard history paused for 30 minutes" : "Clipboard history is recording again")
    }
  }

  // A command an extension registered: its view opens, or its action runs.
  function runExtCommand(id) {
    var cmds = ExtModel.commands(client.extensions)
    for (var i = 0; i < cmds.length; i++) {
      if (cmds[i].id !== id)
        continue
      if (cmds[i].opensView.length)
        root.navigate("ext", {
          "ext": cmds[i].ext,
          "view_id": cmds[i].opensView
        }, "push")
      else {
        client.extRun(cmds[i].ext, "cmd:" + cmds[i].commandKey, cmds[i].action || cmds[i].commandKey, null, null)
        root.dismiss()
      }
      return
    }
  }

  IpcHandler {
    id: ipc
    target: "trowel"
    function open(): void {
      root.open("{}")
    }
    function close(): void {
      root.dismiss()
    }
    function toggle(): void {
      root.toggle()
    }
    function clipboard(): void {
      if (root.opened && root.view === "clipboard")
        root.dismiss()
      else
        root.open('{"view": "clipboard"}')
    }
    function apps(): void {
      root.open("{}")
    }
    function settings(): void {
      if (root.opened && root.view === "settings")
        root.dismiss()
      else
        root.open('{"view": "settings"}')
    }
    // `omarchy-shell trowel ext <extension> <view>`: opens an extension's view (the bar widget of an extension).
    function ext(extension: string, view: string): void {
      root.navigate("ext", {
        "ext": extension,
        "view_id": view
      }, "root")
    }
    function desk(view: string): void {
      if (root.opened && root.view === view)
        root.dismiss()
      else
        root.open(JSON.stringify({
          "view": view
        }))
    }
    // Debugging without keystrokes: `omarchy-shell trowel debugState` etc.
    function debugState(): string {
      var seen = root.current.debugRows()
      return JSON.stringify({
        view: root.view,
        phase: root.phase,
        selection: root.selection,
        type: root.selectedType,
        list: root.current.debugList,
        modelRows: seen.rows,
        clipCount: client.clipModel.count,
        rowsCount: client.rows.count,
        delegates: seen.delegates,
        query: query.text
      })
    }
    function debugType(text: string): void {
      query.text = text
      root.queryEdited()
    }
    function debugCommand(id: string): void {
      root.runCommand(id)
    }
  }

  // P-D29: the Dynamic Island under the bar (the keyboard lock, timers, any `trowel island post`).
  Island {
    client: daemon
    barHeight: Style.bar.sizeHorizontal || 26
    onOpenView: function (spec) {
      root.navigate("ext", {
        "ext": spec.ext,
        "view_id": spec.view_id,
        "params": spec.params || ({})
      }, "root")
    }
  }

  Timer {
    id: toastClose
    interval: 450
    onTriggered: root.dismiss()
  }

  Timer {
    // Every second while a one-time code counts down in the clipboard view (D38).
    interval: root.view === "clipboard" && client.clips.some(function (c) {
      return !!c.expires_at
    }) ? 1000 : 30000
    repeat: true
    running: root.opened
    onTriggered: root.now = Date.now() / 1000
  }

  Client {
    id: daemon
    clientName: "panel"
    showWeaker: searchView.showWeaker
    onConfigArrived: function (cfg) {
      root.configKnown = true
      if (cfg && cfg.onboarded === false)
        root.wizardOpen = true
      if (root.opened && root.needsOnboarding)
        Qt.callLater(function () {
          onboard.forceActiveFocus()
        })
    }
    onHelloOkChanged: function () {
      if (client.helloOk && root.opened && !root.needsOnboarding && query.text.length)
        Qt.callLater(function () {
          root.queryEdited()
        })
    }
    // Protocol v5: an `ext_push` with no session (a toast's button) pushes onto what is on screen: an extension view
    // takes it into its trail, any other view is left for the extension's with Esc back to it.
    onExtPush: function (msg) {
      if (!root.opened || (msg.view_session !== null && msg.view_session !== undefined))
        return
      if (root.view === "ext")
        extView.pushView(msg.view_id, msg.params || ({}), msg.ext)
      else
        root.navigate("ext", {
          "ext": msg.ext,
          "view_id": msg.view_id,
          "params": msg.params || ({})
        }, "push")
    }
    onExtToast: function (msg) {
      if (root.opened)
        toast.show(msg.text, msg.action, msg.ext, msg.style, msg.ttl_ms, msg.toast_id)
    }
    // What no single view owns: the views listen for the rest.
    onOpFailed: function (op, error) {
      if (op === "snippet_paste" || op === "system_run" || op === "timer_start" || op === "snippet_import" || op === "snippet_export")
        toast.show(error.message || "Couldn't do that")
    }
    onOpDone: function (op, msg) {
      if (op.indexOf("timer_") === 0 && op !== "timer_parse")
        client.timerList()
      else if (op === "system_run" && msg.state !== undefined && msg.state !== null) {
        client.systemCommands()
        var r = root.selectedRow
        root.closeWithToast((r && r.name ? r.name.replace(/^Toggle /, "") : "Done") + (msg.state ? " on" : " off"))
      }
    }
  }

  Timer {
    id: unmapTimer
    // One frame past the close animation.
    interval: Motion.closeMs + 17
    repeat: false
    onTriggered: {
      if (!root.opened)
        root.mapped = false
    }
  }

  PanelWindow {
    id: panel
    visible: root.mapped
    color: "transparent"
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.namespace: "trowel-panel"
    WlrLayershell.layer: WlrLayer.Overlay
    // Keyboard goes back to the app at the *start* of the close (UI-DESIGN §4).
    WlrLayershell.keyboardFocus: root.opened ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None
    anchors {
      top: true
      bottom: true
      left: true
      right: true
    }

    MouseArea {
      anchors.fill: parent
      enabled: root.opened
      onClicked: root.dismiss()
    }

    Shortcut {
      sequence: "Escape"
      enabled: root.opened && root.needsOnboarding
      onActivated: root.dismiss()
    }
    Shortcut {
      sequences: ["Return", "Enter"]
      enabled: root.opened && root.needsOnboarding
      onActivated: onboard.next()
    }

    Item {
      id: card
      width: Math.min(root.panelWidth, panel.width - 24)
      // Hidden search chrome still reports implicitHeight, so onboarding sizes the card itself
      // (UI-DESIGN §3 max 560). Empty search is the query field only.
      height: root.maxPanelHeight
      x: Math.round((panel.width - width) / 2)
      readonly property int restY: Math.round(panel.height * root.topFraction)
      y: root.opened ? restY : restY - 8
      layer.enabled: false

      Behavior on y {
        NumberAnimation {
          duration: root.opened ? Motion.base : Motion.closeMs
          easing.type: Easing.Bezier
          easing.bezierCurve: root.opened ? Motion.easeOut : Motion.easeIn
        }
      }

      Behavior on height {
        enabled: !root.needsOnboarding
        NumberAnimation {
          duration: Motion.heightMs
          easing.type: Motion.heightEasing
        }
      }

      scale: root.opened ? 1 : 0.98
      opacity: root.opened ? 1 : 0
      transformOrigin: Item.Top
      Behavior on opacity {
        NumberAnimation {
          duration: root.opened ? Motion.base : Motion.closeMs
          easing.type: Easing.Bezier
          easing.bezierCurve: root.opened ? Motion.easeOut : Motion.easeIn
        }
      }
      Behavior on scale {
        NumberAnimation {
          duration: root.opened ? Motion.base : Motion.closeMs
          easing.type: Easing.Bezier
          easing.bezierCurve: root.opened ? Motion.easeOut : Motion.easeIn
        }
      }

      Rectangle {
        id: fill
        anchors.fill: parent
        radius: Math.max(Style.cornerRadius, 0) > 0 ? Tokens.radiusWindow : 0
        color: Tokens.window
        clip: true
        border.width: 1
        border.color: Tokens.border

        MouseArea {
          anchors.fill: parent
          onClicked: {
            if (!root.needsOnboarding)
              query.forceActiveFocus()
          }
        }

        // Above the body and the bands, under the action panel and the confirm sheet.
        Item {
          id: popoverHost
          z: 3
          anchors.fill: parent
        }

        ConfirmSheet {
          id: confirmSheet
          z: 6
          anchors.fill: parent
          onFinished: query.forceActiveFocus()
        }

        ActionPanel {
          id: actions
          z: 4
          title: root.selectedRow ? String(root.selectedRow.title || root.selectedRow.name || "") : ""
          anchors.right: parent.right
          anchors.bottom: parent.bottom
          anchors.rightMargin: 8
          anchors.bottomMargin: Tokens.actionBarHeight + 6
          onTriggered: function (id) {
            root.runAction(id)
          }
          onClosed: query.forceActiveFocus()
        }

        Onboarding {
          id: onboard
          z: 2
          visible: root.needsOnboarding
          anchors.fill: parent
          client: daemon
          onFinished: {
            root.wizardOpen = false
            root.configKnown = true
            client.configGet()
            query.forceActiveFocus()
            client.panelOpened()
          }
        }

        Column {
          id: searchCol
          visible: !root.needsOnboarding
          enabled: !root.needsOnboarding
          width: parent.width

        Column {
          id: fieldCol
          width: parent.width
          z: 1

          QueryField {
            id: query
            // Above the scope strip and the body: the search accessory's popover hangs over them.
            z: 2
            width: parent.width
            accessoryWidth: root.current.accessoryShown && root.current.searchAccessory ? root.current.searchAccessory.implicitWidth : 0
            codeMode: searchView.codeMode
            crumb: root.current.crumb
            crumbIcon: root.crumbIconFor(root.view)
            pushed: viewStack.depth > 0 || root.current.innerDepth > 0
            fieldVisible: root.current.fieldShown !== false
            loading: !!root.current.loading
            onBackClicked: root.escapeStep()
            hybridPending: root.phase === "words"
            countText: root.activityBadge
            placeholder: root.current.placeholder
            onTextEdited: root.queryEdited()
            onKeyPressed: function (event) {
              var ctrl = event.modifiers & Qt.ControlModifier
              var shift = event.modifiers & Qt.ShiftModifier
              if (query.composing() && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Up || event.key === Qt.Key_Down || event.key === Qt.Key_Escape))
                return
              // A confirm sheet takes every key while it is open: ↵ confirms, Esc cancels.
              if (confirmSheet.open) {
                if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                  confirmSheet.confirm()
                else if (event.key === Qt.Key_Escape)
                  confirmSheet.cancel()
                event.accepted = true
                return
              }
              if (ctrl && event.key === Qt.Key_W) {
                root.dismiss()
                event.accepted = true
              } else if (root.current.key(event)) {
                event.accepted = true
              } else if (event.key === Qt.Key_Escape) {
                root.escapeStep()
                event.accepted = true
              } else if (event.key === Qt.Key_Backspace && query.text.length === 0 && (root.goBack() || root.extToSearch() || (root.view === "search" && searchView.codeMode && searchView.leaveTab()))) {
                event.accepted = true
              } else if (ctrl && event.key === Qt.Key_Comma) {
                // Ctrl+, opens Settings from anywhere in the panel, as in Raycast.
                if (root.view !== "settings")
                  root.navigate("settings", {}, root.view === "search" ? "push" : "root")
                event.accepted = true
              } else if (ctrl && event.key === Qt.Key_K) {
                actions.actions = root.actionsFor()
                if (actions.actions.length)
                  actions.open()
                event.accepted = true
              } else if (ctrl && shift && event.key === Qt.Key_P) {
                root.current.togglePin()
                event.accepted = true
              } else if (ctrl && event.key === Qt.Key_Delete) {
                root.current.deleteRow()
                event.accepted = true
              } else if (event.key === Qt.Key_Down || (ctrl && event.key === Qt.Key_N)) {
                root.moveSelection(root.current.rowStep)
                event.accepted = true
              } else if (event.key === Qt.Key_Up || (ctrl && event.key === Qt.Key_P)) {
                root.moveSelection(-root.current.rowStep)
                event.accepted = true
              } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                root.pressEnter(ctrl ? "ctrl" : (shift ? "shift" : "plain"))
                event.accepted = true
              } else if (ctrl && event.key === Qt.Key_C && (root.navigated || root.selectedType === "calc") && !query.hasSelectedText()) {
                root.current.copyKey()
                event.accepted = true
              } else if (event.key === Qt.Key_Tab && !ctrl) {
                root.current.cycleTabs(1)
                event.accepted = true
              } else if (event.key === Qt.Key_Backtab) {
                root.current.cycleTabs(-1)
                event.accepted = true
              }
            }
          }

          // The strip under the field: the view's tabs, chips or sort pills.
          Item {
            width: parent.width
            height: visible ? Tokens.scopeBarHeight : 0
            // Paints the panel's fill, like the search bar and ActionBar (rows scrolled out of the list).
            Rectangle {
              anchors.fill: parent
              color: Tokens.window
            }
            visible: root.phase !== "empty" && root.current.toolbar !== null && root.current.toolbarShown
            Item {
              id: toolbarHost
              anchors.fill: parent
            }
            Row {
              visible: root.current.tabHint.length > 0 && root.current.toolbarShown
              anchors.right: parent.right
              anchors.rightMargin: 16
              anchors.verticalCenter: parent.verticalCenter
              spacing: 4
              Keycap {
                label: "tab"
              }
              Text {
                text: root.current.tabHint
                color: Tokens.textTertiary
                anchors.verticalCenter: parent.verticalCenter
                Component.onCompleted: Type.apply(this, Type.caption)
              }
            }
            Rectangle {
              anchors.left: parent.left
              anchors.right: parent.right
              anchors.bottom: parent.bottom
              height: 1
              color: Tokens.border
            }
          }

          Banner {
            visible: client.bannerText.length > 0
            width: parent.width - 24
            anchors.horizontalCenter: parent.horizontalCenter
            text: client.bannerText
            action: client.connected ? "" : "Start"
            onActionClicked: client.startDaemon()
          }
        }

        Item {
          id: bodyCol
          width: parent.width
          height: Math.max(180, card.height - fieldCol.implicitHeight - actionBar.implicitHeight)
          clip: true

          SearchView {
            id: searchView
            panel: root
          }
          ClipboardView {
            id: clipboardView
            panel: root
          }
          SettingsView {
            id: settingsView
            panel: root
          }
          KeyLockView {
            id: keylockView
            panel: root
          }
          TimersView {
            id: timersView
            panel: root
          }
          ProcsView {
            id: procsView
            panel: root
          }
          SnippetsView {
            id: snippetsView
            panel: root
          }
          SnippetEditView {
            id: snippetEditView
            panel: root
          }
          OmarchyView {
            id: omarchyView
            panel: root
          }
          ThemesView {
            id: themesView
            panel: root
          }
          MenuView {
            id: menuView
            panel: root
          }
          ExtensionView {
            id: extView
            panel: root
          }
          ExtensionsView {
            id: extensionsView
            panel: root
          }
        }

        ActionBar {
          id: actionBar
          width: parent.width
          status: root.current.statusText
          statusIcon: root.current.statusIcon || ""
          footerKeys: root.current.footerKeys
          onPrimaryClicked: root.pressEnter("plain")
          onActionsClicked: {
            actions.actions = root.actionsFor()
            if (actions.actions.length)
              actions.open()
          }
          toast.onActionTriggered: function (ext, actionId) {
            client.extRun(ext, "toast", actionId, null, null)
          }
        }
        }
      }
    }
  }

  Process {
    id: appProc
    command: ["quickshell", "-p", Qt.resolvedUrl("../app").toString().replace(/^file:\/\//, "")]
    running: false
  }
}
