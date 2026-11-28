.pragma library

// LAUNCHER-PLAN.md L4 "Merged list model": the panel's rows from the file groups and the
// launcher sources. Pure (no QML types), so `scripts/listmerge-test.mjs` runs it under node.
// Apps come ranked by the daemon. Commands are matched here, and the daemon's learned signals
// (`apps_query` `commands` / `AppRow.learned`, D19 as amended 2026-10-22) order them and decide
// which launcher section leads.

// Built-in commands (Raycast-style): searchable by name and keywords from the main list, and Enter
// runs them inside the panel. Clipboard History is the first; more go here.
var COMMANDS = [{
    id: "clipboard",
    name: "Clipboard History",
    subtitle: "Search, paste, copy and remove what you've copied",
    keywords: ["clipboard", "clip", "history", "paste", "copied", "copy"],
    glyph: "clipboard"
  }, {
    id: "settings",
    name: "Katniss Settings",
    subtitle: "Folders, shortcut, clipboard, code search and the index",
    keywords: ["settings", "preferences", "config", "configure", "options", "folders", "katniss-panel"],
    glyph: "settings"
  }, {
    id: "lock-keyboard",
    name: "Lock Keyboard",
    subtitle: "Ignore every key for a while, to clean the keyboard",
    keywords: ["lock", "keyboard", "clean", "wipe", "disable", "keys", "cat"],
    glyph: "keyboard"
  }, {
    id: "timers",
    name: "Timer",
    subtitle: "Count down on the Island; it rings when it's done",
    keywords: ["timer", "countdown", "alarm", "pomodoro", "stopwatch", "remind"],
    glyph: "timer"
  }, {
    id: "procs",
    name: "Process Monitor",
    subtitle: "What's using the CPU, graphics, memory and disk, and end it",
    keywords: ["process", "task manager", "top", "kill", "cpu", "gpu", "ram", "memory", "activity monitor", "btop", "quit"],
    glyph: "process"
  }, {
    id: "snippets",
    name: "Snippets",
    subtitle: "Paste saved text, with dates, the clipboard and blanks filled in",
    keywords: ["snippet", "snippets", "text", "template", "expand", "signature"],
    glyph: "snippet"
  }, {
    id: "snippet-new",
    name: "Create Snippet",
    subtitle: "Save text you type often, with a keyword like ;sig",
    keywords: ["create", "new", "add", "snippet", "template"],
    glyph: "snippet"
  }, {
    id: "menu",
    name: "Omarchy Menu",
    subtitle: "Install, remove, update, setup, style and system: Omarchy's own menu",
    keywords: ["omarchy", "menu"],
    glyph: "terminal"
  }, {
    id: "omarchy",
    name: "Omarchy Commands",
    subtitle: "Every Omarchy command, searchable",
    keywords: ["omarchy", "commands", "scripts", "system", "menu"],
    glyph: "terminal"
  }, {
    id: "themes",
    name: "Pick Theme",
    subtitle: "Switch the Omarchy theme",
    keywords: ["theme", "themes", "colors", "look", "appearance", "dark", "light"],
    glyph: "palette"
  }]

function words(text) {
  return String(text || "").toLowerCase().split(/[^a-z0-9]+/).filter(function (w) {
    return w.length > 0
  })
}

// Raycast's search-term classes (katniss-paneld/src/learn.rs): a query typed before to open the item.
function termClass(signal) {
  var t = signal ? signal.term : ""
  return t === "exact" ? 3 : (t === "prefix" ? 2 : 0)
}

function frecency(signal) {
  return signal && signal.frecency > 1 ? signal.frecency : 1
}

