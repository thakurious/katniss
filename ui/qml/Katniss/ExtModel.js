.pragma library

// Phase 12 (EXTENSIONS.md): what the panel does with an extension's commands, sources, rows and
// forms. Pure (no QML types), so `scripts/extmodel-test.mjs` runs it under node. The daemon routes;
// this only shapes rows and parses what the user typed into a form.

var GLYPHS = ["audio", "code", "doc", "folder", "image", "pdf", "screenshot", "video", "link", "text", "files", "clipboard", "app", "pin", "settings", "keyboard", "lock", "timer", "process", "snippet", "terminal", "palette", "power", "circle", "checkcircle", "sparkles", "inbox", "calendar", "user"]

// An extension's icon name, as a glyph the panel draws; anything else is a document.
function glyph(icon) {
  return GLYPHS.indexOf(String(icon || "")) >= 0 ? icon : "doc"
}

// Main-list commands for the connected extensions (ListMerge.matchCommands shape). `ext:<ext>:<id>`
// is the command id; `raw.ext` carries what ↵ needs.
function commands(list) {
  var out = []
  for (var i = 0; i < (list || []).length; i++) {
    var e = list[i]
    if (e.state !== "connected")
      continue
    for (var j = 0; j < (e.commands || []).length; j++) {
      var c = e.commands[j]
      out.push({
        id: "ext:" + e.id + ":" + c.id,
        name: c.name,
        subtitle: c.subtitle || e.name,
        keywords: c.keywords || [],
        glyph: glyph(c.icon || e.icon),
        ext: e.id,
        commandKey: c.id,
        opensView: c.opens_view || "",
        action: c.action || ""
      })
    }
  }
  return out
}

// The source a main-field text addresses by prefix, or null. Mirrors the daemon (`ext.rs`).
function prefixSource(list, text) {
  var t = String(text || "").replace(/^\s+/, "")
  for (var i = 0; i < (list || []).length; i++) {
    var e = list[i]
    if (e.state !== "connected")
      continue
    for (var j = 0; j < (e.sources || []).length; j++) {
      var s = e.sources[j]
      if (s.prefix && t.indexOf(s.prefix) === 0)
        return {
          ext: e.id,
          extName: e.name,
          source: s.id,
          name: s.name,
          placeholder: s.placeholder || "",
          prefix: s.prefix,
          icon: s.icon || e.icon || ""
        }
    }
  }
  return null
}

// Whether any connected extension answers the main field (a prefix or a global source).
function hasSources(list) {
  return (list || []).some(function (e) {
    return e.state === "connected" && (e.sources || []).length > 0
  })
}

// One row from an extension as a list item (rowType "extrow"). `where` is "main" or a view session.
function rowItem(ext, row, where) {
  var acc = row.accessory || {}
  return {
    rowType: "extrow",
    rowId: "x:" + ext + ":" + row.id,
    extId: ext,
    itemId: row.id,
    title: row.title,
    name: row.title,
    subtitle: row.subtitle || "",
    glyph: glyph(row.icon),
    accessory: acc.text || "",
    tone: acc.tone || "",
    group: row.group || "",
    actions: row.actions || [],
    // Phase 14: several capsules, `[{text, tone}]`; a lone `accessory` keeps its own drawing.
    accessories: row.accessories || [],
    groupTone: row.group_tone || "",
    raw: row,
    where: where || "main"
  }
}

// Rows grouped by their `group` under headers, in the order the extension sent them. Each header
// carries how many rows follow it in its group (Phase 14) and the group's tone.
function grouped(ext, rows, where, idPrefix) {
  var out = []
  var last = null
  var header = null
  for (var i = 0; i < (rows || []).length; i++) {
    var g = rows[i].group || ""
    if (g.length && g !== last) {
      header = {
        rowType: "header",
        rowId: (idPrefix || "xh:") + g,
        title: g,
        kind: "ext",
        count: 0,
        showCount: true,
        tone: rows[i].group_tone || ""
      }
      out.push(header)
    } else if (!g.length) {
      header = null
    }
    last = g
    if (header)
      header.count++
    out.push(rowItem(ext, rows[i], where))
  }
  return out
}

