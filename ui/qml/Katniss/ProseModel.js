.pragma library

// Phase 17.D (design system → Content rendering, component Prose): pure helpers for the Prose renderer.
//
// - `parse(markdown)` turns Markdown into the block list katniss-paneld sends as `preview.blocks` / `ext_text.blocks`
//   (contract 17.C/D/E §1). It is the fallback for a preview without `blocks` (an older daemon, a stream that
//   has not been parsed yet), so a pane never hands Markdown to Qt's TextEdit.MarkdownText. CommonMark block
//   structure (ATX/setext headings, paragraphs, bullet/ordered/task lists with nesting, fenced and indented
//   code, quotes, thematic breaks) plus GFM tables and strikethrough. Before parsing: YAML front matter and
//   HTML comments are dropped, Obsidian [[wiki links]] become obsidian-wiki: links, Unicode superscript digit
//   runs and bracket citations [3] become citations.
// - `inline(text)` is the inline half: escaped text plus only <b> <i> <s> <code> <a href> <cite> <br>.
// - `rich(html, style)` turns that inline HTML into Qt rich text whose spans carry the design tokens.
// - `plain(html)` is the text a reader copies.
//
// Tested under node: scripts/prosemodel-test.mjs.

var SUP = "⁰¹²³⁴⁵⁶⁷⁸⁹"

function escapeHtml(s) {
  return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;")
}

function unescapeHtml(s) {
  return String(s).replace(/&quot;/g, "\"").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&#(\d+);/g, function (m, n) {
    return String.fromCharCode(parseInt(n, 10))
  }).replace(/&amp;/g, "&")
}

// ---------------------------------------------------------------- preprocessing

function preprocess(md) {
  var s = String(md || "").replace(/\r\n?/g, "\n").replace(/\t/g, "    ")
  // YAML front matter: a leading --- … --- (or …) block.
  var fm = /^---[ ]*\n[\s\S]*?\n(?:---|\.\.\.)[ ]*(?:\n|$)/.exec(s)
  if (fm)
    s = s.slice(fm[0].length)
  // HTML comments, Katniss's region markers among them; an unterminated one (mid-stream) runs to the end.
  s = s.replace(/<!--[\s\S]*?-->/g, "").replace(/<!--[\s\S]*$/, "")
  return s
}

// ---------------------------------------------------------------- inline

var ASCII_PUNCT = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"

function isSpace(c) {
  return c === "" || /\s/.test(c)
}
function isPunct(c) {
  return c !== "" && (ASCII_PUNCT.indexOf(c) >= 0 || /[ -⁯⸀-⹿　-〿«»¡¿·§¶]/.test(c))
}