// A command matches when the query is a prefix of its name, of one of its name's words, or of a
// keyword. `strong` is the name or a keyword starting with it, like an app's name prefix, or a
// query the command was run with before (exact or as a prefix). `signals` maps id → learned
// signal; learned commands come first, then strong ones, then by frecency.
function matchCommands(query, commands, signals) {
  var q = String(query || "").replace(/^\s+|\s+$/g, "").toLowerCase()
  var out = []
  if (!q.length)
    return out
  var list = commands || COMMANDS
  var sigs = signals || {}
  for (var i = 0; i < list.length; i++) {
    var c = list[i]
    var name = String(c.name).toLowerCase()
    var keys = (c.keywords || []).map(function (k) {
      return String(k).toLowerCase()
    })
    var text = name.indexOf(q) === 0 || keys.some(function (k) {
      return k.indexOf(q) === 0
    })
    var weak = words(c.name).some(function (w) {
      return w.indexOf(q) === 0
    })
    var signal = sigs[c.id] || null
    if (text || weak)
      out.push({
        command: c,
        strong: text || termClass(signal) > 0,
        signal: signal,
        order: i
      })
  }
  out.sort(function (a, b) {
    return termClass(b.signal) - termClass(a.signal) || (b.strong ? 1 : 0) - (a.strong ? 1 : 0) || frecency(b.signal) - frecency(a.signal) || a.order - b.order
  })
  return out
}

function commandItem(c) {
  return {
    rowType: "command",
    rowId: "cmd:" + c.id,
    commandId: c.id,
    name: c.name,
    title: c.name,
    generic: c.subtitle || "",
    glyph: c.glyph || "app",
    textGlyph: c.textGlyph || "",
    accessory: c.accessory || "",
    confirm: !!c.confirm,
    raw: c
  }
}

function snippetItem(s) {
  return {
    rowType: "snippet",
    rowId: "snip:" + s.id,
    snippetId: s.id,
    title: s.name,
    name: s.name,
    generic: String(s.body || "").replace(/\s+/g, " ").slice(0, 80),
    accessory: s.keyword || "",
    raw: s
  }
}

// Omarchy's `AppSearch.js` name-prefix band: the query is a prefix of the app's name. A query
// the app was opened with before counts too (the daemon put it first for that reason).
function strongApp(app, query) {
  var q = String(query || "").replace(/^\s+|\s+$/g, "").toLowerCase()
  if (!q.length || !app)
    return false
  return String(app.name || "").toLowerCase().indexOf(q) === 0 || termClass(app.learned) > 0
}

function appItem(a) {
  return {
    rowType: "app",
    rowId: "app:" + a.id,
    appId: a.id,
    name: a.name || a.id,
    title: a.name || a.id,
    generic: a.generic || "",
    comment: a.comment || "",
    icon: a.icon || "",
    iconName: a.icon_name || "",
    actionCount: (a.actions || []).length,
    terminal: !!a.terminal,
    launches: a.launches || 0,
    raw: a
  }
}

function clipItem(c) {
  return {
    rowType: "clip",
    rowId: "clip:" + c.id,
    clipId: c.id,
    kind: c.kind || "text",
    title: c.preview || "",
    name: c.preview || "",
    thumb: c.thumb || "",
    color: c.color || "",
    domain: c.domain || "",
    sourceApp: c.source_app || "",
    files: c.files || 0,
    lastUsed: c.last_used || 0,
    expiresAt: c.expires_at || 0,
    pinned: !!c.pinned,
    raw: c
  }
}