// The main list's sections for the sources' answers: [{title, rows}] → header + rows.
function mainSections(answers) {
  var out = []
  for (var i = 0; i < (answers || []).length; i++) {
    var a = answers[i]
    if (!(a.rows || []).length)
      continue
    out.push({
      rowType: "header",
      rowId: "hdr:x:" + a.ext + ":" + a.source,
      title: a.title,
      kind: "ext",
      count: a.rows.length
    })
    for (var j = 0; j < a.rows.length; j++)
      out.push(rowItem(a.ext, a.rows[j], "main"))
  }
  return out
}

// The action a key runs on a row: `keys` is "enter", "ctrl+enter", "ctrl+delete", ….
function actionForKey(row, keys) {
  var acts = (row && row.actions) || []
  for (var i = 0; i < acts.length; i++)
    if (acts[i].keys === keys)
      return acts[i]
  // ↵ with no action naming it: the first one.
  return keys === "enter" && acts.length ? acts[0] : null
}

// Ctrl+K: the row's actions in the ActionPanel's shape.
function panelActions(row) {
  var out = []
  var acts = (row && row.actions) || []
  var shown = {
    "enter": "↵",
    "ctrl+enter": "ctrl ↵",
    "shift+enter": "shift ↵",
    "ctrl+delete": "ctrl del",
    "ctrl+e": "ctrl E",
    "ctrl+d": "ctrl D",
    "ctrl+t": "ctrl T",
    "ctrl+l": "ctrl L",
    "ctrl+r": "ctrl R",
    "ctrl+s": "ctrl S",
    "ctrl+g": "ctrl G",
    "ctrl+shift+n": "ctrl shift N",
    "ctrl+shift+c": "ctrl shift C",
    "ctrl+shift+p": "ctrl shift P",
    "ctrl+up": "ctrl ↑",
    "ctrl+down": "ctrl ↓",
    "ctrl+c": "ctrl C",
    "ctrl+z": "ctrl Z"
  }
  for (var n = 1; n <= 9; n++)
    shown["ctrl+" + n] = "ctrl " + n
  for (var i = 0; i < acts.length; i++)
    out.push({
      id: acts[i].id,
      label: acts[i].label,
      keys: acts[i].keys && shown[acts[i].keys] ? shown[acts[i].keys] : "",
      icon: acts[i].icon || "",
      destructive: acts[i].style === "destructive"
    })
  return out
}

// A key event as the extension protocol names it, or "".
function keyName(key, ctrl, shift) {
  var KEY_ENTER = 0x01000004
  var KEY_RETURN = 0x01000005
  var KEY_DELETE = 0x01000007
  var KEY_SPACE = 0x20
  var KEY_E = 0x45
  var KEY_N = 0x4e
  var KEY_D = 0x44
  var KEY_Z = 0x5a
  if (ctrl && key >= 0x31 && key <= 0x39)
    return "ctrl+" + String.fromCharCode(key)
  if (ctrl && key === KEY_Z)
    return "ctrl+z"
  if (key === KEY_RETURN || key === KEY_ENTER)
    return ctrl ? "ctrl+enter" : (shift ? "shift+enter" : "enter")
  if (ctrl && key === KEY_DELETE)
    return "ctrl+delete"
  // ext-ui-4: Ctrl+↑ / Ctrl+↓ (reorder) are in the View keys pool.
  if (ctrl && !shift && (key === 0x01000013 || key === 0x01000015))
    return key === 0x01000013 ? "ctrl+up" : "ctrl+down"
  if (ctrl && key === KEY_E)
    return "ctrl+e"
  // Phase 17.B (D8): Ctrl+N always moves down and Space always types, so neither names an action any more.
  if (ctrl && key === KEY_D)
    return "ctrl+d"
  var letters = {
    "T": "t",
    "L": "l",
    "R": "r",
    "S": "s",
    "G": "g"
  }
  var ch = String.fromCharCode(key)
  if (ctrl && shift && (ch === "N" || ch === "C" || ch === "P"))
    return "ctrl+shift+" + ch.toLowerCase()
  if (ctrl && !shift && letters[ch])
    return "ctrl+" + letters[ch]
  return ""
}

// ---- Forms. ----

var WEEKDAYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"]

function two(n) {
  return (n < 10 ? "0" : "") + n
}

function iso(d) {
  return d.getFullYear() + "-" + two(d.getMonth() + 1) + "-" + two(d.getDate())
}

var MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"]

function monthIndex(word) {
  return MONTHS.indexOf(String(word).slice(0, 3))
}

// What a date field accepts: 2026-11-21, today, tomorrow, a weekday (the next one), +3d. `today`
// is a Date. Returns {iso, label} or null.
function parseDate(text, today) {
  var t = String(text || "").trim().toLowerCase()
  if (!t.length)
    return null
  var d = new Date(today.getFullYear(), today.getMonth(), today.getDate())
  var m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(t)
  if (m) {
    var exact = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]))
    if (exact.getMonth() !== Number(m[2]) - 1)
      return null
    d = exact
  } else if (t === "today") {
  } else if (t === "tomorrow" || t === "tmr") {
    d.setDate(d.getDate() + 1)
  } else if ((m = /^\+(\d{1,3})d?$/.exec(t))) {
    d.setDate(d.getDate() + Number(m[1]))
  } else if ((m = /^\+(\d{1,2})w$/.exec(t))) {
    d.setDate(d.getDate() + 7 * Number(m[1]))
  } else if (t === "next week") {
    d.setDate(d.getDate() + ((8 - d.getDay()) % 7 || 7))
  } else if (t === "eow") {
    d.setDate(d.getDate() + Math.max(0, 5 - d.getDay()))
  } else if (t === "next month") {
    d = new Date(d.getFullYear(), d.getMonth() + 1, 1)
  } else if ((m = /^(\d{1,2}) ([a-z]{3,9})$/.exec(t)) && monthIndex(m[2]) >= 0 || (m = /^([a-z]{3,9}) (\d{1,2})$/.exec(t)) && monthIndex(m[1]) >= 0) {
    var named = /^\d/.test(t) ? {day: Number(m[1]), month: monthIndex(m[2])} : {day: Number(m[2]), month: monthIndex(m[1])}
    var pick = new Date(d.getFullYear(), named.month, named.day)
    if (pick.getMonth() !== named.month)
      return null
    if (pick < d)
      pick = new Date(d.getFullYear() + 1, named.month, named.day)
    d = pick
  } else {
    var day = -1
    for (var i = 0; i < 7; i++)
      if (t.length >= 3 && WEEKDAYS[i].indexOf(t.slice(0, 3)) === 0 && ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"][i].indexOf(t) === 0)
        day = i
    if (day < 0)
      return null
    var ahead = (day - d.getDay() + 7) % 7
    d.setDate(d.getDate() + (ahead === 0 ? 7 : ahead))
  }
  var names = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
  var months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
  return {
    iso: iso(d),
    label: names[d.getDay()] + " " + d.getDate() + " " + months[d.getMonth()]
  }
}

// The values a form submits: each field's `value`, dates resolved to ISO, numbers as numbers, durations as
// "1h 30m", toggles as booleans. Returns {values, missing, why} where `missing` names the first required field
// left empty or the first field that can't be read, and `why` says which (drawn under that field).
function formValues(fields, entered, today) {
  var values = {}
  var missing = ""
  var why = ""
  for (var i = 0; i < (fields || []).length; i++) {
    var f = fields[i]
    var v = entered[f.id] !== undefined ? entered[f.id] : (f.value !== undefined ? f.value : "")
    if (f.kind === "tags") {
      v = tagsOf(f, entered)
      if (f.required && !v.length && !missing)
        missing = f.id
      values[f.id] = v
      continue
    }
    if (f.kind === "toggle" || f.kind === "checkbox") {
      values[f.id] = v === true || v === "true"
      continue
    }
    // Protocol v5: a readonly field is submitted as it was sent; a disabled one keeps its value too.
    if (f.kind === "readonly" || f.disabled === true) {
      values[f.id] = f.value !== undefined && f.value !== null ? f.value : ""
      continue
    }
    var bad = ""
    if (f.kind === "date" && String(v).length) {
      var p = parseDate(v, today)
      v = p ? p.iso : ""
      if (!p)
        bad = "Not a date: try fri, +3d or 12 dec"
    } else if (f.kind === "number" && String(v).trim().length) {
      var num = parseNumber(v)
      v = num === null ? "" : num
      if (num === null)
        bad = "Not a number"
    } else if (f.kind === "duration" && String(v).trim().length) {
      var dur = parseDuration(v)
      v = dur ? dur.text : ""
      if (!dur)
        bad = "Not a duration: like 1h 30m, 45m or 1.5h"
    }
    if (bad && !missing) {
      missing = f.id
      why = bad
    }
    if (f.required && !String(v).length && !missing) {
      missing = f.id
      why = "Fill this in"
    }
    values[f.id] = v
  }
  return {
    values: values,
    missing: missing,
    why: why
  }
}