// Finds the `]` that closes the `[` at i, skipping escapes and code spans; -1 when there is none.
function closingBracket(s, i) {
  var depth = 0
  for (var j = i; j < s.length; j++) {
    var c = s[j]
    if (c === "\\") {
      j++
    } else if (c === "`") {
      var run = /^`+/.exec(s.slice(j))[0]
      var end = s.indexOf(run, j + run.length)
      if (end > 0)
        j = end + run.length - 1
    } else if (c === "[") {
      depth++
    } else if (c === "]") {
      depth--
      if (depth === 0)
        return j
    }
  }
  return -1
}

// A link destination and optional title after `(`: {url, end} (end = index after `)`), or null.
function linkTail(s, i) {
  if (s[i] !== "(")
    return null
  var j = i + 1
  while (j < s.length && (s[j] === " " || s[j] === "\n"))
    j++
  var url = ""
  if (s[j] === "<") {
    var close = s.indexOf(">", j)
    if (close < 0)
      return null
    url = s.slice(j + 1, close)
    j = close + 1
  } else {
    var depth = 0
    var start = j
    while (j < s.length) {
      var c = s[j]
      if (c === "\\" && j + 1 < s.length) {
        j += 2
        continue
      }
      if (c === " " || c === "\n")
        break
      if (c === "(")
        depth++
      else if (c === ")") {
        if (depth === 0)
          break
        depth--
      }
      j++
    }
    url = s.slice(start, j).replace(/\\(.)/g, "$1")
  }
  while (j < s.length && (s[j] === " " || s[j] === "\n"))
    j++
  if (s[j] === "\"" || s[j] === "'") {
    var q = s.indexOf(s[j], j + 1)
    if (q < 0)
      return null
    j = q + 1
    while (j < s.length && (s[j] === " " || s[j] === "\n"))
      j++
  }
  if (s[j] !== ")")
    return null
  return {
    "url": url,
    "end": j + 1
  }
}

function wikiLink(inner) {
  var bar = inner.indexOf("|")
  var path = (bar >= 0 ? inner.slice(0, bar) : inner).trim()
  var label = bar >= 0 ? inner.slice(bar + 1).trim() : ""
  if (!label) {
    var seg = path.split("/")
    label = seg[seg.length - 1].replace(/\.md$/i, "")
    var hash = label.indexOf("#")
    if (hash > 0)
      label = label.slice(0, hash)
  }
  return "<a href=\"" + escapeHtml("obsidian-wiki:" + path) + "\">" + escapeHtml(label) + "</a>"
}

// Inline Markdown → H (contract §1). Emphasis follows CommonMark's delimiter-run rules (flanking, the
// intraword `_` rule, the rule of three), so snake_case and 2*3*4 stay literal.
function inline(src) {
  var s = String(src || "")
  var nodes = []
  var text = ""
  function flush() {
    if (text.length) {
      nodes.push({
        "t": "text",
        "s": text
      })
      text = ""
    }
  }
  function html(h) {
    flush()
    nodes.push({
      "t": "html",
      "s": h
    })
  }
  var i = 0
  while (i < s.length) {
    var c = s[i]
    var rest
    if (c === "\\") {
      var n = s[i + 1]
      if (n === "\n") {
        html("<br>")
        i += 2
        while (s[i] === " ")
          i++
        continue
      }
      if (n !== undefined && ASCII_PUNCT.indexOf(n) >= 0) {
        text += n
        i += 2
        continue
      }
      text += c
      i++
      continue
    }
    if (c === "\n") {
      var m = / +$/.exec(text)
      var hard = m && m[0].length >= 2
      if (m)
        text = text.slice(0, text.length - m[0].length)
      if (hard)
        html("<br>")
      else
        text += " "
      i++
      while (s[i] === " ")
        i++
      continue
    }
    if (c === "`") {
      var run = /^`+/.exec(s.slice(i))[0]
      var end = -1
      var k = i + run.length
      while (k < s.length) {
        var at = s.indexOf(run, k)
        if (at < 0)
          break
        if (s[at + run.length] !== "`" && s[at - 1] !== "`") {
          end = at
          break
        }
        k = at + run.length
        while (s[k] === "`")
          k++
      }
      if (end < 0) {
        text += run
        i += run.length
        continue
      }
      var code = s.slice(i + run.length, end).replace(/\n/g, " ")
      if (code.length > 2 && code[0] === " " && code[code.length - 1] === " " && code.trim().length)
        code = code.slice(1, -1)
      html("<code>" + escapeHtml(code) + "</code>")
      i = end + run.length
      continue
    }
    if (c === "[" && s[i + 1] === "[") {
      var wend = s.indexOf("]]", i + 2)
      if (wend > i + 2 && s.slice(i + 2, wend).indexOf("\n") < 0) {
        html(wikiLink(s.slice(i + 2, wend)))
        i = wend + 2
        continue
      }
    }
    if (c === "!" && s[i + 1] === "[") {
      var ib = closingBracket(s, i + 1)
      var itail = ib > 0 ? linkTail(s, ib + 1) : null
      if (itail) {
        // Images become their alt text.
        text += s.slice(i + 2, ib).replace(/\\(.)/g, "$1")
        i = itail.end
        continue
      }
    }
    if (c === "[") {
      var cite = /^\[(\d{1,4})\]/.exec(s.slice(i))
      if (cite && s[i + cite[0].length] !== "(" && s[i + cite[0].length] !== ":") {
        html("<cite>" + parseInt(cite[1], 10) + "</cite>")
        i += cite[0].length
        continue
      }
      var b = closingBracket(s, i)
      var tail = b > 0 ? linkTail(s, b + 1) : null
      if (tail) {
        html("<a href=\"" + escapeHtml(tail.url) + "\">" + inline(s.slice(i + 1, b)) + "</a>")
        i = tail.end
        continue
      }
    }
    if (c === "<") {
      var auto = /^<((?:https?|mailto|obsidian|file):[^\s<>]*)>/i.exec(s.slice(i))
      if (auto) {
        html("<a href=\"" + escapeHtml(auto[1]) + "\">" + escapeHtml(auto[1]) + "</a>")
        i += auto[0].length
        continue
      }
    }
    if (SUP.indexOf(c) >= 0) {
      rest = /^[⁰¹²³⁴⁵⁶⁷⁸⁹]+/.exec(s.slice(i))[0]
      var digits = ""
      for (var d = 0; d < rest.length; d++)
        digits += SUP.indexOf(rest[d])
      html("<cite>" + parseInt(digits, 10) + "</cite>")
      i += rest.length
      // "⁶ ¹¹" and "⁶,¹¹" are cites 6 and 11: the separator between two runs goes.
      var sep = /^[ ,]+(?=[⁰¹²³⁴⁵⁶⁷⁸⁹])/.exec(s.slice(i))
      if (sep)
        i += sep[0].length
      continue
    }
    if (c === "*" || c === "_" || c === "~") {
      var drun = new RegExp("^\\" + c + "+").exec(s.slice(i))[0]
      var before = i > 0 ? s[i - 1] : ""
      var after = s[i + drun.length] || ""
      var left = !isSpace(after) && (!isPunct(after) || isSpace(before) || isPunct(before))
      var right = !isSpace(before) && (!isPunct(before) || isSpace(after) || isPunct(after))
      var open = left, close = right
      if (c === "_") {
        open = left && (!right || isPunct(before))
        close = right && (!left || isPunct(after))
      }
      if (c === "~" && drun.length > 2) {
        text += drun
        i += drun.length
        continue
      }
      flush()
      nodes.push({
        "t": "delim",
        "ch": c,
        "n": drun.length,
        "orig": drun.length,
        "open": open,
        "close": close
      })
      i += drun.length
      continue
    }
    text += c
    i++
  }
  flush()
  return emphasis(nodes)
}