// files: the file rows already flattened (headers, rows, the weaker fold), in daemon order.
// apps: AppRow[] for the same query. opts.maxApps caps the section (default 5); opts.commands is the
// command list (default COMMANDS, [] for none); opts.signals maps command id → learned signal.
// opts.menu: Omarchy menu matches (DeskModel.menuCommands, already ranked and capped), after the
// commands.
// A section whose top match is strong (a command or app name starting with the query, or a query
// it was opened with before) goes first, so `fire⏎` launches Firefox and `clip⏎` opens Clipboard
// History; otherwise it follows the file groups (before the weaker fold), so row 0 stays the best
// file. When both lead, the one learned for this query wins, then the more frecent, then commands.
function merge(files, apps, query, opts) {
  opts = opts || {}
  var max = opts.maxApps === undefined ? 5 : opts.maxApps
  var top = []
  var bottom = []
  var cmds = matchCommands(query, opts.commands, opts.signals)
  // Lead commands (a typed timer) don't match by name: they are what the text means.
  var lead = (opts.lead || []).map(function (c) {
    return {
      command: c,
      strong: true,
      signal: null,
      order: -1
    }
  })
  cmds = lead.concat(cmds)
  var menu = (opts.menu || []).map(function (c) {
    return {
      command: c,
      strong: !!c.strong,
      signal: null,
      order: 1000
    }
  })
  // A strong menu row (a submenu named exactly what was typed) may lead the section.
  if (menu.length && menu[0].strong && !(cmds.length && cmds[0].strong))
    cmds = menu.concat(cmds)
  else
    cmds = cmds.concat(menu)
  var cs = []
  if (cmds.length) {
    cs = [{
      rowType: "header",
      rowId: "hdr:commands",
      title: "Commands",
      kind: "commands",
      count: cmds.length
    }]
    for (var c = 0; c < cmds.length; c++)
      cs.push(commandItem(cmds[c].command))
  }
  var list = (apps || []).slice(0, max)
  var section = []
  if (list.length) {
    section = [{
      rowType: "header",
      rowId: "hdr:apps",
      title: "Applications",
      kind: "apps",
      count: list.length
    }]
    for (var i = 0; i < list.length; i++)
      section.push(appItem(list[i]))
  }
  var cmdTop = cmds.length > 0 && cmds[0].strong
  var appTop = list.length > 0 && strongApp(list[0], query)
  var appsFirst = appTop && !cmdTop
  if (appTop && cmdTop)
    appsFirst = (termClass(list[0].learned) - termClass(cmds[0].signal) || frecency(list[0].learned) - frecency(cmds[0].signal)) > 0
  var launch = appsFirst ? [section, cs] : [cs, section]
  for (var s = 0; s < launch.length; s++) {
    var part = launch[s]
    if (!part.length)
      continue
    var lead = part === cs ? cmdTop : appTop
    if (lead)
      top = top.concat(part)
    else
      bottom = bottom.concat(part)
  }
  var rest = files || []
  var fold = rest.length
  for (var j = 0; j < rest.length; j++) {
    if (rest[j].rowType === "fold") {
      fold = j
      break
    }
  }
  // A snippet's exact keyword (`;sig`) is what the user meant: it goes first.
  var hits = opts.snippets || []
  var sn = []
  if (hits.length) {
    sn = [{
      rowType: "header",
      rowId: "hdr:snippets",
      title: "Snippets",
      kind: "snippets",
      count: hits.length
    }]
    for (var h = 0; h < hits.length; h++)
      sn.push(snippetItem(hits[h]))
  }
  // A short text that names an app or command (`fire`, `sl`, `clip`) is a launch: files go below
  // the launcher sections, at most opts.capFiles of them under one header, with a row that shows the
  // rest (PHASE11-PLAN 11.5). opts.capFiles 0 = never cap.
  var cap = opts.capFiles || 0
  if (cap > 0 && (cmdTop || appTop) && String(query).replace(/^\s+|\s+$/g, "").length <= 4) {
    var fileRows = []
    for (var f = 0; f < fold; f++)
      if (rest[f].rowType === "row")
        fileRows.push(rest[f])
    if (fileRows.length <= cap)
      return sn.concat(top, bottom, opts.ext || [], rest)
    var capped = [{
      rowType: "header",
      rowId: "hdr:files",
      title: "Files",
      kind: "files",
      count: fileRows.length
    }].concat(fileRows.slice(0, cap))
    capped.push({
      rowType: "fold",
      rowId: MORE_FILES,
      title: "Show all " + fileRows.length + " files",
      count: fileRows.length,
      expanded: false
    })
    return sn.concat(top, bottom, opts.ext || [], capped)
  }
  return sn.concat(top, opts.ext || [], rest.slice(0, fold), bottom, rest.slice(fold))
}