// ---- Phase 17.E: the design system's form (components TextField, Dropdown, SegmentedControl, Toggle). ----

// A number field's value: a plain decimal (a comma as the decimal point is fine), else null.
function parseNumber(text) {
  var t = String(text === undefined || text === null ? "" : text).trim().replace(",", ".")
  if (!/^[-+]?(\d+\.?\d*|\.\d+)$/.test(t))
    return null
  return Number(t)
}

// What a duration field understood: "1h 30m", "1h30", "45m", "1.5h", "2 hours", "90 min". A bare number is
// refused (minutes or hours?). Returns {minutes, text: "1h 30m" (what is submitted), label: "1 h 30 min"} or null.
function parseDuration(text) {
  var t = String(text || "").trim().toLowerCase()
  if (!t.length)
    return null
  var re = /(\d+(?:[.,]\d+)?)\s*(h|hr|hrs|hour|hours|m|min|mins|minute|minutes)(?![a-z])/g
  var minutes = 0
  var used = ""
  var m
  while ((m = re.exec(t)) !== null) {
    var n = Number(m[1].replace(",", "."))
    minutes += m[2].charAt(0) === "h" ? n * 60 : n
    used += m[0]
  }
  // "1h30": trailing minutes after hours.
  var tail = /^(\d+)\s*h\s*(\d{1,2})$/.exec(t)
  if (tail) {
    minutes = Number(tail[1]) * 60 + Number(tail[2])
    used = t
  }
  if (!used.length || t.replace(/[\s]/g, "").length !== used.replace(/[\s]/g, "").length)
    return null
  minutes = Math.round(minutes)
  if (minutes <= 0)
    return null
  var h = Math.floor(minutes / 60)
  var mm = minutes % 60
  return {
    minutes: minutes,
    text: (h ? h + "h" : "") + (h && mm ? " " : "") + (mm ? mm + "m" : ""),
    label: (h ? h + " h" : "") + (h && mm ? " " : "") + (mm ? mm + " min" : "")
  }
}

// A choice's options as {id, label}, a label that came before (in any case) dropped: "In Progress" appears once.
function uniqueOptions(options) {
  var out = []
  var seen = {}
  for (var i = 0; i < (options || []).length; i++) {
    var o = options[i]
    var id = String(o !== null && typeof o === "object" ? (o.id !== undefined ? o.id : o.label) : o)
    var label = String(o !== null && typeof o === "object" && o.label !== undefined ? o.label : id)
    var key = label.trim().toLowerCase()
    if (seen[key])
      continue
    seen[key] = true
    out.push({
      id: id,
      label: label
    })
  }
  return out
}

// Which of `options` ({id, label}) the value names: its id, else its label in any case; -1 for none.
function optionIndex(options, value) {
  if (value === undefined || value === null)
    return -1
  var v = String(value)
  for (var i = 0; i < (options || []).length; i++)
    if (String(options[i].id) === v)
      return i
  var low = v.trim().toLowerCase()
  for (var j = 0; j < (options || []).length; j++)
    if (String(options[j].label).trim().toLowerCase() === low)
      return j
  return -1
}

// How a field is drawn: text, multiline, date, number, duration, tags, toggle, checkbox, segmented (a choice
// of 2 to 5 options) or dropdown (more; it filters above 8). Protocol v5's `dropdown`, `segmented` and `email` kinds
// are understood too.
function fieldMode(field) {
  var k = field.kind || "text"
  if (k === "choice")
    return uniqueOptions(field.options).length <= 5 ? "segmented" : "dropdown"
  if (k === "email")
    return "tags"
  var known = ["text", "multiline", "date", "number", "duration", "tags", "toggle", "checkbox", "segmented", "dropdown", "readonly"]
  return known.indexOf(k) >= 0 ? k : "text"
}