function render(nodes) {
  var out = ""
  for (var i = 0; i < nodes.length; i++) {
    var nd = nodes[i]
    if (nd.t === "text")
      out += escapeHtml(nd.s)
    else if (nd.t === "html")
      out += nd.s
    else
      out += escapeHtml(new Array(nd.n + 1).join(nd.ch))
  }
  return out
}

// CommonMark "process emphasis", folding each matched pair and what is between it into one html node.
function emphasis(nodes) {
  var ci = 0
  while (ci < nodes.length) {
    var closer = nodes[ci]
    if (closer.t !== "delim" || !closer.close || closer.n === 0) {
      ci++
      continue
    }
    var oi = -1
    for (var j = ci - 1; j >= 0; j--) {
      var o = nodes[j]
      if (o.t !== "delim" || !o.open || o.ch !== closer.ch || o.n === 0)
        continue
      if (o.ch === "~" && o.n !== closer.n)
        continue
      if (o.ch !== "~" && (o.close || closer.open) && (o.orig + closer.orig) % 3 === 0 && !(o.orig % 3 === 0 && closer.orig % 3 === 0))
        continue
      oi = j
      break
    }
    if (oi < 0) {
      ci++
      continue
    }
    var opener = nodes[oi]
    var use = opener.ch === "~" ? opener.n : (opener.n >= 2 && closer.n >= 2 ? 2 : 1)
    var tag = opener.ch === "~" ? "s" : (use === 2 ? "b" : "i")
    var inner = render(nodes.slice(oi + 1, ci))
    opener.n -= use
    closer.n -= use
    var folded = {
      "t": "html",
      "s": "<" + tag + ">" + inner + "</" + tag + ">"
    }
    nodes.splice(oi + 1, ci - oi - 1, folded)
    ci = oi + 2
    if (opener.n === 0) {
      nodes.splice(oi, 1)
      ci--
    }
    if (closer.n === 0)
      nodes.splice(ci, 1)
    // A closer with delimiters left is looked at again (ci now points at it, or past it when used up).
  }
  return render(nodes)
}