// Home: what an empty Super+D shows (D37). pins: home_get's [{item_id, app?}]; apps: apps_query("")
// in frecency order; signals: its command signals; running: command-like items for running timers
// (Client builds them, rowId "cmd:running:<id>"); commands: the command list. Pinned items leave
// Recent, which holds at most `opts.recent` (default 8) apps and run-before commands by frecency.
function home(pins, apps, signals, running, commands, opts) {
  opts = opts || {}
  var max = opts.recent === undefined ? 8 : opts.recent
  var cmds = commands || COMMANDS
  var byId = {}
  for (var c = 0; c < cmds.length; c++)
    byId[cmds[c].id] = cmds[c]
  var out = []
  var pinned = {}
  var pinRows = []
  var ps = pins || []
  for (var i = 0; i < ps.length; i++) {
    var id = String(ps[i].item_id || "")
    if (id.indexOf("app:") === 0 && ps[i].app)
      pinRows.push(appItem(ps[i].app))
    else if (id.indexOf("cmd:") === 0 && byId[id.slice(4)])
      pinRows.push(commandItem(byId[id.slice(4)]))
    else
      continue
    pinned[id] = true
  }
  var section = function (rowId, title, rows) {
    if (!rows.length)
      return
    out.push({
      rowType: "header",
      rowId: rowId,
      title: title,
      kind: rowId.slice(4),
      count: rows.length
    })
    for (var r = 0; r < rows.length; r++)
      out.push(rows[r])
  }
  section("hdr:pinned", "Pinned", pinRows)
  var run = []
  for (var k = 0; k < (running || []).length; k++) {
    var item = commandItem(running[k])
    item.rowId = running[k].rowId
    run.push(item)
  }
  section("hdr:running", "Running", run)
  var recent = []
  var as = apps || []
  for (var a = 0; a < as.length; a++)
    if (!pinned["app:" + as[a].id])
      recent.push({
        item: appItem(as[a]),
        f: frecency(as[a].learned),
        order: a
      })
  var sigs = signals || {}
  for (var s in sigs) {
    // Log Out, Restart and Shut Down never sit one key away on Home.
    if (!byId[s] || byId[s].confirm || pinned["cmd:" + s] || !(sigs[s] && sigs[s].frecency > 0))
      continue
    recent.push({
      item: commandItem(byId[s]),
      f: frecency(sigs[s]),
      order: 1000
    })
  }
  // Apps keep the daemon's order among themselves; a command joins where its frecency puts it.
  recent.sort(function (x, y) {
    if (x.order < 1000 && y.order < 1000)
      return x.order - y.order
    return y.f - x.f || x.order - y.order
  })
  section("hdr:recent", "Recent", recent.slice(0, max).map(function (x) {
    return x.item
  }))
  return out
}

// The row under capped files that shows them all.
var MORE_FILES = "\u0000more-files"

// Row types ↑/↓ can land on (headers and the like are skipped).
var SELECTABLE = ["row", "fold", "app", "clip", "command", "setting", "duration", "timer-new", "timer", "proc", "snippet", "script", "theme", "menu", "extrow", "extension"]

// Clipboard view rows: pinned first, as the daemon returns them; a "Pinned" header when any.
// `headers: false` for the Images grid, whose cells are all thumbnails.
function clipRows(clips, headers) {
  var out = []
  var cs = clips || []
  var pinned = 0
  for (var i = 0; i < cs.length; i++)
    if (cs[i].pinned && headers !== false)
      pinned++
  if (pinned > 0)
    out.push({
      rowType: "header",
      rowId: "hdr:pinned",
      title: "Pinned",
      kind: "pinned",
      count: pinned
    })
  for (var j = 0; j < cs.length; j++) {
    if (pinned > 0 && j === pinned)
      out.push({
        rowType: "header",
        rowId: "hdr:recent",
        title: "Recent",
        kind: "recent",
        count: cs.length - pinned
      })
    out.push(clipItem(cs[j]))
  }
  return out
}