// The form's rows: each field alone, except that number and duration fields next to each other share a row,
// up to three (ScreenJiraEdit: Points · Estimate · Remaining). Returns [[field index]].
function formRows(fields) {
  var rows = []
  for (var i = 0; i < (fields || []).length; i++) {
    var mode = fieldMode(fields[i])
    var short = mode === "number" || mode === "duration"
    var last = rows.length ? rows[rows.length - 1] : null
    if (short && last && last.short && last.items.length < 3)
      last.items.push(i)
    else
      rows.push({
        short: short,
        items: [i]
      })
  }
  return rows.map(function (r) {
    return r.items
  })
}

// ---- Phase 14: the date picker and the searchable choice. ----

function dateOf(isoText) {
  var m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(isoText || ""))
  return m ? new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])) : null
}

// An ISO day moved by `n` days (negative goes back).
function shiftDay(isoText, n) {
  var d = dateOf(isoText)
  if (!d)
    return isoText
  d.setDate(d.getDate() + n)
  return iso(d)
}

// An ISO day moved by `n` months, kept inside the target month (31 Jan + 1 month = 28/29 Feb).
function shiftMonth(isoText, n) {
  var d = dateOf(isoText)
  if (!d)
    return isoText
  var want = d.getMonth() + n
  var moved = new Date(d.getFullYear(), want, 1)
  var last = new Date(moved.getFullYear(), moved.getMonth() + 1, 0).getDate()
  moved.setDate(Math.min(d.getDate(), last))
  return iso(moved)
}

// The month of `focusIso` as weeks (Monday first) for a picker: {title, weeks: [[cell × 7]]}. A cell is
// {day, iso, other (outside the month), today, selected}. Always six weeks, so the picker never jumps.
function monthGrid(focusIso, selectedIso, todayIso) {
  var f = dateOf(focusIso) || new Date()
  var names = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]
  var first = new Date(f.getFullYear(), f.getMonth(), 1)
  var lead = (first.getDay() + 6) % 7
  var start = new Date(first.getFullYear(), first.getMonth(), 1 - lead)
  var weeks = []
  for (var w = 0; w < 6; w++) {
    var row = []
    for (var i = 0; i < 7; i++) {
      var d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + w * 7 + i)
      var key = iso(d)
      row.push({
        day: d.getDate(),
        iso: key,
        other: d.getMonth() !== f.getMonth(),
        today: key === todayIso,
        selected: key === selectedIso
      })
    }
    weeks.push(row)
  }
  return {
    title: names[f.getMonth()] + " " + f.getFullYear(),
    weeks: weeks
  }
}

// The options that match what was typed into a searchable choice (label or id contains it, any case),
// at most `limit`, the current value's option first when nothing was typed.
function filterOptions(options, typed, current, limit) {
  var q = String(typed || "").trim().toLowerCase()
  var out = []
  for (var i = 0; i < (options || []).length; i++) {
    var o = options[i]
    var id = String(o.id !== undefined ? o.id : o)
    var label = String(o.label !== undefined ? o.label : id)
    if (!q.length || label.toLowerCase().indexOf(q) >= 0 || id.toLowerCase().indexOf(q) >= 0)
      out.push({
        id: id,
        label: label
      })
  }
  if (!q.length && current !== undefined)
    out.sort(function (a, b) {
      return (a.id === String(current) ? 0 : 1) - (b.id === String(current) ? 0 : 1)
    })
  return out.slice(0, limit || 8)
}

// The label of the option with this id (or the id itself).
function optionLabel(options, id) {
  for (var i = 0; i < (options || []).length; i++) {
    var o = options[i]
    if (String(o.id !== undefined ? o.id : o) === String(id))
      return String(o.label !== undefined ? o.label : o.id)
  }
  return String(id || "")
}

// ---- Phase 15: a list of names picked from a saved list or typed new (form field kind "tags"). ----

// The names a tags field holds now: what was entered, else its initial `value`, as trimmed strings once each.
function tagsOf(field, entered) {
  var v = entered && entered[field.id] !== undefined ? entered[field.id] : field.value
  // A list from the panel may be a Qt list wrapper rather than a JS array: anything with a length counts.
  var src = v && typeof v === "object" && v.length !== undefined ? v : []
  var out = []
  for (var i = 0; i < src.length; i++) {
    var s = String(src[i]).replace(/^\s+|\s+$/g, "")
    if (s.length && !hasTag(out, s))
      out.push(s)
  }
  return out
}