// ---------------------------------------------------------------- blocks

var RE_FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)[^`]*$/
var RE_ATX = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/
var RE_HR = /^ {0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$/
var RE_QUOTE = /^ {0,3}> ?/
var RE_ITEM = /^( {0,3})([-*+]|\d{1,9}[.)])( {1,4}(?! )| *$)/
var RE_SETEXT = /^ {0,3}(=+|-+)[ \t]*$/
var RE_TABLE_SEP = /^ {0,3}\|?[ \t]*:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/

function blank(line) {
  return /^\s*$/.test(line)
}

function splitRow(line) {
  var s = line.trim()
  if (s[0] === "|")
    s = s.slice(1)
  if (s.length && s[s.length - 1] === "|" && s[s.length - 2] !== "\\")
    s = s.slice(0, -1)
  var cells = []
  var cur = ""
  var inCode = false
  for (var i = 0; i < s.length; i++) {
    var c = s[i]
    if (c === "\\" && s[i + 1] === "|") {
      cur += "|"
      i++
    } else if (c === "`") {
      inCode = !inCode
      cur += c
    } else if (c === "|" && !inCode) {
      cells.push(cur.trim())
      cur = ""
    } else
      cur += c
  }
  cells.push(cur.trim())
  return cells
}

// Does `line` start a block that interrupts a paragraph?
function interrupts(line) {
  if (RE_FENCE.test(line) || RE_ATX.test(line) || RE_HR.test(line) || RE_QUOTE.test(line))
    return true
  var m = RE_ITEM.exec(line)
  if (m) {
    var rest = line.slice(m[0].length)
    // An empty item, or an ordered list not starting at 1, cannot interrupt a paragraph (CommonMark).
    if (blank(rest))
      return false
    if (/^\d/.test(m[2]) && parseInt(m[2], 10) !== 1)
      return false
    return true
  }
  return false
}

function itemInfo(line) {
  var m = RE_ITEM.exec(line)
  if (!m)
    return null
  var marker = m[2]
  var ordered = /^\d/.test(marker)
  var spaces = m[3].length
  var restBlank = blank(line.slice(m[0].length))
  // Content indent: marker width plus 1-4 spaces (1 when the item starts blank or with 5+ spaces = code).
  var pad = restBlank ? 1 : spaces
  return {
    "indent": m[1].length,
    "ordered": ordered,
    "bullet": ordered ? marker[marker.length - 1] : marker,
    "start": ordered ? parseInt(marker, 10) : 1,
    "content": m[1].length + marker.length + pad,
    "first": restBlank ? "" : line.slice(m[1].length + marker.length + pad)
  }
}

function stripIndent(line, n) {
  var i = 0
  while (i < n && line[i] === " ")
    i++
  return line.slice(i)
}

