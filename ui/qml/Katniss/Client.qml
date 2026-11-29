import QtQuick
import Quickshell
import Quickshell.Io
import "ListMerge.js" as ListMerge
import "DeskModel.js" as DeskModel
import "ExtModel.js" as ExtModel

// PROTOCOL v2 client. UI-DESIGN §5: gen-based stale dropping; ListModel
// insert/remove/move, never clear()+append() of the whole set. Launcher sources (apps, calc,
// clipboard; LAUNCHER-PLAN.md L4) keep their own gen, so a slow file search never drops a fresh
// apps reply, and their replies are routed by request id.
QtObject {
  id: root

  property string clientName: "panel"
  property string socketPath: {
    var override = Quickshell.env("KATNISS_PANEL_SOCKET")
    if (override && override.length)
      return override
    var runtime = Quickshell.env("XDG_RUNTIME_DIR")
    if (!runtime || runtime.length === 0)
      runtime = "/tmp"
    return runtime + "/katniss-panel/katniss-paneld.sock"
  }
  property bool wantConnected: true
  readonly property bool connected: sock.connected
  property bool helloOk: false
  property string state: "connecting"
  property var status: ({})
  property var config: ({})
  property int protocol: 2
  property var capabilities: []
  property string lastError: ""
  property int nextId: 1
  property int gen: 0
  property int appliedGen: 0
  property var pending: ({})
  property var groups: []
  property var weaker: []
  property string meaning: ""
  property int tookMs: 0
  property bool showWeaker: false
  property bool stalled: false
  property int stallMs: 2000
  // A slow reply (a cold hybrid search, a video frame) is not a dead daemon: when nothing has come
  // back for stallMs, ask for `status`, and only call it stalled if that goes unanswered too (F18).
  property bool probing: false
  // Query text per search gen, and the text whose rows are on screen.
  property var genText: ({})
  property string rowsText: ""
  property var kinds: []
  // The indexing pass that is running: the main index's, else the code index's (the helper
  // reads code only once the main index has nothing waiting). {done, total, code} or null.
  // katniss-paneld fills `status.code` only for a code pass that has had files to embed for 2 s, with
  // numbers cumulative over the pass, so a saved file never flashes "Indexing code 0%".
  readonly property var activePass: {
    var st = root.status || {}
    if (st.phase !== "indexing" && st.phase !== "syncing")
      return null
    var main = st.main || {}
    if (main.total > 0 && main.done < main.total)
      return {
        "done": main.done,
        "total": main.total,
        "code": false
      }
    var code = st.code || {}
    if (code.total > 0 && code.done < code.total)
      return {
        "done": code.done,
        "total": code.total,
        "code": true
      }
    return null
  }
  readonly property bool paused: !!(root.status && (root.status.paused_reason || root.status.phase === "paused"))
  // Clipboard incognito from `status.clip_paused_until` (-1 = until resumed, else a Unix time).
  readonly property real clipPausedUntil: (root.status && root.status.clip_paused_until) ? root.status.clip_paused_until : 0
  function clipPausedAt(nowSec) {
    return root.clipPausedUntil === -1 || root.clipPausedUntil > nowSec
  }

  // Strong results per kind for the query without the kind filter (the tab counts),
  // and the query text they belong to.
  property var counts: ({})
  property string countsText: ""
  // Per search gen: {text, hybrid, code}, to place each reply's counts.
  property var genMeta: ({})
  property bool lastSearchCode: false

  // Launcher (v2). `apps` belong to `appsText`; the merged list shows them with the file groups.
  property var apps: []
  // Learned signals for the built-in commands, from the same `apps_query` reply (id → {frecency, term}).
  property var commandSignals: ({})
  property string appsText: ""
  // The query the launcher sources (commands, apps) answer; "" when they are off (a kind tab,
  // code search). Commands are local, so they show on the keystroke.
  property string launcherQuery: ""
  property int appsGen: 0
  // A short launch-like text caps the files under the launcher; "Show all N files" lifts the cap
  // until the text changes (ListMerge.merge `capFiles`).
  property bool filesExpanded: false
  // Home (D37): an empty field on the All tab shows pinned, running and recent items.
  property bool homeMode: false
  property var homePins: []
  // The last gen whose reply landed (or that needs none): ↵ waits while the launcher answer for
  // the text on screen is still out (PHASE11-PLAN 11.4).
  property int appsAnswered: 0
  property int calcAnswered: 0
  readonly property bool launcherPending: root.launcherQuery !== "" && (root.appsAnswered < root.appsGen || root.calcAnswered < root.calcGen)
  property var calcResult: null
  property string calcError: ""
  property int calcGen: 0
  property var clips: []
  property int clipTotal: 0
  property int clipGen: 0
  property string clipText: ""
  property var clipKinds: []
  // Off for the Images grid (ListMerge.clipRows).
  property bool clipHeaders: true
  // rowId → the plain JS item behind each row. ListModel turns nested objects and arrays into
  // models, so previews read app and clip details from here instead.
  property var rowIndex: ({})
  property var clipIndex: ({})
  // Request id → op, for replies that only make sense to the op that asked.
  property var routes: ({})
  // Phase 9 (protocol v3). The island's activities, highest priority first (P-D29).
  property var island: []
  // Her face's light (A17.12, `island-voice`): the mic's and her voice's levels, 0…1, and when each arrived (ms).
  property real micLevel: 0
  property real speechLevel: 0
  property real micAt: 0
  property real speechAt: 0
  property var systemList: []
  property var omarchyScripts: []
  // Omarchy's menu rows (D35), and whether their guards have been evaluated yet.
  property var omarchyMenu: []
  property bool menuReady: true
  property int menuRetries: 0
  property var themes: []
  property string currentTheme: ""
  property var timers: []
  property var timerSpec: null
  property int timerGen: 0
  property var mainTimerSpec: null
  property int mainTimerGen: 0
  property var snippets: []
  property int snippetGen: 0
  property var keywordSnippets: []
  property int keywordGen: 0
  property var procRows: []
  property var procTotals: ({})
  property var procDetail: ({})
  // Phase 12 (protocol v4): extensions. `extensions` is ext_list's reply; `extAnswers` holds the
  // sources' rows for the main field (`ext/source` → {ext, source, title, rows, gen}).
  property var extensions: []
  property var extAnswers: ({})
  property var extMatched: []
  property int extGen: 0
  // The source whose prefix the main field starts with (ExtModel.prefixSource), or null.
  property var extPrefix: null
  // The protocol `hello` asked for: 4, or one lower against a daemon that predates it.
  property int helloProtocol: 4
  property int helloId: 0
  readonly property bool hasApps: (root.capabilities || []).indexOf("apps") >= 0
  readonly property bool hasClipboard: (root.capabilities || []).indexOf("clipboard") >= 0
  readonly property bool hasCalc: (root.capabilities || []).indexOf("calc") >= 0
  readonly property bool hasIsland: (root.capabilities || []).indexOf("island") >= 0
  readonly property bool hasIslandVoice: (root.capabilities || []).indexOf("island-voice") >= 0
  readonly property bool hasDesk: (root.capabilities || []).indexOf("timers") >= 0
  readonly property bool hasExt: (root.capabilities || []).indexOf("extensions") >= 0
  // Everything the main list matches as a command: the panel's own, the ones that follow state,
  // and the daemon's system commands.
  readonly property var allCommands: ListMerge.COMMANDS.concat(DeskModel.stateCommands({
      "indexingPaused": root.paused,
      "clipPaused": root.clipPausedAt(Date.now() / 1000)
    }), DeskModel.systemCommands(root.systemList), ExtModel.commands(root.extensions), root.extensions.length ? [{
        "id": "extensions",
        "name": "Extensions",
        "subtitle": "Programs that add commands and views to Katniss",
        "keywords": ["extensions", "plugins", "add-ons", "integrations"],
        "glyph": "app"
      }] : [])

  readonly property string weakerId: "\u0000weaker"
  readonly property string bannerText: {
    if (stalled)
      return "Katniss isn't responding"
    if (!connected)
      return "Katniss isn't running"
    return ""
  }

  signal searchArrived(int gen, string meaning)
  signal lineEvent(var msg)
  signal previewArrived(var msg)
  signal configArrived(var cfg)
  signal appsArrived
  signal homeArrived
  signal calcArrived
  signal clipsArrived
  signal clipContentArrived(var msg)
  signal clipboardChanged(var msg)
  // A routed op failed (not_found, io, …) or finished: the panel shows a toast.
  signal opFailed(string op, var error)
  signal opDone(string op, var msg)
  signal procArrived
  signal timersArrived
  signal snippetsArrived
  signal extRowsArrived
  signal extViewRows(var msg)
  signal extViewClosed(int session)
  signal extPreview(var msg)
  signal extText(var msg)
  signal extToast(var msg)
  // Protocol v5 (17.G): an extension pushes a view onto one of this panel's sessions; a detail view's surface.
  signal extPush(var msg)
  // `panel_show` from any client (Scriptable by design): show the panel on a view.
  signal panelShow(var msg)
  signal extViewDetail(var msg)
  // ext-ui-4: a view's loading bar, status text and search accessory.
  signal extViewState(var msg)

  property ListModel rows: ListModel {}
  property ListModel clipModel: ListModel {}

  function send(obj) {
    if (!sock.connected)
      return 0
    var id = root.nextId++
    obj.id = id
    sock.write(JSON.stringify(obj) + "\n")
    sock.flush()
    stallTimer.restart()
    return id
  }

  function sendRouted(op, obj) {
    obj.op = op
    var id = send(obj)
    if (id) {
      var r = root.routes
      r[id] = op
    }
    return id
  }

  // Apps for the query (an empty text is frecency order; the panel only asks with text).
  function appsQuery(text) {
    root.appsGen += 1
    root.appsText = String(text)
    return sendRouted("apps_query", {
      text: String(text),
      limit: 8,
      gen: root.appsGen,
      commands: root.allCommands.map(function (c) {
        return c.id
      })
    })
  }

  function clearApps() {
    root.appsGen += 1
    root.appsAnswered = root.appsGen
    root.apps = []
    root.commandSignals = ({})
    root.appsText = ""
    root.launcherQuery = ""
  }

  function calc(text, force) {
    root.calcGen += 1
    return sendRouted("calc", {
      text: String(text),
      force: !!force,
      gen: root.calcGen
    })
  }

  function clearCalc() {
    root.calcGen += 1
    root.calcAnswered = root.calcGen
    root.calcResult = null
    root.calcError = ""
  }

  // mode: "copy" | "paste". `expr` goes to the calculator history.
  function calcCopy(text, expr, mode) {
    return sendRouted("calc_copy", {
      text: String(text),
      expr: expr || undefined,
      mode: mode || "copy"
    })
  }

  // `query` is what was typed when the app was picked: the daemon learns it (D19 amended).
  function appLaunch(appId, action, query) {
    var req = {
      app_id: appId
    }
    if (action)
      req.action = action
    if (query)
      req.query = String(query)
    return sendRouted("app_launch", req)
  }

  function commandRun(commandId, query) {
    var req = {
      command_id: commandId
    }
    if (query)
      req.query = String(query)
    return sendRouted("command_run", req)
  }

  function appHide(appId, hidden) {
    return sendRouted("app_hide", {
      app_id: appId,
      hidden: hidden !== false
    })
  }

  function clipQuery(text, kinds) {
    root.clipGen += 1
    root.clipText = String(text || "")
    root.clipKinds = kinds || []
    var req = {
      text: root.clipText,
      limit: 100,
      gen: root.clipGen
    }
    if (root.clipKinds.length)
      req.kinds = root.clipKinds
    return sendRouted("clip_query", req)
  }

  function clipRefresh() {
    clipQuery(root.clipText, root.clipKinds)
  }

  function clipGet(clipId) {
    return sendRouted("clip_get", {
      clip_id: clipId
    })
  }

  // The panel must already be hidden for "paste"/"plain" (D21): the daemon sends Shift+Insert.
  function clipPaste(clipId, mode) {
    return sendRouted("clip_paste", {
      clip_id: clipId,
      mode: mode || "paste"
    })
  }

  function clipPin(clipId, pinned) {
    return sendRouted("clip_pin", {
      clip_id: clipId,
      pinned: !!pinned
    })
  }

  function clipDelete(clipId) {
    return sendRouted("clip_delete", {
      clip_id: clipId
    })
  }

  function clipClear(keepPinned) {
    return sendRouted("clip_clear", {
      keep_pinned: keepPinned !== false
    })
  }

  // minutes: undefined pauses until resumed, 0 resumes.
  function clipPause(minutes) {
    var req = {}
    if (minutes !== undefined && minutes !== null)
      req.minutes = minutes
    return sendRouted("clip_pause", req)
  }

  function clipImport() {
    return sendRouted("clip_import", {
      source: "omarchy"
    })
  }

  function indexOf(items) {
    var map = ({})
    for (var i = 0; i < items.length; i++)
      map[items[i].rowId] = items[i]
    return map
  }

  function syncClips() {
    var wanted = ListMerge.clipRows(root.clips, root.clipHeaders)
    root.clipIndex = indexOf(wanted)
    syncList(root.clipModel, wanted)
  }

  // A routed reply: true when handled.
  function onRouted(op, msg) {
    if (msg.ok === false) {
      if (op === "apps_query")
        root.appsAnswered = root.appsGen
      else if (op === "calc")
        root.calcAnswered = root.calcGen
      root.opFailed(op, msg.error || {})
      return true
    }
    if (op === "apps_query") {
      if (msg.gen < root.appsGen)
        return true
      root.appsAnswered = msg.gen
      root.apps = msg.rows || []
      var sigs = {}
      var cs = msg.commands || []
      for (var i = 0; i < cs.length; i++)
        sigs[cs[i].id] = cs[i]
      root.commandSignals = sigs
      syncModel()
      root.appsArrived()
    } else if (op === "calc") {
      if (msg.gen < root.calcGen)
        return true
      root.calcAnswered = msg.gen
      root.calcResult = msg.result || null
      root.calcError = msg.error || ""
      root.calcArrived()
    } else if (op === "clip_query") {
      if (msg.gen < root.clipGen)
        return true
      root.clips = msg.rows || []
      root.clipTotal = msg.total || 0
      syncClips()
      root.clipsArrived()
    } else if (op === "clip_get") {
      root.clipContentArrived(msg)
    } else if (op === "system_commands") {
      root.systemList = msg.commands || []
      root.omarchyScripts = msg.omarchy || []
      root.omarchyMenu = msg.menu || []
      root.menuReady = msg.menu_ready !== false
      // The first guard pass lands about a second after the daemon starts it: ask once more.
      if (!root.menuReady && root.menuRetries < 4) {
        root.menuRetries += 1
        root.menuRetry.restart()
      } else if (root.menuReady)
        root.menuRetries = 0
      syncModel()
      root.themes = msg.themes || []
      root.currentTheme = msg.current_theme || ""
      root.opDone(op, msg)
    } else if (op === "home_get") {
      root.homePins = msg.pins || []
      if (root.homeMode)
        syncModel()
      root.homeArrived()
    } else if (op === "timer_list") {
      root.timers = msg.timers || []
      if (root.homeMode)
        syncModel()
      root.timersArrived()
    } else if (op === "timer_parse") {
      if (msg.gen === "main") {
        if (msg.at >= root.mainTimerGen)
          root.mainTimerSpec = msg.spec || null
        root.syncModel()
      } else if (msg.at >= root.timerGen) {
        root.timerSpec = msg.spec || null
        root.timersArrived()
      }
    } else if (op === "snippet_query") {
      root.snippets = msg.rows || []
      root.snippetsArrived()
    } else if (op === "thumbnail") {
      var seg = root.thumbIds[msg.id]
      delete root.thumbIds[msg.id]
      if (seg && msg.file) {
        var next = Object.assign({}, root.thumbs)
        next[seg] = msg.file
        root.thumbs = next
      }
    } else if (op === "ext_list") {
      root.extensions = msg.extensions || []
      root.extPrefix = ExtModel.prefixSource(root.extensions, root.launcherQuery)
      syncModel()
      root.opDone(op, msg)
    } else if (op === "ext_query_main") {
      if (msg.gen < root.extGen)
        return true
      // Sources that don't answer this text leave the list now.
      var keep = ({})
      var asked = msg.matched || []
      for (var mi = 0; mi < asked.length; mi++) {
        var key = asked[mi].ext + "/" + asked[mi].source
        if (root.extAnswers[key])
          keep[key] = root.extAnswers[key]
      }
      root.extAnswers = keep
      root.extMatched = asked
      syncModel()
    } else if (op === "proc_detail") {
      root.procDetail = msg
      root.opDone(op, msg)
    } else {
      root.opDone(op, msg)
    }
    return true
  }

  function hello(protocol) {
    root.helloOk = false
    root.helloProtocol = protocol || 4
    root.helloId = send({
      op: "hello",
      protocol: root.helloProtocol,
      client: root.clientName,
      pid: 0
    })
  }

  // ---- Phase 9 (v3): the island, system commands, timers, snippets, processes

  function islandAction(activityId, action) {
    return sendRouted("island_action", {
      activity_id: activityId,
      action: action
    })
  }

  function systemCommands() {
    if (root.hasDesk)
      sendRouted("system_commands", {})
  }

  function systemRun(commandId) {
    return sendRouted("system_run", {
      command_id: commandId
    })
  }

  // `tag` "main" is the main list's live "Start Timer" row; the Timer view lets a bare number
  // mean minutes, which the daemon allows after the word "timer".
  function timerParse(text, tag) {
    var main = tag === "main"
    var at = main ? ++root.mainTimerGen : ++root.timerGen
    var id = sendRouted("timer_parse", {
      text: main ? String(text) : "timer " + String(text)
    })
    // Replies carry no gen of their own: remember which request this was.
    var g = root.parseGens
    g[id] = {
      "gen": main ? "main" : "view",
      "at": at
    }
    return id
  }
  property var parseGens: ({})

  function timerStart(text, seconds, label) {
    var req = {}
    if (seconds)
      req.seconds = seconds
    else
      req.text = String(text)
    if (label)
      req.label = String(label)
    return sendRouted("timer_start", req)
  }

  function timerList() {
    if (root.hasDesk)
      sendRouted("timer_list", {})
  }

  function timerOp(op, timerId, seconds) {
    var req = {
      timer_id: timerId
    }
    if (seconds)
      req.seconds = seconds
    return sendRouted(op, req)
  }

  function snippetQuery(text) {
    if (root.hasDesk)
      sendRouted("snippet_query", {
        text: String(text || ""),
        limit: 60
      })
  }

  // The main list asks too: an exact keyword hit puts that snippet first.
  function snippetKeyword(text) {
    root.keywordGen += 1
    if (!root.hasDesk || !String(text).length) {
      root.keywordSnippets = []
      return
    }
    var id = sendRouted("snippet_query", {
      text: String(text),
      limit: 5
    })
    var g = root.keywordGens
    g[id] = root.keywordGen
  }
  property var keywordGens: ({})

  function snippetSave(snippet) {
    return sendRouted("snippet_save", {
      snippet: snippet
    })
  }

  function snippetDelete(snippetId) {
    return sendRouted("snippet_delete", {
      snippet_id: snippetId
    })
  }

  function snippetPaste(snippetId, mode, args) {
    return sendRouted("snippet_paste", {
      snippet_id: snippetId,
      mode: mode || "paste",
      args: args || ({})
    })
  }

  function procSubscribe(sort, group) {
    if (root.hasDesk)
      sendRouted("proc_subscribe", {
        interval_ms: 1000,
        sort: sort || "cpu",
        group: group || "app"
      })
  }

  function procUnsubscribe() {
    root.procRows = []
    if (root.hasDesk)
      sendRouted("proc_unsubscribe", {})
  }

  function procDetailOf(pid) {
    return sendRouted("proc_detail", {
      pid: pid
    })
  }

  function procKill(pids, signal, confirm) {
    var req = {
      pids: pids,
      signal: signal || "term"
    }
    if (confirm)
      req.confirm = String(confirm)
    return sendRouted("proc_kill", req)
  }

  function panelOpened() {
    send({
      op: "panel_opened"
    })
  }

  function typing(text, code) {
    send({
      op: "typing",
      text: text,
      code: !!code
    })
  }

  function search(text, mode, code, prefixLast) {
    root.gen += 1
    var g = root.gen
    var texts = ({})
    texts[g] = String(text) + (mode === "hybrid" ? "\u0000hybrid" : "")
    if (root.genText[g - 1] !== undefined)
      texts[g - 1] = root.genText[g - 1]
    root.genText = texts
    var metas = ({})
    metas[g] = {
      "text": String(text),
      "hybrid": mode === "hybrid",
      "code": !!code
    }
    root.genMeta = metas
    root.lastSearchCode = !!code
    var req = {
      op: "search",
      text: text,
      mode: mode || "keyword",
      code: !!code,
      prefix_last: prefixLast !== false,
      gen: g,
      limit: 60
    }
    if (root.kinds && root.kinds.length)
      req.kinds = root.kinds
    send(req)
    return g
  }

  function estimate(paths, code) {
    send({
      op: "estimate",
      paths: paths || [],
      code: !!code
    })
  }

  function modelStatus() {
    send({
      op: "model_status"
    })
  }

  function modelDownload(action) {
    send({
      op: "model_download",
      action: action || "start"
    })
  }

  function quickLook(segmentId) {
    send({
      op: "quick_look",
      segment_id: segmentId
    })
  }

  function subscribe() {
    send({
      op: "subscribe",
      topics: root.hasIsland ? (root.hasIslandVoice ? ["status", "clipboard", "island", "voice_level"] : ["status", "clipboard", "island"]) : ["status", "clipboard"]
    })
  }

  function configGet() {
    send({
      op: "config_get"
    })
  }

  function configSet(patch) {
    send({
      op: "config_set",
      patch: patch
    })
  }

  function pause() {
    send({
      op: "pause"
    })
  }

  function resume() {
    send({
      op: "resume"
    })
  }

  function openRow(row) {
    if (!row)
      return
    var loc = null
    if (row.focus)
      loc = row.focus
    else if (row.raw && row.raw.focus)
      loc = row.raw.focus
    else if (row.loc !== undefined && row.loc !== null)
      loc = row.loc
    send({
      op: "open",
      path: pathOf(row),
      segment_id: row.segment_id || null,
      code: root.lastSearchCode,
      loc: loc
    })
  }

  function revealRow(row) {
    if (!row)
      return
    send({
      op: "reveal",
      path: pathOf(row)
    })
  }

  function copyPath(row) {
    if (!row)
      return
    send({
      op: "copy_path",
      path: pathOf(row)
    })
  }

  function preview(segmentId, width) {
    send({
      op: "preview",
      segment_id: segmentId,
      width: width || 450,
      code: root.lastSearchCode
    })
  }

  // Thumbnails for picture and PDF rows, asked once per file as its row appears (the daemon caches
  // them on disk): segment id → file path.
  property var thumbs: ({})
  property var thumbAsked: ({})
  property var thumbIds: ({})

  function thumbFor(segmentId, kind) {
    if (!segmentId || ["image", "screenshot", "pdf"].indexOf(kind) < 0 || root.thumbAsked[segmentId])
      return
    root.thumbAsked[segmentId] = true
    var id = sendRouted("thumbnail", {
      segment_id: segmentId,
      size: 64,
      code: root.lastSearchCode
    })
    if (id)
      root.thumbIds[id] = segmentId
  }

  function thumbnail(segmentId, size) {
    send({
      op: "thumbnail",
      segment_id: segmentId,
      size: size || 132,
      code: root.lastSearchCode
    })
  }

  function setHotkey(chord) {
    send({
      op: "set_hotkey",
      chord: chord
    })
  }

  function startDaemon() {
    starter.running = true
    reconnectSoon()
  }

  function reconnectSoon() {
    reconnectTimer.restart()
  }

  // File groups, then the launcher sources merged in (ListMerge.js).
  // Running timers as Home rows: ↵ opens the Timer view.
  function runningItems() {
    var now = Date.now() / 1000
    var out = []
    var ts = root.timers || []
    for (var i = 0; i < ts.length; i++) {
      var t = ts[i]
      if (t.state !== "running" && t.state !== "paused")
        continue
      out.push({
        id: "timers",
        rowId: "cmd:running:" + t.id,
        name: t.label || "Timer",
        subtitle: t.state === "paused" ? "Paused timer" : "Timer",
        accessory: DeskModel.clock(DeskModel.timerLeft(t, now)),
        glyph: "timer"
      })
    }
    return out
  }

  function isPinned(itemId) {
    for (var i = 0; i < root.homePins.length; i++)
      if (root.homePins[i].item_id === itemId)
        return true
    return false
  }

  // ---- Phase 12 (v4): extensions ----

  function extList() {
    if (root.hasExt)
      sendRouted("ext_list", {})
  }

  // The main field's text, for the sources that answer it (a prefix claims the whole query).
  function extQuery(text) {
    root.extPrefix = ExtModel.prefixSource(root.extensions, text)
    if (!root.hasExt || !ExtModel.hasSources(root.extensions)) {
      root.extAnswers = ({})
      return
    }
    root.extGen += 1
    sendRouted("ext_query_main", {
      text: String(text),
      gen: root.extGen
    })
  }

  function extClear() {
    root.extGen += 1
    root.extPrefix = null
    root.extAnswers = ({})
    root.extMatched = []
  }

  function onExtRows(msg) {
    if (msg.gen !== root.extGen)
      return
    var key = msg.ext + "/" + msg.source
    var old = root.extAnswers[key]
    var rows = msg.rows || []
    // Later answers to the same question add to the earlier ones (a source that streams).
    if (old && old.gen === msg.gen)
      rows = old.rows.concat(rows)
    var next = root.extAnswers
    next[key] = {
      ext: msg.ext,
      source: msg.source,
      title: root.extSourceName(msg.ext, msg.source),
      rows: rows,
      gen: msg.gen
    }
    root.extAnswers = next
    syncModel()
    root.extRowsArrived()
  }

  function extSourceName(ext, source) {
    for (var i = 0; i < root.extensions.length; i++) {
      if (root.extensions[i].id !== ext)
        continue
      var ss = root.extensions[i].sources || []
      for (var j = 0; j < ss.length; j++)
        if (ss[j].id === source)
          return ss[j].name
    }
    return source
  }

  function extRestart(ext) {
    return sendRouted("ext_restart", {
      ext: ext
    })
  }

  function extViewOpen(ext, viewId, params) {
    return sendRouted("ext_view_open", {
      ext: ext,
      view_id: viewId,
      params: params || ({})
    })
  }

  function extViewQuery(session, text, filter) {
    return sendRouted("ext_view_query", {
      view_session: session,
      text: String(text),
      filter: filter || null
    })
  }

  function extViewClose(session) {
    return sendRouted("ext_view_close", {
      view_session: session
    })
  }

  function extSelect(ext, rowId, session) {
    return sendRouted("ext_select", {
      ext: ext,
      row_id: rowId,
      view_session: session || null
    })
  }

  // `query` (protocol v5): ↵ with text in a detail view's field sends it with the `enter` action.
  function extRun(ext, rowId, actionId, session, form, query, value) {
    var req = {
      ext: ext,
      row_id: rowId,
      action_id: actionId,
      view_session: session || null,
      form: form || null
    }
    if (query !== undefined && query !== null)
      req.query = String(query)
    // ext-ui-4: the search accessory's change (`row_id: "accessory"`) carries its value, null when cleared.
    if (value !== undefined)
      req.value = value
    return sendRouted("ext_run", req)
  }

  // The main list's extension rows: in prefix mode only the addressed source, else every answer.
  function extSections() {
    var out = []
    var prefix = root.extPrefix
    var keys = Object.keys(root.extAnswers)
    for (var i = 0; i < keys.length; i++) {
      var a = root.extAnswers[keys[i]]
      if (prefix && (a.ext !== prefix.ext || a.source !== prefix.source))
        continue
      out.push(a)
    }
    return ExtModel.mainSections(out)
  }

  // Asks for everything Home shows; replies redraw it.
  function homeQuery() {
    root.homeMode = true
    root.launcherQuery = ""
    sendRouted("home_get", {})
    timerList()
    appsQuery("")
    syncModel()
  }

  function homePin(itemId, pinned, position) {
    var req = {
      item_id: String(itemId),
      pinned: !!pinned
    }
    if (position !== undefined)
      req.position = position
    sendRouted("home_pin", req)
    sendRouted("home_get", {})
  }

  function flatten() {
    // A source's prefix (`! hello`) turns the field into that source's: nothing else is asked.
    if (root.extPrefix)
      return root.extSections()
    if (root.homeMode)
      return ListMerge.home(root.homePins, root.appsText === "" ? root.apps : [], root.commandSignals, runningItems(), root.allCommands)
    var q = root.launcherQuery
    var current = root.appsText === q
    var timer = DeskModel.timerCommand(root.mainTimerSpec)
    return ListMerge.merge(flattenFiles(), current ? root.apps : [], q, {
      signals: current ? root.commandSignals : {},
      commands: root.allCommands,
      lead: (q.length && timer) ? [timer] : [],
      menu: DeskModel.menuCommands(root.omarchyMenu, q, 4),
      snippets: q.length ? DeskModel.keywordHits(root.keywordSnippets, q) : [],
      capFiles: root.filesExpanded ? 0 : 3,
      ext: root.extSections()
    })
  }

  function flattenFiles() {
    var out = []
    var gs = root.groups || []
    for (var i = 0; i < gs.length; i++) {
      var g = gs[i]
      out.push({
        rowType: "header",
        rowId: "hdr:" + (g.kind || i),
        title: g.title || g.kind || "",
        kind: g.kind || "",
        total: g.total || 0,
        count: (g.rows || []).length
      })
      var rs = g.rows || []
      for (var j = 0; j < rs.length; j++)
        out.push(rowItem(rs[j], false))
    }
    var w = root.weaker || []
    if (w.length > 0) {
      out.push({
        rowType: "fold",
        rowId: root.weakerId,
        title: root.showWeaker ? "Weaker matches" : (w.length + " weaker " + (w.length === 1 ? "match" : "matches")),
        count: w.length,
        expanded: root.showWeaker
      })
      if (root.showWeaker) {
        for (var k = 0; k < w.length; k++)
          out.push(rowItem(w[k], true))
      }
    }
    return out
  }

  // A path on the wire is a string, or {b64, display} when it isn't UTF-8 (PROTOCOL §6). Row ids
  // must be one ListModel type, so those become "b64:<…>"; `pathOf` sends the original back.
  function rowKey(id) {
    if (typeof id === "string")
      return id
    return id && id.b64 ? "b64:" + id.b64 : String(id)
  }

  function pathOf(row) {
    var key = row.rowId || row.id || row.path
    var item = root.rowIndex[key]
    if (item && item.raw && item.raw.id !== undefined)
      return item.raw.id
    return key
  }

  function rowItem(r, weak) {
    return {
      rowType: "row",
      rowId: rowKey(r.id),
      name: r.name || "",
      title: r.name || "",
      folder: r.folder || "",
      kind: r.kind || "",
      excerpt: r.excerpt || "",
      place: r.place || "",
      reason: r.reason || "",
      thumb: r.thumb || "",
      matched_words: !!r.matched_words,
      matched_meaning: !!r.matched_meaning,
      segment_id: r.segment_id || 0,
      loc: r.loc,
      focus: r.focus,
      weak: !!weak,
      raw: r
    }
  }

  function syncModel() {
    var wanted = flatten()
    root.rowIndex = indexOf(wanted)
    syncList(root.rows, wanted)
  }

  function syncList(model, wanted) {
    var i = 0
    while (i < wanted.length || i < model.count) {
      if (i >= wanted.length) {
        model.remove(i, model.count - i)
        break
      }
      if (i >= model.count) {
        model.append(wanted[i])
        i++
        continue
      }
      var have = model.get(i)
      if (have.rowId === wanted[i].rowId && have.rowType === wanted[i].rowType) {
        model.set(i, wanted[i])
        i++
        continue
      }
      var found = -1
      for (var j = i + 1; j < model.count; j++) {
        if (model.get(j).rowId === wanted[i].rowId) {
          found = j
          break
        }
      }
      if (found >= 0)
        model.move(found, i, 1)
      else
        model.insert(i, wanted[i])
      model.set(i, wanted[i])
      i++
    }
  }

  // Tab counts: a reply without `counts` means none. A keyword pass never replaces the hybrid
  // counts of the same text (they differ; switching tabs flickered); a code search only sets
  // the Code count and keeps the file kinds' counts for the same text.
  function applyCounts(msg) {
    var meta = root.genMeta[msg.gen]
    if (!meta)
      return
    var c = msg.counts || ({})
    var same = meta.text === root.countsText
    var next = ({})
    var k
    if (meta.code) {
      if (same)
        for (k in root.counts)
          next[k] = root.counts[k]
      next.code = c.code || 0
    } else {
      if (same && !meta.hybrid && Object.keys(root.counts).length)
        return
      for (k in c)
        next[k] = c[k]
      if (same && root.counts.code !== undefined)
        next.code = root.counts.code
    }
    root.counts = next
    root.countsText = meta.text
  }

  function onLine(line) {
    root.stalled = false
    root.probing = false
    stallTimer.stop()
    var msg
    try {
      msg = JSON.parse(line)
    } catch (e) {
      return
    }
    if (msg.event) {
      if (msg.event === "status")
        root.status = msg
      else if (msg.event === "clipboard")
        root.clipboardChanged(msg)
      else if (msg.event === "island")
        root.island = msg.activities || []
      else if (msg.event === "voice_level") {
        if (msg.source === "mic") {
          root.micLevel = msg.level
          root.micAt = Date.now()
        } else {
          root.speechLevel = msg.level
          root.speechAt = Date.now()
        }
      }
      else if (msg.event === "ext_changed")
        root.extList()
      else if (msg.event === "ext_rows")
        root.onExtRows(msg)
      else if (msg.event === "ext_view_rows")
        root.extViewRows(msg)
      else if (msg.event === "ext_view_closed")
        root.extViewClosed(msg.view_session)
      else if (msg.event === "ext_preview")
        root.extPreview(msg)
      else if (msg.event === "ext_text")
        root.extText(msg)
      else if (msg.event === "ext_toast")
        root.extToast(msg)
      else if (msg.event === "ext_push")
        root.extPush(msg)
      else if (msg.event === "panel_show")
        root.panelShow(msg)
      else if (msg.event === "ext_view_detail")
        root.extViewDetail(msg)
      else if (msg.event === "ext_view_state")
        root.extViewState(msg)
      else if (msg.event === "proc") {
        root.procRows = msg.rows || []
        root.procTotals = msg.totals || ({})
        root.procArrived()
      }
      root.lineEvent(msg)
      return
    }
    if (msg.id !== undefined && root.routes[msg.id] !== undefined) {
      var op = root.routes[msg.id]
      delete root.routes[msg.id]
      if (op === "timer_parse" && root.parseGens[msg.id]) {
        msg.gen = root.parseGens[msg.id].gen
        msg.at = root.parseGens[msg.id].at
        delete root.parseGens[msg.id]
      }
      if (op === "snippet_query" && root.keywordGens[msg.id] !== undefined) {
        var kg = root.keywordGens[msg.id]
        delete root.keywordGens[msg.id]
        if (kg === root.keywordGen && msg.ok !== false) {
          root.keywordSnippets = msg.rows || []
          root.syncModel()
        }
        return
      }
      root.onRouted(op, msg)
      return
    }
    if (msg.ok === false && msg.error) {
      // A daemon from before Phase 9 refuses protocol 3: speak 2 to it (no island, no desk).
      if (msg.id === root.helloId && root.helloProtocol > 2) {
        hello(root.helloProtocol - 1)
        return
      }
      root.lastError = (msg.error.code || "") + ": " + (msg.error.message || "")
      return
    }
    if (msg.protocol !== undefined) {
      root.helloOk = msg.ok === true
      root.protocol = msg.protocol || 1
      root.state = msg.state || "ready"
      root.capabilities = msg.capabilities || []
      if (root.helloOk) {
        subscribe()
        configGet()
        systemCommands()
        timerList()
        if (root.hasExt)
          extList()
      }
      return
    }
    if (msg.groups !== undefined && msg.gen !== undefined) {
      if (msg.gen < root.gen)
        return
      var incoming = msg.groups || []
      var incomingRows = 0
      for (var gi = 0; gi < incoming.length; gi++)
        incomingRows += (incoming[gi].rows || []).length
      // Hybrid (prefix_last false) can return nothing for a half-typed last
      // word before document vectors exist. Keep the keyword hits of that
      // same text; a query that matches nothing must still clear the list.
      var asked = root.genText[msg.gen] || ""
      var hybridOfShown = asked.indexOf("\u0000hybrid") > 0
          && asked.split("\u0000")[0] === root.rowsText
      applyCounts(msg)
      if (incomingRows === 0 && root.rows.count > 0 && hybridOfShown) {
        root.appliedGen = msg.gen
        root.meaning = msg.meaning || root.meaning
        root.tookMs = msg.took_ms || root.tookMs
        root.searchArrived(msg.gen, root.meaning)
        return
      }
      root.appliedGen = msg.gen
      root.rowsText = asked.split("\u0000")[0]
      root.groups = incoming
      root.weaker = msg.weaker || []
      root.meaning = msg.meaning || ""
      root.tookMs = msg.took_ms || 0
      syncModel()
      root.searchArrived(msg.gen, root.meaning)
      return
    }
    if (msg.present !== undefined && msg.total !== undefined) {
      // model_status / model_download replies are not events.
      root.lineEvent(msg)
      return
    }
    if (msg.roots !== undefined) {
      root.config = msg
      root.configArrived(msg)
    } else if (msg.config !== undefined) {
      root.config = msg.config
      root.configArrived(msg.config)
    }
    // type is enough: an image thumb may have file=null until the pane
    // falls back to the original path.
    if (msg.type)
      root.previewArrived(msg)
  }

  property Timer stallTimer: Timer {
    interval: root.stallMs
    repeat: false
    onTriggered: {
      if (!root.connected)
        return
      if (root.probing) {
        root.stalled = true
        return
      }
      root.probing = true
      root.send({
        op: "status"
      })
    }
  }

  // Quickshell Socket drops `connected` when katniss-paneld restarts and does not
  // retry on its own. Must be a property: Client is a QtObject.
  property Timer reconnectTimer: Timer {
    interval: 400
    repeat: false
    onTriggered: {
      if (root.wantConnected && !root.sock.connected)
        root.sock.connected = true
    }
  }

  property Timer menuRetry: Timer {
    interval: 1200
    repeat: false
    onTriggered: root.systemCommands()
  }

  onShowWeakerChanged: syncModel()

  property Socket sock: Socket {
    path: root.socketPath
    connected: root.wantConnected && root.socketPath.length > 0
    parser: SplitParser {
      splitMarker: "\n"
      onRead: function (data) {
        root.onLine(data)
      }
    }
    onConnectionStateChanged: {
      if (connected) {
        root.lastError = ""
        root.reconnectTimer.stop()
        root.hello()
      } else {
        root.helloOk = false
        root.routes = ({})
        root.state = "offline"
        if (root.wantConnected)
          root.reconnectTimer.restart()
      }
    }
    onError: function () {
      root.state = "offline"
      if (root.wantConnected)
        root.reconnectTimer.restart()
    }
  }

  property Process starter: Process {
    command: ["systemctl", "--user", "start", "katniss-paneld"]
    running: false
    onExited: root.reconnectSoon()
  }
}