function hasTag(list, name) {
  var q = String(name).toLowerCase()
  for (var i = 0; i < (list || []).length; i++)
    if (String(list[i]).toLowerCase() === q)
      return true
  return false
}

// `list` with `name` added (trimmed; a name already there in any case is not added twice).
function addTag(list, name) {
  var n = String(name || "").replace(/^\s+|\s+$/g, "")
  var out = (list || []).slice()
  if (n.length && !hasTag(out, n))
    out.push(n)
  return out
}

function removeTag(list, name) {
  var q = String(name).toLowerCase()
  return (list || []).filter(function (t) {
    return String(t).toLowerCase() !== q
  })
}

// What the box offers for what was typed: the saved names not chosen yet whose text starts with it, then
// whose words start with it, then that contain it; an empty box offers the first saved names (the extension
// lists the most used first). When the typed text is not a saved or chosen name, "Add “text”" comes last.
// Each item: {name, label, isNew}.
function tagSuggestions(options, typed, selected, limit) {
  var q = String(typed || "").replace(/^\s+|\s+$/g, "")
  var ql = q.toLowerCase()
  var starts = []
  var words = []
  var inside = []
  var exact = false
  for (var i = 0; i < (options || []).length; i++) {
    var o = options[i]
    var name = String(o.label !== undefined ? o.label : (o.id !== undefined ? o.id : o))
    var nl = name.toLowerCase()
    if (hasTag(selected, name))
      continue
    if (nl === ql)
      exact = true
    var item = {
      name: name,
      label: name,
      isNew: false
    }
    if (!ql.length || nl.indexOf(ql) === 0)
      starts.push(item)
    else if (nl.split(/[\s._-]+/).some(function (w) {
      return w.indexOf(ql) === 0
    }))
      words.push(item)
    else if (nl.indexOf(ql) >= 0)
      inside.push(item)
  }
  var out = starts.concat(words, inside).slice(0, limit || 6)
  if (q.length && !exact && !hasTag(selected, q))
    out.push({
      name: q,
      label: "Add \u201c" + q + "\u201d",
      isNew: true
    })
  return out
}

// ---- Protocol v5 (Phase 17.G): detail views, streams with parts, forms that guard their draft. ----

// What a form field may take keys: a readonly or disabled field is skipped by Tab and never focused.
function focusable(field) {
  return !!field && field.kind !== "readonly" && field.disabled !== true
}

// Whether the user changed a form: any entered value that differs from the field's own (tags compared as lists).
function isDirty(fields, entered) {
  var e = entered || {}
  for (var i = 0; i < (fields || []).length; i++) {
    var f = fields[i]
    if (!(f.id in e) || !focusable(f))
      continue
    var was = f.value === undefined || f.value === null ? "" : f.value
    var now = e[f.id]
    if (Array.isArray(was) || Array.isArray(now)) {
      if ((Array.isArray(was) ? was : []).join("\u0001") !== (Array.isArray(now) ? now : []).join("\u0001"))
        return true
    } else if (String(was) !== String(now)) {
      return true
    }
  }
  return false
}

// A text preview's stream (contract 17.G "Streams"): the text so far, katniss-paneld's blocks of it, and the parts.
function newStream(preview) {
  var initial = String((preview && preview.initial) || "")
  return {
    text: initial,
    blocks: null,
    streaming: true,
    error: "",
    status: "",
    sources: [],
    suggestions: [],
    finish: null,
    gotText: initial.length > 0
  }
}

// One `ext_text` event applied to a stream (a new object; the old one is untouched). `blocks` are kept until an event
// brings new ones; a text change without blocks drops them so the panel parses the text itself.
function applyText(st, msg) {
  var out = {}
  for (var k in st)
    out[k] = st[k]
  var changed = false
  if (msg.replace !== null && msg.replace !== undefined) {
    out.text = String(msg.replace)
    changed = true
  } else if (msg.delta) {
    out.text = st.text + msg.delta
    changed = true
  }
  if (msg.blocks !== null && msg.blocks !== undefined && msg.blocks.length !== undefined)
    out.blocks = msg.blocks
  else if (changed)
    out.blocks = null
  if (msg.status !== null && msg.status !== undefined)
    out.status = String(msg.status)
  if (msg.sources && msg.sources.length !== undefined)
    out.sources = msg.sources
  if (msg.suggestions && msg.suggestions.length !== undefined)
    out.suggestions = msg.suggestions.slice(0, 3)
  if (msg.finish)
    out.finish = msg.finish
  if (msg.error)
    out.error = String(msg.error)
  if (msg.done || msg.error || msg.finish)
    out.streaming = false
  out.gotText = st.gotText || out.text.length > 0
  return out
}