function parseLines(lines) {
  var blocks = []
  var i = 0
  var para = null
  function endPara() {
    if (para !== null) {
      blocks.push({
        "type": "paragraph",
        "html": inline(para.join("\n").replace(/^\s+|\s+$/g, ""))
      })
      para = null
    }
  }
  while (i < lines.length) {
    var line = lines[i]
    var m
    if (blank(line)) {
      endPara()
      i++
      continue
    }
    // Setext heading underline under a paragraph.
    if (para !== null && para.length && (m = RE_SETEXT.exec(line))) {
      blocks.push({
        "type": "heading",
        "level": m[1][0] === "=" ? 1 : 2,
        "html": inline(para.join("\n").trim())
      })
      para = null
      i++
      continue
    }
    // GFM table: a header row, then the delimiter row with the same number of cells.
    if (line.indexOf("|") >= 0 && i + 1 < lines.length && RE_TABLE_SEP.test(lines[i + 1])) {
      var header = splitRow(line)
      var seps = splitRow(lines[i + 1])
      if (header.length === seps.length) {
        endPara()
        var align = seps.map(function (x) {
          var l = x[0] === ":", r = x[x.length - 1] === ":"
          return l && r ? "center" : (r ? "right" : (l ? "left" : "none"))
        })
        var rows = []
        i += 2
        while (i < lines.length && !blank(lines[i]) && !interrupts(lines[i])) {
          var cells = splitRow(lines[i])
          var row = []
          for (var c = 0; c < header.length; c++)
            row.push(inline(cells[c] || ""))
          rows.push(row)
          i++
        }
        blocks.push({
          "type": "table",
          "align": align,
          "header": header.map(inline),
          "rows": rows
        })
        continue
      }
    }
    if (para !== null && !interrupts(line)) {
      para.push(line)
      i++
      continue
    }
    endPara()
    if ((m = RE_FENCE.exec(line))) {
      var fence = m[1]
      var indent = /^ */.exec(line)[0].length
      var body = []
      i++
      while (i < lines.length) {
        var fl = lines[i]
        var close = new RegExp("^ {0,3}" + fence[0] + "{" + fence.length + ",}[ \\t]*$")
        if (close.test(fl)) {
          i++
          break
        }
        body.push(stripIndent(fl, indent))
        i++
      }
      blocks.push({
        "type": "code",
        "lang": fence[0] === "`" || m[2] ? m[2] : "",
        "text": body.length ? body.join("\n") + "\n" : ""
      })
      continue
    }
    if (/^ {4}/.test(line)) {
      var code = []
      while (i < lines.length && (/^ {4}/.test(lines[i]) || blank(lines[i]))) {
        code.push(lines[i].slice(4))
        i++
      }
      while (code.length && blank(code[code.length - 1]))
        code.pop()
      blocks.push({
        "type": "code",
        "lang": "",
        "text": code.join("\n") + "\n"
      })
      continue
    }
    if ((m = RE_ATX.exec(line))) {
      blocks.push({
        "type": "heading",
        "level": m[1].length,
        "html": inline((m[2] || "").trim())
      })
      i++
      continue
    }
    if (RE_HR.test(line)) {
      blocks.push({
        "type": "divider"
      })
      i++
      continue
    }
    if (RE_QUOTE.test(line)) {
      var q = []
      var lazy = false
      while (i < lines.length) {
        var ql = lines[i]
        if (RE_QUOTE.test(ql)) {
          var inner = ql.replace(RE_QUOTE, "")
          q.push(inner)
          lazy = !blank(inner) && !RE_FENCE.test(inner)
          i++
        } else if (lazy && !blank(ql) && !interrupts(ql)) {
          q.push(ql)
          i++
        } else
          break
      }
      blocks.push({
        "type": "quote",
        "blocks": parseLines(q)
      })
      continue
    }
    var info = itemInfo(line)
    if (info) {
      var list = {
        "type": "list",
        "ordered": info.ordered,
        "start": info.start,
        "items": []
      }
      while (i < lines.length) {
        var it = itemInfo(lines[i])
        if (!it || it.ordered !== list.ordered || it.bullet !== (list.items.length ? list.bullet : it.bullet))
          break
        list.bullet = it.bullet
        var item = [it.first]
        var lastBlank = false
        var prevText = !blank(it.first)
        i++
        while (i < lines.length) {
          var il = lines[i]
          if (blank(il)) {
            item.push("")
            lastBlank = true
            i++
            continue
          }
          var ind = /^ */.exec(il)[0].length
          if (ind >= it.content) {
            item.push(stripIndent(il, it.content))
            lastBlank = false
            prevText = true
            i++
            continue
          }
          // Lazy continuation of the item's paragraph.
          if (!lastBlank && prevText && !interrupts(il) && !itemInfo(il)) {
            item.push(il.trim())
            i++
            continue
          }
          break
        }
        while (item.length > 1 && blank(item[item.length - 1]))
          item.pop()
        list.items.push(listItem(item))
        // A blank line then something that is not the next item ends the list.
        if (i < lines.length && blank(lines[i - 1]) && !itemInfo(lines[i]))
          break
      }
      delete list.bullet
      blocks.push(list)
      continue
    }
    para = [line]
    i++
  }
  endPara()
  return blocks
}