// The rows ↑/↓ visit, in order. The calculator card is not a list row but comes first.
function selectable(rows, hasCalc) {
  var ids = hasCalc ? ["calc:"] : []
  for (var i = 0; i < rows.length; i++) {
    if (SELECTABLE.indexOf(rows[i].rowType) >= 0)
      ids.push(rows[i].rowId)
  }
  return ids
}

// Default selection when the user hasn't moved it: the calculator card, else the first row of
// the list (never the weaker fold).
function defaultSelection(rows, hasCalc) {
  if (hasCalc)
    return "calc:"
  for (var i = 0; i < rows.length; i++) {
    var t = rows[i].rowType
    if (t !== "fold" && SELECTABLE.indexOf(t) >= 0)
      return rows[i].rowId
  }
  return ""
}

// "2 m ago" for the clip rows: seconds, minutes, hours, days.
function ago(at, now) {
  var s = Math.max(0, Math.floor(now - at))
  if (s < 60)
    return "now"
  if (s < 3600)
    return Math.floor(s / 60) + " m ago"
  if (s < 86400)
    return Math.floor(s / 3600) + " h ago"
  return Math.floor(s / 86400) + " d ago"
}

// Action panel filter: every query character in order (case-insensitive). Labels starting with
// the query come first, then word-start matches, then the rest; ties keep the given order.
function filterActions(actions, query) {
  var q = String(query || "").toLowerCase().replace(/\s+/g, "")
  var list = actions || []
  if (!q.length)
    return list.slice()
  var scored = []
  for (var i = 0; i < list.length; i++) {
    var label = String(list[i].label || "").toLowerCase()
    var at = 0
    var ok = true
    for (var c = 0; c < q.length; c++) {
      at = label.indexOf(q.charAt(c), at)
      if (at < 0) {
        ok = false
        break
      }
      at++
    }
    if (!ok)
      continue
    var rank = label.indexOf(q) === 0 ? 0 : (new RegExp("(^|[^a-z0-9])" + q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).test(label) ? 1 : 2)
    scored.push({ rank: rank, i: i })
  }
  scored.sort(function (a, b) {
    return a.rank - b.rank || a.i - b.i
  })
  return scored.map(function (s) {
    return list[s.i]
  })
}

// A row's tags on its right side (design system → ListItem; Phase 17.Q round 2): `naturals` are the tags' own widths,
// `budget` the room (45 % of the row, so the title keeps 55 %). When they don't fit, each shrinks (water-filling: a
// tag narrower than the fair share keeps its width, the rest share what is left) and elides; when a tag would be
// narrower than `min` (~36 px), the last tag is dropped and the rest fitted again. Returns one width per tag, 0 =
// dropped.
function fitTags(naturals, budget, spacing, min) {
  var all = naturals.length
  for (var n = all; n > 0; n--) {
    var room = budget - spacing * (n - 1)
    var out = []
    var total = 0
    for (var i = 0; i < n; i++) {
      out.push(naturals[i])
      total += naturals[i]
    }
    if (total > room) {
      var order = out.map(function (w, k) {
        return k
      }).sort(function (a, b) {
        return out[a] - out[b] || a - b
      })
      var left = room
      for (var j = 0; j < order.length; j++) {
        var share = left / (order.length - j)
        var k = order[j]
        out[k] = Math.max(0, Math.min(naturals[k], Math.floor(share)))
        left -= out[k]
      }
    }
    var smallest = Math.min.apply(null, out)
    if (smallest >= Math.min(min, Math.min.apply(null, naturals.slice(0, n)))) {
      while (out.length < all)
        out.push(0)
      return out
    }
  }
  return naturals.map(function () {
    return 0
  })
}