// "2.1 s", "12 s", "1 min 5 s".
function seconds(ms) {
  var s = Number(ms) / 1000
  if (!(s >= 0))
    return ""
  if (s < 10)
    return (Math.round(s * 10) / 10).toFixed(1) + " s"
  if (s < 60)
    return Math.round(s) + " s"
  var m = Math.floor(s / 60)
  return m + " min " + Math.round(s - m * 60) + " s"
}

// The thinking line: {phase: "active" (spinner + shimmer) | "done" (a caption) | "none", text}. Active while the
// stream runs and no text has arrived; then the last status as a caption, with the time once `finish` arrives.
function thinking(st) {
  if (!st || !st.status)
    return {
      phase: "none",
      text: ""
    }
  if (st.streaming && !st.gotText && !st.error)
    return {
      phase: "active",
      text: st.status
    }
  var t = st.status
  if (st.finish && st.finish.elapsed_ms !== undefined && st.finish.elapsed_ms !== null)
    t += " in " + seconds(st.finish.elapsed_ms)
  return {
    phase: "done",
    text: t
  }
}

// The action bar's status for an answer: "Answered in 4.2 s · 3 sources · sonnet" once finished, the thinking words
// while it runs, else "".
function answerStatus(st) {
  if (!st)
    return ""
  if (st.finish) {
    var parts = []
    if (st.finish.elapsed_ms !== undefined && st.finish.elapsed_ms !== null)
      parts.push("Answered in " + seconds(st.finish.elapsed_ms))
    else
      parts.push("Answered")
    var n = (st.sources || []).length
    if (n)
      parts.push(n + (n === 1 ? " source" : " sources"))
    if (st.finish.model)
      parts.push(String(st.finish.model))
    return parts.join(" · ")
  }
  return st.streaming ? (st.status || "") : ""
}

// Every source a detail shows: the stream's, then each top-level `sources` block's items, in order.
function allSources(streamSources, blocks) {
  var out = (streamSources || []).slice()
  for (var i = 0; i < (blocks || []).length; i++)
    if (blocks[i] && blocks[i].type === "sources")
      out = out.concat(blocks[i].items || [])
  return out
}

// The source Ctrl+n opens: the one numbered n, else null.
function sourceFor(list, n) {
  for (var i = 0; i < (list || []).length; i++)
    if (Number(list[i].n) === Number(n))
      return list[i]
  return null
}

// Ctrl+K in a detail view: its actions, then "Open source n" for the first nine sources no action's key claims.
function detailActions(actions, sources) {
  var out = panelActions({
    actions: actions || []
  })
  var claimed = {}
  for (var i = 0; i < (actions || []).length; i++)
    if (actions[i].keys)
      claimed[actions[i].keys] = true
  for (var j = 0; j < (sources || []).length; j++) {
    var n = Number(sources[j].n)
    if (!(n >= 1 && n <= 9) || claimed["ctrl+" + n])
      continue
    out.push({
      id: "source:" + n,
      label: "Open " + (sources[j].title || "source " + n),
      keys: "ctrl " + n,
      icon: "file-text",
      destructive: false
    })
  }
  return out
}

// The empty state a view shows: `ext_view_state.empty` while one is set ({title, subtitle?, icon?}), else the
// declaration's (`empty.by_chip[filter]`, else `empty`); `title` falls back to "Nothing here".
function emptyText(decl, filter, stateEmpty) {
  if (stateEmpty && stateEmpty.title)
    return {
      title: String(stateEmpty.title),
      subtitle: stateEmpty.subtitle ? String(stateEmpty.subtitle) : "",
      icon: stateEmpty.icon ? String(stateEmpty.icon) : ""
    }
  var e = (decl && decl.empty) || {}
  var byChip = e.by_chip || e.by_scope || {}
  var pick = byChip[filter] || e
  return {
    title: pick.title ? String(pick.title) : "Nothing here",
    subtitle: pick.subtitle ? String(pick.subtitle) : "",
    icon: pick.icon ? String(pick.icon) : ""
  }
}