function listItem(lines) {
  var checked = null
  var t = /^\[([ xX])\](?:[ \t]+|$)/.exec(lines[0])
  if (t) {
    checked = t[1] !== " "
    lines = [lines[0].slice(t[0].length)].concat(lines.slice(1))
  }
  var inner = parseLines(lines)
  var html = ""
  if (inner.length && inner[0].type === "paragraph")
    html = inner.shift().html
  return {
    "html": html,
    "checked": checked,
    "blocks": inner
  }
}

function parse(markdown) {
  var s = preprocess(markdown)
  var lines = s.split("\n")
  if (lines.length && lines[lines.length - 1] === "")
    lines.pop()
  return parseLines(lines)
}

// ---------------------------------------------------------------- drawing helpers

// The blocks to draw for a preview or a stream: katniss-paneld's when present, else parsed here.
function blocksOf(blocks, markdown) {
  if (blocks && blocks.length !== undefined)
    return blocks
  return parse(markdown || "")
}

// Inline H → Qt rich text. `st` carries token colours as strings and sizes in px:
// {text, accentText, accentSoft, codeBg, mono, codeSize, citeSize, lineHeight, caret, caretOn}.
function rich(html, st) {
  st = st || {}
  var h = String(html || "")
  h = h.replace(/<b>/g, "<span style=\"font-weight:600\">").replace(/<\/b>/g, "</span>")
  h = h.replace(/<code>/g, "<span style=\"font-family:'" + (st.mono || "monospace") + "'; font-size:" + (st.codeSize || 12) + "px; background-color:" + (st.codeBg || "#333") + "\">").replace(/<\/code>/g, "</span>")
  h = h.replace(/<cite>(\d+)<\/cite>/g, function (m, n) {
    return "<a href=\"cite:" + n + "\" style=\"color:" + (st.accentText || "#88f") + "; text-decoration:none\"><span style=\"background-color:" + (st.accentSoft || "#224") + "; font-size:" + (st.citeSize || 10) + "px; font-weight:600\">&nbsp;" + n + "&nbsp;</span></a>"
  })
  h = h.replace(/<a href="([^"]*)">/g, function (m, url) {
    return "<a href=\"" + url + "\" style=\"color:" + (st.accentText || "#88f") + "; text-decoration:none\">"
  })
  h = h.replace(/<\/a>/g, "</a>")
  if (st.caret)
    h += "<span style=\"color:" + (st.caretOn ? (st.caretColor || st.accentText || "#88f") : "transparent") + "\">▍</span>"
  return "<div style=\"line-height:" + (st.lineHeight || 20) + "px\">" + h + "</div>"
}

// A code block as Qt rich text: one block per line so the fixed line height holds; whitespace kept.
function richCode(text, st) {
  st = st || {}
  var t = String(text || "").replace(/\n$/, "")
  var lines = t.split("\n")
  var out = ""
  for (var i = 0; i < lines.length; i++)
    out += "<p style=\"margin:0; white-space:pre; line-height:" + (st.lineHeight || 18) + "px\">" + (escapeHtml(lines[i]) || "&nbsp;") + "</p>"
  return out
}

