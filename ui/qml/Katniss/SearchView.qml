import QtQuick
import Quickshell
import Quickshell.Io
import "ListMerge.js" as ListMerge
import "ExtModel.js" as ExtModel

// The main search (UI-DESIGN §3): apps, commands, snippets, a calculator and files in one list;
// Home when the field is empty (D37). Kind tabs (Tab, Ctrl+1…7) filter it to files.
ViewBase {
  id: view
  viewId: "search"
  phaseName: "empty"
  model: view.client.rows
  listView: list
  topInset: calc.visible ? calc.height + 12 : 0
  calcShown: view.showCalc
  tabHint: "Type"
  // A source's prefix makes the kind tabs meaningless.
  toolbarShown: !view.client.extPrefix
  readonly property alias tabs: tabs
  property bool codeMode: false
  property bool showWeaker: false
  property var preview: ({})
  // A system command that confirms (Log Out, Restart, Shut Down): the first ↵ only arms it.
  property string armedCommand: ""
  // ↵ pressed while the launcher answer for the text on screen was still out: run it once that
  // answer lands, or after 150 ms (PHASE11-PLAN 11.4). Holds the modifiers' intent.
  property string deferredEnter: ""
  readonly property alias ops: snippetOps
  // Launcher sources join the All tab only; a kind tab or code search is files alone.
  readonly property bool launcherOn: view.active && tabs.current === "all" && !view.codeMode
  readonly property bool showCalc: view.launcherOn && view.panel.phase !== "empty" && view.client.calcResult !== null
  // A source's prefix (`! hello`) makes the field that source's: its name in the crumb, its hint.
  crumb: view.client.extPrefix ? view.client.extPrefix.name : ""
  placeholder: view.client.extPrefix && view.client.extPrefix.placeholder.length ? view.client.extPrefix.placeholder : view.codeMode ? "Search your code" : (tabs.current === "all" ? "Search apps, commands and files…" : "Describe it: “payment error screenshot”, “zebra in a video”…")

  // Empty and error states (05-views-panel → Search, Empty / error). Never a centred "Searching…": while words or a
  // source's prefix search run, the body keeps what it shows and the loading bar under the field says it's working.
  readonly property bool searching: {
    var phase = view.panel.phase
    if (phase === "words")
      return true
    return phase === "ext" && !(view.client.extPrefix && view.client.extMatched.length)
  }
  readonly property bool loading: view.searching && view.client.helloOk
  emptyTitle: {
    var phase = view.panel.phase
    // The daemon is down (the banner above says so): never "Searching…" forever.
    if (!view.client.helloOk)
      return view.client.connected ? "Connecting to Katniss…" : "Katniss's index isn't running"
    if (phase === "home")
      return "Type to search apps, commands and files"
    if (phase === "codeHint")
      return "Search your code"
    if (phase === "codeOff")
      return "Code search is off"
    if (view.searching)
      return ""
    if (phase === "ext")
      return view.client.extPrefix ? "Nothing from " + view.client.extPrefix.name : ""
    var q = view.query.text.replace(/^\s*code:\s*/, "").replace(/^\s+|\s+$/g, "")
    if (q.length > 40)
      q = q.substring(0, 40) + "…"
    return "No results for \u201c" + q + "\u201d"
  }
  emptyDetail: {
    var phase = view.panel.phase
    if (!view.client.helloOk)
      return view.client.connected ? "" : "Press Start above. Search needs it, and starts it again by itself next time."
    if (phase === "home")
      return "Apps you open show up here. Ctrl+K on any app or command pins it."
    if (view.searching || phase === "ext")
      return ""
    if (view.codeMode)
      return "Try saying what the code does, or a name that's in it."
    return "Try fewer words, or what you'd see or hear in it."
  }
  readonly property string emptyIcon: {
    if (!view.client.helloOk)
      return view.client.connected ? "loader-circle" : "triangle-alert"
    if (view.codeMode || view.panel.phase === "codeHint" || view.panel.phase === "codeOff")
      return "code"
    return "search"
  }
  // The view's own empty state (with its icon) instead of ViewBase's.
  showEmpty: false

  // Footer, left: `upstream/Sources/DigUpApp/SearchPanelView.swift:131` statusText.
  statusText: {
    var phase = view.panel.phase
    if (!view.client.helloOk)
      return ""
    if (phase === "words") {
      // Rows on screen already: the field's hairline says meaning search is still running (11.6).
      if (view.client.rows.count > 0 || view.showCalc)
        return ""
      var st = view.client.status || {}
      return st.worker === "starting" ? "Matching words; meaning search is warming up…" : "Matching words…"
    }
    if (phase === "empty" || phase === "home" || phase === "ext")
      return ""
    var code = view.codeMode || view.client.lastSearchCode
    var prog = (view.client.status && view.client.status.code) ? view.client.status.code : null
    if (code && prog && prog.total > 0 && prog.done < prog.total)
      return "Still reading code (" + Math.floor(prog.done / prog.total * 100) + "%): some isn't in yet"
    var count = 0
    var groups = view.client.groups || []
    for (var i = 0; i < groups.length; i++)
      count += (groups[i].rows || []).length
    var weaker = (view.client.weaker || []).length
    return (count === 1 ? "1 result" : count + " results") + (code ? " in your code" : "") + (weaker > 0 ? " · " + weaker + " weaker" : "")
  }

  // `SearchPanelView.swift` keysText, with Ctrl for ⌘.
  footerKeys: {
    var r = view.panel.selectedRow
    switch (view.panel.selectedType) {
    case "calc":
      return [["↵", "Copy"], ["ctrl ↵", "Paste"], ["ctrl K", "Actions"]]
    case "app":
      return [["↵", "Open"], ["ctrl K", "Actions"]]
    case "command":
      if (r && r.confirm)
        return [["↵", view.armedCommand === view.panel.selection ? "Confirm " + r.name : r.name]]
      return [["↵", (r && r.raw && r.raw.system) ? "Run" : "Open"]]
    case "snippet":
      return [["↵", "Paste"], ["ctrl ↵", "Copy"], ["ctrl K", "Actions"]]
    case "row":
      return [["↵", "Open"], ["ctrl ↵", "Reveal"], ["ctrl Y", "Quick Look"], ["ctrl K", "Actions"]]
    case "extrow":
      var acts = (r && r.actions) || []
      return (acts.length ? [["↵", acts[0].label]] : []).concat(acts.length > 1 ? [["ctrl K", "Actions"]] : [])
    default:
      // Nothing selected (no results, an empty Home): no primary to show.
      if (!view.panel.selection.length)
        return []
      return [["↵", "Open"], ["ctrl ↵", "Reveal"], ["ctrl Y", "Quick Look"], ["ctrl C", "Copy"]]
    }
  }

  SnippetOps {
    id: snippetOps
    panel: view.panel
    pane: snippetPane
    viewId: view.viewId
  }

  Timer {
    id: hybridTimer
    interval: 120
    repeat: false
    onTriggered: view.runHybrid()
  }

  Timer {
    id: enterTimer
    interval: 150
    repeat: false
    onTriggered: view.flushEnter(true)
  }

  Process {
    id: lookProc
    command: ["env", "KATNISS_PANEL_SURFACE=quicklook", "quickshell", "-p", Qt.resolvedUrl("../app").toString().replace(/^file:\/\//, "")]
    running: false
  }

  // ---- Entering and typing. ----
  // Super+D: a blank search on the All tab.
  function reset() {
    tabs.current = "all"
    view.query.text = ""
    view.panel.queryEdited()
  }

  function stopHybrid() {
    hybridTimer.stop()
  }

  function queryEdited() {
    view.deferredEnter = ""
    view.armedCommand = ""
    var panel = view.panel
    var client = view.client
    var trimmed = view.query.text.replace(/^\s+|\s+$/g, "")
    // Typing "code:" picks the Code tab; the tab alone is enough too.
    var prefixed = trimmed.indexOf("code:") === 0
    if (prefixed && tabs.current !== "code")
      tabs.current = "code"
    view.codeMode = tabs.current === "code"
    var text = prefixed ? trimmed.replace(/^code:\s*/, "") : trimmed
    client.kinds = tabs.kindsFor(tabs.current)
    if (trimmed.length === 0) {
      client.extClear()
      panel.phase = "empty"
      client.counts = ({})
      client.countsText = ""
      client.groups = []
      client.weaker = []
      client.clearApps()
      client.clearCalc()
      hybridTimer.stop()
      // Home (D37): pinned, running and recent on the All tab.
      if (tabs.current === "all" && !view.codeMode && client.hasApps) {
        panel.phase = "home"
        client.homeQuery()
        panel.settle()
        return
      }
      client.homeMode = false
      client.syncModel()
      return
    }
    client.homeMode = false
    // A source's prefix claims the whole query: no apps, no files, no calculator.
    if (view.launcherOn && ExtModel.prefixSource(client.extensions, trimmed)) {
      client.launcherQuery = ""
      client.clearApps()
      client.clearCalc()
      hybridTimer.stop()
      panel.phase = "ext"
      client.extQuery(trimmed)
      client.syncModel()
      panel.settle()
      return
    }
    view.askLauncher(text)
    if (view.launcherOn)
      client.extQuery(trimmed)
    else
      client.extClear()
    if (view.codeMode && text.length === 0) {
      panel.phase = "codeHint"
      client.groups = []
      client.weaker = []
      client.syncModel()
      return
    }
    panel.phase = "words"
    client.typing(text, view.codeMode)
    client.search(text, "keyword", view.codeMode, true)
    hybridTimer.restart()
  }

  // Apps and the calculator for the same text, each with its own gen (Client.qml).
  function askLauncher(text) {
    var client = view.client
    if (!view.launcherOn || !text.length) {
      client.launcherQuery = ""
      client.clearApps()
      client.syncModel()
      client.clearCalc()
      return
    }
    client.launcherQuery = text
    // A typed timer ("25m tea", "at 15:30") and a snippet keyword (";sig") join the list.
    if (client.hasDesk && /^(timer\b|countdown\b|at\s+\d|\d)/i.test(text))
      client.timerParse(text, "main")
    else
      client.mainTimerSpec = null
    if (client.hasDesk && text.length <= 32 && !/\s/.test(text))
      client.snippetKeyword(text)
    else
      client.keywordSnippets = []
    client.syncModel()
    view.panel.settle()
    if (client.hasApps)
      client.appsQuery(text)
    if (client.hasCalc)
      client.calc(text, false)
  }

  function runHybrid() {
    var trimmed = view.query.text.replace(/^\s+|\s+$/g, "")
    var text = trimmed.replace(/^code:\s*/, "")
    if (text.length === 0)
      return
    view.client.kinds = tabs.kindsFor(tabs.current)
    view.client.search(text, "hybrid", view.codeMode, false)
  }

  // A kind tab was picked (Tab, Ctrl+1…7 or a click): the same query again, filtered.
  function tabPicked(id) {
    var panel = view.panel
    if (id !== "code" && view.query.text.replace(/^\s+/, "").indexOf("code:") === 0)
      view.query.text = view.query.text.replace(/^\s*code:\s*/, "")
    panel.selection = ""
    panel.selectedRow = null
    view.preview = ({})
    panel.navigated = false
    view.codeMode = id === "code"
    view.client.kinds = tabs.kindsFor(id)
    var text = view.query.text.replace(/^\s+|\s+$/g, "").replace(/^code:\s*/, "")
    if (!text.length) {
      panel.queryEdited()
      return
    }
    // `launcherOn` follows `tabs.current`, which FilterBar set before emitting `picked`.
    view.askLauncher(text)
    // Same text: its vector is cached, so go straight to the full search. A keyword pass
    // first showed other rows and counts for a moment.
    hybridTimer.stop()
    view.client.search(text, "hybrid", view.codeMode, false)
  }

  // Back to the All tab from a kind tab or code search (which "code:" makes sticky).
  function leaveTab() {
    if (tabs.current === "all")
      return false
    tabs.current = "all"
    view.tabPicked("all")
    return true
  }

  function cycleTabs(step) {
    tabs.cycle(step)
    return true
  }

  // "Show all N files": lift the cap for this text and keep the selection where the fold was.
  function showAllFiles() {
    var panel = view.panel
    var ids = panel.selectableIds(view.showCalc)
    var at = ids.indexOf(ListMerge.MORE_FILES)
    view.client.filesExpanded = true
    view.client.syncModel()
    var after = panel.selectableIds(view.showCalc)
    panel.selection = after[Math.max(0, at)] || ""
    panel.navigated = true
    panel.pickSelected()
  }

  // ---- Selection. ----
  function pick() {
    var panel = view.panel
    var client = view.client
    if (panel.selection === "calc:") {
      panel.selectedRow = null
      return
    }
    var app = client.rowIndex[panel.selection]
    if (app && (app.rowType === "app" || app.rowType === "command" || app.rowType === "snippet" || app.rowType === "extrow")) {
      panel.selectedRow = app
      return
    }
    for (var i = 0; i < client.rows.count; i++) {
      var it = client.rows.get(i)
      if (it.rowId === panel.selection && it.rowType === "row") {
        panel.selectedRow = it
        view.preview = ({})
        if (it.segment_id)
          client.preview(it.segment_id, 450)
        return
      }
    }
    panel.selectedRow = null
  }

  // ---- Enter. ----
  // If the rows on screen answer an older text (the launcher's answer for this one is still out)
  // and the user hasn't picked a row, wait for it (11.4).
  function enterKey(how) {
    if (!view.panel.navigated && view.client.launcherPending) {
      view.deferredEnter = how
      enterTimer.restart()
    } else
      view.enterNow(how)
  }

  function enterNow(how) {
    if (how === "ctrl")
      view.secondary()
    else if (how === "shift")
      view.tertiary()
    else
      view.panel.openSelected()
  }

  // Shift+↵: an extension hit's tertiary action; nothing else in the search has one.
  function tertiary() {
    if (view.panel.selectedType === "extrow")
      view.runExt("shift+enter")
  }

  // Runs a deferred ↵ once nothing it waits for is out (or when its timer gives up).
  function flushEnter(force) {
    if (!view.deferredEnter.length || (!force && view.client.launcherPending))
      return
    var how = view.deferredEnter
    view.deferredEnter = ""
    enterTimer.stop()
    if (!view.panel.opened || !view.active)
      return
    view.enterNow(how)
  }

  function cancelEnter() {
    view.deferredEnter = ""
  }

  // The calculator copies, an app launches, a file opens.
  function primary() {
    var panel = view.panel
    var client = view.client
    var t = panel.selectedType
    if (t === "calc") {
      view.copyCalc("copy")
      return
    }
    if (t === "app") {
      client.appLaunch(panel.selectedRow.appId, "", client.launcherQuery)
      panel.dismiss()
      return
    }
    if (t === "command") {
      var cmd = panel.selectedRow
      // An Omarchy menu row (D35): a submenu opens the menu there, an action runs.
      if (cmd.raw && cmd.raw.menu) {
        if (cmd.raw.opens)
          panel.openMenu(cmd.raw.opens)
        else {
          client.systemRun(cmd.commandId)
          panel.dismiss()
        }
        return
      }
      if (cmd.raw && cmd.raw.system) {
        if (!cmd.confirm || view.armedCommand === cmd.rowId)
          client.commandRun(cmd.commandId, client.launcherQuery)
        view.runSystem(cmd)
        return
      }
      client.commandRun(cmd.commandId, client.launcherQuery)
      panel.runCommand(cmd.commandId)
      return
    }
    if (t === "snippet") {
      snippetOps.paste(panel.selectedRow, "paste")
      return
    }
    if (t === "extrow") {
      view.runExt("enter")
      return
    }
    if (panel.selection === client.weakerId) {
      client.showWeaker = !client.showWeaker
      view.showWeaker = client.showWeaker
      return
    }
    if (panel.selection === ListMerge.MORE_FILES) {
      view.showAllFiles()
      return
    }
    if (panel.selectedRow)
      client.openRow(panel.selectedRow)
    panel.dismiss()
  }

  function secondary() {
    var panel = view.panel
    var t = panel.selectedType
    if (t === "calc") {
      view.copyCalc("paste")
      return
    }
    if (t === "snippet") {
      snippetOps.paste(panel.selectedRow, "copy")
      return
    }
    if (t === "extrow") {
      view.runExt("ctrl+enter")
      return
    }
    if (t === "app")
      return
    if (panel.selectedRow)
      view.client.revealRow(panel.selectedRow)
    panel.dismiss()
  }

  // A row from an extension: the action its key names runs, then the panel closes.
  function runExt(name) {
    var r = view.panel.selectedRow
    var a = ExtModel.actionForKey(r, name)
    if (!a)
      return
    view.runExtAction(r, a)
  }

  // ext-ui-4 (contract §5): an action that carries `push` opens that extension view on top of the search, with no
  // round trip; Esc / ⌫ come back to the same query with this hit selected. Any other action runs and closes.
  function runExtAction(r, a) {
    if (a.push && a.push.view_id) {
      view.panel.navigate("ext", {
        "ext": r.extId,
        "view_id": a.push.view_id,
        "params": a.push.params || ({})
      }, "push")
      return
    }
    view.client.extRun(r.extId, r.itemId, a.id, null, null)
    view.panel.dismiss()
  }

  // Ctrl+C: the selection's primary text — a file's path, the calculator's result, a snippet's text, an extension
  // hit's `ctrl+c` action. An app or a command has none.
  function copyKey() {
    var t = view.panel.selectedType
    if (t === "row") {
      view.client.copyPath(view.panel.selectedRow)
      view.panel.toast.show("Copied the path")
    } else if (t === "calc")
      view.copyCalc("copy")
    else if (t === "snippet")
      view.secondary()
    else if (t === "extrow")
      view.runExt("ctrl+c")
  }

  function copyCalc(mode) {
    var r = view.client.calcResult
    if (!r)
      return
    if (mode === "paste") {
      view.panel.dismiss()
      view.client.calcCopy(r.copy, r.expr, "paste")
      return
    }
    view.client.calcCopy(r.copy, r.expr, "copy")
    view.panel.closeWithToast("Copied " + r.copy)
  }

  // A system command from the main list (P-D31). Toggles report their new state; session
  // commands want ↵ twice.
  function runSystem(r) {
    var id = r.raw.system
    if (r.confirm && view.armedCommand !== r.rowId) {
      view.armedCommand = r.rowId
      view.panel.toast.show("Press ↵ again to " + r.name.toLowerCase())
      return
    }
    view.armedCommand = ""
    view.client.systemRun(id)
    if (r.accessory === "On" || r.accessory === "Off")
      return
    view.panel.dismiss()
  }

  function quickLook() {
    var row = view.panel.selectedRow
    if (!row)
      return
    if (row.segment_id)
      view.client.quickLook(row.segment_id)
    lookProc.running = true
  }

  // ---- Home pins (D37). ----
  function pinnable(r) {
    return !!r && r.rowType === "command" && r.rowId === "cmd:" + r.commandId && !(r.raw && (r.raw.menu || r.raw.system))
  }

  function pinAction(itemId) {
    return {
      "id": "pin",
      "label": view.client.isPinned(itemId) ? "Unpin from Home" : "Pin to Home",
      "keys": "ctrl shift P"
    }
  }

  // Pin or unpin, then redraw Home if it's on screen.
  function togglePinned(itemId, name) {
    var pinned = view.client.isPinned(itemId)
    view.client.homePin(itemId, !pinned)
    view.panel.toast.show(pinned ? name + " unpinned" : name + " pinned to Home")
  }

  function togglePin() {
    var r = view.panel.selectedRow
    if (view.panel.selectedType === "app")
      view.togglePinned("app:" + r.appId, r.name)
    else if (view.panel.selectedType === "command" && view.pinnable(r))
      view.togglePinned("cmd:" + r.commandId, r.name)
  }

  // Ctrl+Shift+↑/↓ on a pinned Home row moves it.
  function movePinned(step) {
    var client = view.client
    if (!client.homeMode || !view.panel.selectedRow)
      return false
    var r = view.panel.selectedRow
    var itemId = r.rowType === "app" ? "app:" + r.appId : (r.rowType === "command" ? "cmd:" + r.commandId : "")
    var pins = client.homePins
    for (var i = 0; i < pins.length; i++)
      if (pins[i].item_id === itemId) {
        var to = Math.max(0, Math.min(pins.length - 1, i + step))
        if (to !== i)
          client.homePin(itemId, true, to)
        view.panel.navigated = true
        return true
      }
    return false
  }

  // ---- Ctrl+K. ----
  function actionsFor() {
    var t = view.panel.selectedType
    var r = view.panel.selectedRow
    var client = view.client
    if (t === "calc") {
      var c = client.calcResult || {}
      var out = [{
          "id": "copy",
          "label": "Copy " + (c.copy || ""),
          "keys": "↵"
        }, {
          "id": "paste",
          "label": "Paste " + (c.copy || ""),
          "keys": "ctrl ↵"
        }]
      var alts = c.alts || []
      for (var i = 0; i < alts.length; i++)
        out.push({
          "id": "alt:" + i,
          "label": "Copy " + alts[i].label + ": " + alts[i].copy
        })
      return out
    }
    if (t === "command") {
      var co = [{
          "id": "open",
          "label": (r.confirm ? "Run " : "Open ") + r.name,
          "keys": "↵"
        }]
      // Home (D37): built-in commands can be pinned; running timers and menu rows can't.
      if (view.pinnable(r))
        co.push(view.pinAction("cmd:" + r.commandId))
      return co
    }
    if (t === "snippet")
      return snippetOps.actions()
    if (t === "app") {
      var acts = [{
          "id": "open",
          "label": "Open " + r.name,
          "keys": "↵"
        }]
      var desk = (r.raw && r.raw.actions) ? r.raw.actions : []
      for (var j = 0; j < desk.length; j++)
        acts.push({
          "id": "action:" + desk[j].id,
          "label": desk[j].name || desk[j].id
        })
      acts.push(view.pinAction("app:" + r.appId))
      acts.push({
        "id": "hide",
        "label": "Hide from the launcher"
      })
      return acts
    }
    if (t === "extrow")
      return ExtModel.panelActions(r)
    if (t === "row")
      return [{
          "id": "open",
          "label": "Open",
          "keys": "↵"
        }, {
          "id": "reveal",
          "label": "Show in folder",
          "keys": "ctrl ↵"
        }, {
          "id": "look",
          "label": "Quick Look",
          "keys": "ctrl Y"
        }, {
          "id": "copypath",
          "label": "Copy",
          "keys": "ctrl C"
        }]
    return []
  }

  function runAction(id) {
    var panel = view.panel
    var client = view.client
    var t = panel.selectedType
    var r = panel.selectedRow
    if (t === "calc") {
      if (id === "copy" || id === "paste")
        view.copyCalc(id)
      else if (id.indexOf("alt:") === 0) {
        var alt = (client.calcResult.alts || [])[Number(id.slice(4))]
        if (alt) {
          client.calcCopy(alt.copy, client.calcResult.expr, "copy")
          panel.closeWithToast("Copied " + alt.copy)
        }
      }
    } else if (t === "command") {
      if (id === "open")
        view.primary()
      else if (id === "pin")
        view.togglePinned("cmd:" + r.commandId, r.name)
    } else if (t === "app") {
      if (id === "open")
        view.primary()
      else if (id.indexOf("action:") === 0) {
        client.appLaunch(r.appId, id.slice(7), client.launcherQuery)
        panel.dismiss()
      } else if (id === "pin") {
        view.togglePinned("app:" + r.appId, r.name)
      } else if (id === "hide") {
        client.appHide(r.appId, true)
        panel.toast.show(r.name + " is hidden from the launcher")
        view.askLauncher(view.query.text.replace(/^\s+|\s+$/g, ""))
      }
    } else if (t === "snippet") {
      snippetOps.run(id)
    } else if (t === "extrow") {
      var acts = r.actions || []
      for (var ai = 0; ai < acts.length; ai++)
        if (acts[ai].id === id)
          return view.runExtAction(r, acts[ai])
      client.extRun(r.extId, r.itemId, id, null, null)
      panel.dismiss()
    } else if (t === "row") {
      if (id === "open")
        view.primary()
      else if (id === "reveal")
        view.secondary()
      else if (id === "look")
        view.quickLook()
      else if (id === "copypath")
        client.copyPath(r)
    }
  }

  // ---- What the global keys mean here (KeyRouter; design system → Keyboard). ----
  // The reading zone of an extension hit's preview (→ on an empty query, Ctrl+→): the only detail here with one.
  focusZone: hitPane.reading ? "reading" : "query"
  scopeIds: tabs.ids.filter(function (id) {
    return !tabs.isEmpty(id)
  })
  scopeNow: tabs.current
  scopeHome: "all"
  function focusDetail(ctrl) {
    return view.panel.selectedType === "extrow" && hitPane.read()
  }
  // Esc's scope step: back to the All tab.
  function leaveScope() {
    return view.leaveTab()
  }
  // Ctrl+Delete: a snippet goes (with its own confirm), an extension hit runs its `ctrl+delete` action.
  function deleteRow() {
    var t = view.panel.selectedType
    if (t === "snippet")
      snippetOps.remove()
    else if (t === "extrow")
      view.runExt("ctrl+delete")
  }
  // Ctrl+↑ / Ctrl+↓ (pool: reorder) move a Home pin; Ctrl+Shift+P pins; the rest are the selection's own pool keys.
  function viewKey(name) {
    if (name === "ctrl+up" || name === "ctrl+down")
      return view.movePinned(name === "ctrl+up" ? -1 : 1) || view.runLabelled(name)
    if (name === "ctrl+shift+p") {
      view.togglePin()
      return true
    }
    return view.runLabelled(name)
  }
  // Ctrl+Y: Quick Look the file (or open the weaker matches when the fold is selected). Space always types (D8).
  function lookKey() {
    var panel = view.panel
    if (!panel.selection.length)
      return false
    if (panel.selection === view.client.weakerId) {
      view.client.showWeaker = !view.client.showWeaker
      view.showWeaker = view.client.showWeaker
      return true
    }
    if (panel.selectedType === "row") {
      view.quickLook()
      return true
    }
    return view.runLabelled("ctrl+y")
  }

  Connections {
    target: view.client
    function onSearchArrived(g, meaning) {
      if (!view.active)
        return
      if (meaning === "used")
        view.panel.phase = "meaning"
      else if (meaning === "unavailable")
        view.panel.phase = "wordsOnly"
      view.panel.settle()
    }
    function onExtRowsArrived() {
      if (view.active)
        view.panel.settle()
    }
    function onHomeArrived() {
      if (view.active && view.client.homeMode)
        view.panel.settle()
    }
    function onAppsArrived() {
      if (view.active) {
        view.panel.settle()
        view.flushEnter()
      }
    }
    function onCalcArrived() {
      if (view.active) {
        view.panel.settle()
        view.flushEnter()
      }
    }
    function onOpFailed(op, error) {
      if (op === "calc_copy")
        view.panel.toast.show("Couldn't copy")
      else if (op === "app_launch")
        view.panel.toast.show("Couldn't open the app")
    }
    function onPreviewArrived(msg) {
      view.preview = msg
    }
    function onLineEvent(msg) {
      if (msg.type)
        view.preview = msg
    }
  }

  toolbar: Item {
    width: parent ? parent.width : 0
    height: parent ? parent.height : 0
    FilterBar {
      id: tabs
      anchors.left: parent.left
      anchors.leftMargin: 10
      anchors.verticalCenter: parent.verticalCenter
      counts: view.client.counts
      // Dim kinds with no result once the query's file counts are known (also on the Code
      // tab, which keeps them); a query typed on the Code tab only knows the Code count.
      dimEmpty: Object.keys(view.client.counts || {}).some(function (k) {
        return k !== "code"
      })
      showCode: !!(view.client.config && view.client.config.code_roots && view.client.config.code_roots.length)
      onPicked: function (id) {
        view.tabPicked(id)
      }
    }
  }

  overlayData: [
    EmptyState {
      visible: view.model !== null && view.model.count === 0 && !view.calcShown && view.emptyTitle.length > 0
      anchors.centerIn: parent
      width: parent.width - 48
      icon: view.emptyIcon
      error: !view.client.helloOk && !view.client.connected
      title: view.emptyTitle
      detail: view.emptyDetail
    },
    // The calculator (`.tw-calc`): full width under the scope strip, inset 6 px.
    CalcCard {
      id: calc
      visible: view.showCalc
      anchors.top: parent.top
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.margins: 6
      height: visible ? implicitHeight : 0
      result: view.client.calcResult
      selected: view.panel.selection === "calc:"
      onClicked: view.panel.choose("calc:", false)
      onOpened: view.copyCalc("copy")
    }
  ]

  listData: [
    // Two lists, never one with a swapped model: on the live shell the swap from file results
    // to the clipboard left recycled delegates drawing file rows (2026-10-16).
    SelectList {
      id: list
      anchors.fill: parent
      panel: view.panel
      model: view.client.rows
      reuseItems: true
      highlightMoveDuration: Motion.highlightMs
      highlightResizeDuration: 0
      delegate: Item {
        width: list.width
        height: {
          if (rowType === "header")
            return Tokens.sectionHeight
          if (rowType === "fold")
            return 26
          // Phase 17.C: one-line rows; file results keep two lines (name over folder or passage).
          return rowType === "row" ? Tokens.richRowHeight : Tokens.rowHeight
        }
        GroupHeader {
          visible: rowType === "header"
          title: model.title
          width: parent.width
        }
        WeakerFold {
          visible: rowType === "fold"
          width: parent.width
          count: model.count
          label: rowId === ListMerge.MORE_FILES ? model.title : ""
          expanded: rowId === ListMerge.MORE_FILES ? false : view.client.showWeaker
          selected: view.panel.selection === rowId
          onToggled: {
            if (rowId === ListMerge.MORE_FILES) {
              view.panel.selection = rowId
              view.showAllFiles()
              return
            }
            view.client.showWeaker = !view.client.showWeaker
            view.showWeaker = view.client.showWeaker
            view.panel.selection = view.client.weakerId
            view.panel.navigated = true
          }
        }
        AppRow {
          visible: rowType === "app" || rowType === "command" || rowType === "snippet"
          width: parent.width
          row: (rowType === "app" || rowType === "command" || rowType === "snippet") ? (view.client.rowIndex[rowId] || ({})) : ({})
          selected: view.panel.selection === rowId
          onClicked: view.panel.choose(rowId, false)
          onOpened: view.panel.openSelected()
        }
        ListRow {
          readonly property var item: rowType === "extrow" ? (view.client.rowIndex[rowId] || ({})) : ({})
          visible: rowType === "extrow"
          width: parent.width
          glyph: item.glyph || "doc"
          glyphSpec: item.raw && item.raw.glyph ? item.raw.glyph : null
          iconName: item.raw && item.raw.icon ? item.raw.icon : ""
          title: item.title || ""
          subtitle: item.subtitle || ""
          accessory: item.accessory || ""
          accessories: item.accessories || []
          tone: item.tone || ""
          selected: view.panel.selection === rowId
          onClicked: view.panel.choose(rowId, false)
          onOpened: view.panel.openSelected()
        }
        ResultRow {
          visible: rowType === "row"
          width: parent.width
          row: model
          thumbFile: (rowType === "row" && model.segment_id && view.client.thumbs[model.segment_id]) || ""
          Component.onCompleted: if (rowType === "row")
            view.client.thumbFor(model.segment_id, model.kind)
          selected: view.panel.selection === rowId
          onClicked: view.panel.choose(rowId, false)
          onOpened: view.panel.openSelected()
        }
      }
    }
  ]

  PreviewPane {
    anchors.fill: parent
    visible: view.panel.selectedType === "row" || view.panel.selectedType === ""
    preview: view.preview
    row: view.panel.selectedType === "row" ? view.panel.selectedRow : ({})
    query: view.query.text
  }
  AppPreview {
    anchors.fill: parent
    visible: view.panel.selectedType === "app" || view.panel.selectedType === "command"
    row: (view.panel.selectedType === "app" || view.panel.selectedType === "command") ? view.panel.selectedRow : ({})
    now: view.panel.now
  }
  ExtPane {
    id: hitPane
    anchors.fill: parent
    visible: view.panel.selectedType === "extrow"
    client: view.client
    // Only while the search is the view on screen: an extension view has its own pane, and two panes asking the
    // extension for the same row each show whichever answer arrives last (the plain one hid the edit form).
    row: view.active && view.panel.selectedType === "extrow" ? view.panel.selectedRow : null
    keyFallback: view.panel.router.readingKey
    formKeyFallback: view.panel.router.zoneKey
    onEscaped: view.query.forceActiveFocus()
    onTyped: function (t) {
      view.query.text = view.query.text + t
      view.query.forceActiveFocus()
    }
  }
  SnippetPane {
    id: snippetPane
    anchors.fill: parent
    visible: view.panel.selectedType === "snippet"
    snippet: view.panel.selectedType === "snippet" ? view.panel.selectedRow.raw : null
    onSubmit: function (args) {
      snippetOps.paste(view.panel.selectedRow, "paste")
    }
    onEscaped: view.query.forceActiveFocus()
  }
}