// What a saved view in the push trail keeps: enough to draw it again without asking the extension.
function viewFrame(v) {
  return {
    ext: v.ext,
    accessory: v.accessory || null,
    loading: !!v.loading,
    stateStatus: v.stateStatus === undefined ? null : v.stateStatus,
    stateEmpty: v.stateEmpty || null,
    session: v.session,
    decl: v.decl,
    held: v.held,
    status: v.status,
    counts: v.counts,
    filter: v.filter,
    lastParams: v.lastParams,
    query: v.query,
    selection: v.selection,
    navigated: v.navigated,
    detail: v.detail,
    pane: v.pane
  }
}

// ---- ext-ui-4: the search accessory (a dropdown, a date or a status word at the right end of the query band). ----

var SHORT_DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
var SHORT_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]

// "2026-11-26" → "Thu 26 Nov" (the year only when it isn't this one).
function shortDay(isoText, today) {
  var d = dateOf(isoText)
  if (!d)
    return ""
  var now = today || new Date()
  return SHORT_DAYS[d.getDay()] + " " + d.getDate() + " " + SHORT_MONTHS[d.getMonth()] + (d.getFullYear() !== now.getFullYear() ? " " + d.getFullYear() : "")
}

// An accessory as katniss-paneld sent it, or null when there is none (or it can't be drawn).
function accessoryOf(spec) {
  if (!spec || typeof spec !== "object")
    return null
  if (spec.kind === "status")
    return spec.text ? spec : null
  if ((spec.kind === "dropdown" && (spec.options || []).length) || spec.kind === "date")
    return spec.id ? spec : null
  return null
}

// What the trigger in the query band shows: {icon, text, chevron, placeholder}.
function accessoryTrigger(acc, today) {
  acc = accessoryOf(acc)
  if (!acc)
    return null
  if (acc.kind === "status")
    return {
      icon: acc.icon || "",
      text: acc.text,
      chevron: false,
      placeholder: false
    }
  if (acc.kind === "dropdown") {
    var label = optionLabel(acc.options, acc.value)
    return {
      icon: "",
      text: label || acc.label || "",
      chevron: true,
      placeholder: !label
    }
  }
  var shown = acc.value ? shortDay(acc.value, today) : ""
  return {
    icon: "calendar",
    text: shown || acc.placeholder || acc.label || "Pick a date",
    chevron: true,
    placeholder: !shown
  }
}

// Ctrl+K lists it as "<label>…" in its own group (above copy actions); a status word is not an action.
function accessoryAction(acc) {
  acc = accessoryOf(acc)
  if (!acc || acc.kind === "status")
    return null
  var label = acc.label || (acc.kind === "date" ? (acc.placeholder || "Pick a date") : "Filter")
  return {
    id: "accessory:" + acc.id,
    label: label.replace(/[.…]+$/, "") + "…",
    keys: "",
    icon: acc.kind === "date" ? "calendar" : "filter",
    destructive: false,
    group: "accessory"
  }
}

// A dropdown accessory's menu rows ({id, label, checked}), filtered by what was typed when it has more than eight.
function accessoryItems(acc, typed) {
  acc = accessoryOf(acc)
  if (!acc || acc.kind !== "dropdown")
    return []
  var opts = acc.options
  var t = String(typed || "").toLowerCase()
  if (t.length && opts.length > 8)
    opts = opts.filter(function (o) {
      return String(o.label).toLowerCase().indexOf(t) >= 0
    })
  return opts.map(function (o) {
    return {
      id: o.id,
      label: o.label,
      checked: o.id === acc.value
    }
  })
}

// The accessory with a new value (what the panel shows at once, before the extension answers).
function withAccessoryValue(acc, value) {
  var out = {}
  for (var k in acc)
    out[k] = acc[k]
  out.value = value
  return out
}

// ---- ext-ui-4: layout `grid`. ----

// Rows for a grid: no section headers (tiles flow), each row as a list item.
function tiles(ext, rows, where) {
  return (rows || []).map(function (r) {
    return rowItem(ext, r, where)
  })
}