// Inline H → the plain text a reader copies (citations as [n]).
function plain(html) {
  var h = String(html || "")
  h = h.replace(/<cite>(\d+)<\/cite>/g, "[$1]").replace(/<br>/g, "\n").replace(/<[^>]+>/g, "")
  return unescapeHtml(h)
}

// ---- Phase 17.G: the reading zone. ----

// The links and citations of an inline H in reading order: [{href, label}] (a citation is href "cite:N", label N).
function linksOf(html) {
  var out = []
  var re = /<a href="([^"]*)">([\s\S]*?)<\/a>|<cite>(\d+)<\/cite>/g
  var m
  while ((m = re.exec(String(html || ""))) !== null) {
    if (m[3] !== undefined)
      out.push({
        href: "cite:" + m[3],
        label: m[3]
      })
    else
      out.push({
        href: unescapeHtml(m[1]),
        label: plain(m[2])
      })
  }
  return out
}

// Blocks as the plain text a reader copies (Ctrl A, Ctrl C in the reading zone): text as text, code fenced and tables
// as Markdown, sources, transcripts, diffs and mails spelled out. Blocks are separated by a blank line.
function blocksText(blocks, indent) {
  var pad = indent || ""
  var out = []
  for (var i = 0; i < (blocks || []).length; i++) {
    var b = blocks[i] || {}
    var t = ""
    switch (b.type) {
    case "heading":
    case "paragraph":
      t = plain(b.html)
      break
    case "list":
      t = (b.items || []).map(function (it, k) {
        var mark = it.checked === true ? "- [x] " : (it.checked === false ? "- [ ] " : (b.ordered ? ((b.start || 1) + k) + ". " : "- "))
        var nested = (it.blocks || []).length ? "\n" + blocksText(it.blocks, pad + "  ") : ""
        return pad + mark + plain(it.html) + nested
      }).join("\n")
      out.push(t)
      continue
    case "code":
      t = "```" + (b.lang || "") + "\n" + String(b.text || "").replace(/\n$/, "") + "\n```"
      break
    case "quote":
      t = blocksText(b.blocks).split("\n").map(function (l) {
        return "> " + l
      }).join("\n")
      break
    case "table":
      var row = function (cells) {
        return "| " + (cells || []).map(plain).join(" | ") + " |"
      }
      t = [row(b.header), "|" + (b.header || []).map(function () {
          return " --- |"
        }).join("")].concat((b.rows || []).map(row)).join("\n")
      break
    case "divider":
      t = "---"
      break
    case "callout":
      t = (b.title ? plain(b.title) + ": " : "") + plain(b.html)
      break
    case "sources":
      t = (b.items || []).map(function (s) {
        return "[" + s.n + "] " + s.title + (s.meta ? " · " + s.meta : "")
      }).join("\n")
      break
    case "transcript":
      t = (b.segments || []).map(function (g) {
        return (g.t ? g.t + " " : "") + (g.speaker ? g.speaker + ": " : "") + plain(g.html)
      }).join("\n")
      break
    case "diff":
      t = (b.rows || []).map(function (r) {
        return r.label + ": " + (r.old !== undefined ? r.old + " → " : "") + r["new"]
      }).join("\n")
      break
    case "mail":
      t = ["From: " + (b.from || ""), "To: " + (b.to || []).join(", ")].concat((b.cc || []).length ? ["Cc: " + b.cc.join(", ")] : []).concat(["Subject: " + (b.subject || "")]).concat(b.date ? ["Date: " + b.date] : []).join("\n") + "\n\n" + blocksText(b.blocks)
      break
    case "turn":
      t = b.question || ""
      break
    case "properties":
      t = (b.items || []).map(function (p) {
        return p.label + ": " + p.value + (p.note ? " (" + p.note + ")" : "")
      }).join("\n")
      break
    case "timeline":
      t = (b.items || []).map(function (it) {
        return (it.time ? it.time + "  " : "") + plain(it.html) + (it.meta ? " · " + it.meta : "")
      }).concat(b.more > 0 ? [b.more + " more"] : []).join("\n")
      break
    case "metrics":
      t = (b.items || []).map(function (m) {
        return m.label + ": " + m.value + (m.hint ? " (" + m.hint + ")" : "")
      }).join("\n")
      break
    case "image":
      if (!b.alt)
        continue
      t = "[" + b.alt + "]"
      break
    default:
      continue
    }
    out.push(pad.length ? t.split("\n").map(function (l) {
      return pad + l
    }).join("\n") : t)
  }
  return out.join(pad.length ? "\n" : "\n\n")
}

// Text Qt hands back from a selection, as a reader copies it: its paragraph and line separators as new lines, a
// citation chip (" N " in no-break spaces) as [N], other no-break spaces as spaces. In code, an empty line (drawn as one
// no-break space) is empty again and nothing else changes.
function selectedPlain(t, code) {
  var s = String(t || "").replace(/[\u2029\u2028]/g, "\n")
  if (code)
    return s.split("\n").map(function (l) {
      return l === "\u00a0" ? "" : l
    }).join("\n")
  return s.replace(/\u00a0(\d+)\u00a0/g, "[$1]").replace(/\u00a0/g, " ")
}

// A selection across blocks as plain text (ProseSelection): `pieces` in reading order, each
// {text, code, prefix, block, row}: pieces of one block a line apart (cells of one table row a tab apart), blocks a
// blank line apart; `prefix` (a list marker, a transcript line's time and speaker) goes before the text.
function joinSelection(pieces) {
  var out = ""
  var prev = null
  for (var i = 0; i < (pieces || []).length; i++) {
    var p = pieces[i]
    var t = selectedPlain(p.text, p.code)
    if (prev !== null)
      out += p.block !== prev.block ? "\n\n" : (p.row >= 0 && p.row === prev.row ? "\t" : "\n")
    out += (p.prefix || "") + t
    prev = p
  }
  return out
}

// Where each link and citation of an inline H sits in the text Qt draws from `rich(html)`: [{href, start, end}] in
// characters (a citation's chip `&nbsp;N&nbsp;` counts three or more). Tags take no room, an entity or `<br>` one
// character, and runs of white space one, as in HTML. For the reading zone's focus ring on a link.
function linkSpans(html) {
  var h = String(html || "")
  var out = []
  var pos = 0
  var space = true
  var open = null
  var i = 0
  while (i < h.length) {
    var c = h.charAt(i)
    if (c === "<") {
      var end = h.indexOf(">", i)
      if (end < 0)
        end = h.length - 1
      var tag = h.slice(i, end + 1)
      var a = /^<a href="([^"]*)">$/.exec(tag)
      if (a)
        open = {
          href: unescapeHtml(a[1]),
          start: pos
        }
      else if (tag === "</a>" && open) {
        open.end = pos
        out.push(open)
        open = null
      } else if (tag === "<br>") {
        pos += 1
        space = true
      } else if (tag === "<cite>") {
        var close = h.indexOf("</cite>", end)
        var n = h.slice(end + 1, close < 0 ? h.length : close)
        out.push({
          href: "cite:" + n,
          start: pos,
          end: pos + n.length + 2
        })
        pos += n.length + 2
        space = false
        i = close < 0 ? h.length : close + 7
        continue
      }
      i = end + 1
      continue
    }
    if (c === "&") {
      var semi = h.indexOf(";", i)
      if (semi > i && semi - i <= 10) {
        pos += 1
        space = false
        i = semi + 1
        continue
      }
    }
    if (c === " " || c === "\n" || c === "\t" || c === "\r") {
      if (!space)
        pos += 1
      space = true
      i++
      continue
    }
    pos += 1
    space = false
    i++
  }
  return out
}
