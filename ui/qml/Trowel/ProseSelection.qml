pragma ComponentBehavior: Bound
import QtQuick
import "ProseModel.js" as PM

// One selection across the blocks of a reading surface (design system → Content rendering, "the whole detail is one
// selectable document"; Phase 17.Q). Lay it over the Flickable (or the item) that holds `scope`, as a sibling on top,
// never inside the Flickable: its handlers take only passive grabs, so clicks still reach links, source rows, chips,
// the code copy button and a folded mail. A mouse drag selects from where it was pressed to where it is, across every
// selectable text of `scope` in reading order (ProseText, code blocks: `proseSelectable`); Shift+click extends the
// selection from the last click or drag start; a plain click clears it. Dragging past the top or bottom edge scrolls
// `scroller`. From the keyboard (the reading zone's Shift+arrows), `extendBy` moves the selection's free end a
// character (Shift+←/→) or a line (Shift+↑/↓) across blocks, starting at the top of what is on screen. `text()` is the selection as plain text in block order: code verbatim, table cells tab-separated, a list
// item's or a transcript line's prefix kept when its start is selected, blocks a blank line apart.
//
// The texts it selects must not select by mouse themselves (Prose `selectByMouse: false`), or they would keep the drag.
Item {
  id: sel
  // The item whose selectable texts are walked (a Prose, or the column holding the title, Prose and sources).
  property Item scope: null
  // Scrolled while a drag holds past an edge; may be null.
  property Flickable scroller: null
  // The selection's fixed end: {item, pos}, set by a press that starts a drag or a plain click.
  property var anchor: null
  // The selection's moving end ({item, pos}): where a drag, a Shift+click or a Shift+arrow left it.
  property var focusEnd: null
  readonly property bool dragging: drag.active
  // A drag or a Shift+click began a selection (the reading zone takes the keys then); a plain click cleared it.
  signal started
  signal cleared

  // The selectable texts in reading order (only the visible ones).
  function selectables() {
    var out = []
    function walk(it) {
      if (!it || !it.visible)
        return
      if (it.proseSelectable === true) {
        out.push(it)
        return
      }
      var kids = it.children
      for (var i = 0; i < kids.length; i++)
        walk(kids[i])
    }
    walk(sel.scope)
    return out
  }

  // The text and character position nearest a point of `scope` (its coordinates): the text under it, else on its
  // line the nearest one sideways, else the nearest one above or below. null when there is no text.
  function hit(pt) {
    var list = sel.selectables()
    if (!list.length)
      return null
    var best = null, bestDx = 1e9, bestDy = 1e9
    for (var i = 0; i < list.length; i++) {
      var it = list[i]
      var r = it.mapToItem(sel.scope, 0, 0)
      var dy = pt.y < r.y ? r.y - pt.y : (pt.y > r.y + it.height ? pt.y - (r.y + it.height) : 0)
      var dx = pt.x < r.x ? r.x - pt.x : (pt.x > r.x + it.width ? pt.x - (r.x + it.width) : 0)
      if (dy < bestDy - 0.5 || (Math.abs(dy - bestDy) <= 0.5 && dx < bestDx)) {
        best = it
        bestDy = dy
        bestDx = dx
      }
    }
    var o = best.mapToItem(sel.scope, 0, 0)
    var lx = Math.max(0, Math.min(best.width, pt.x - o.x))
    var pos
    if (pt.y < o.y)
      pos = 0
    else if (pt.y > o.y + best.height)
      pos = best.length
    else
      pos = best.positionAt(lx, Math.max(0, Math.min(best.height - 1, pt.y - o.y)))
    return {
      "item": best,
      "pos": pos
    }
  }

  // Selects from `a` to `b` ({item, pos}, either order) and clears every other text.
  function selectRange(a, b) {
    var list = sel.selectables()
    var ai = list.indexOf(a.item), bi = list.indexOf(b.item)
    if (ai < 0 || bi < 0)
      return
    var lo = {
      "i": ai,
      "pos": a.pos
    }, hi = {
      "i": bi,
      "pos": b.pos
    }
    if (bi < ai || (bi === ai && b.pos < a.pos)) {
      lo = {
        "i": bi,
        "pos": b.pos
      }
      hi = {
        "i": ai,
        "pos": a.pos
      }
    }
    for (var k = 0; k < list.length; k++) {
      var t = list[k]
      if (k < lo.i || k > hi.i)
        t.deselect()
      else if (lo.i === hi.i)
        t.select(lo.pos, hi.pos)
      else if (k === lo.i)
        t.select(lo.pos, t.length)
      else if (k === hi.i)
        t.select(0, hi.pos)
      else
        t.selectAll()
    }
  }

  function clear() {
    var list = sel.selectables()
    for (var k = 0; k < list.length; k++)
      list[k].deselect()
  }
  function selectAllText() {
    var list = sel.selectables()
    for (var k = 0; k < list.length; k++)
      list[k].selectAll()
  }
  function any() {
    var list = sel.selectables()
    for (var k = 0; k < list.length; k++)
      if (list[k].selectedText.length)
        return true
    return false
  }

  // The selection as plain text (see the header).
  function text() {
    var list = sel.selectables()
    var cells = []
    var pieces = []
    for (var k = 0; k < list.length; k++) {
      var t = list[k]
      if (!t.selectedText.length)
        continue
      // The block a text belongs to: its outermost Prose cell (a list's items, a table's cells, a transcript's lines
      // share one).
      var top = null
      for (var p = t.parent; p && p !== sel.scope; p = p.parent)
        if (p.proseCell === true)
          top = p
      var b = top ? cells.indexOf(top) : -1
      if (top && b < 0) {
        cells.push(top)
        b = cells.length - 1
      }
      pieces.push({
        "text": t.selectedText,
        "code": t.copyKind === "code",
        "prefix": t.selectionStart === 0 ? (t.copyPrefix || "") : "",
        "block": top ? b : -1 - k,
        "row": t.cellRow !== undefined ? t.cellRow : -1
      })
    }
    return PM.joinSelection(pieces)
  }

  function pointIn(p) {
    return sel.mapToItem(sel.scope, p.x, p.y)
  }
  function extendTo(p) {
    var h = sel.hit(sel.pointIn(p))
    if (h && sel.anchor) {
      sel.focusEnd = h
      sel.selectRange(sel.anchor, h)
    }
  }

  // Shift+arrows (design system → Content rendering: "drag or Shift arrows select across blocks"): moves the free end
  // by a character (`unit` "char") or a line ("line"), `dir` -1 / +1, and selects from the anchor to it. With no
  // selection it starts where the reading is: the first line on screen. True when there is text to select.
  function extendBy(dir, unit) {
    var list = sel.selectables()
    if (!list.length)
      return false
    var fresh = !sel.focusEnd || list.indexOf(sel.focusEnd.item) < 0 || !sel.anchor || list.indexOf(sel.anchor.item) < 0 || !sel.any()
    if (fresh) {
      var top = sel.scroller ? sel.scroller.contentY : 0
      var start = {
        "item": list[0],
        "pos": 0
      }
      for (var i = 0; i < list.length; i++) {
        var o = list[i].mapToItem(sel.scope, 0, 0)
        var oy = o.y + (sel.scroller ? sel.scope.y : 0)
        if (oy + list[i].height > top) {
          start = {
            "item": list[i],
            "pos": oy >= top ? 0 : list[i].positionAt(0, top - oy + 1)
          }
          break
        }
      }
      sel.anchor = start
      sel.focusEnd = start
    }
    var f = sel.focusEnd
    var at = list.indexOf(f.item)
    var it = f.item, pos = f.pos
    if (unit === "char") {
      pos += dir
      if (pos < 0) {
        if (at > 0) {
          it = list[at - 1]
          pos = it.length
        } else
          pos = 0
      } else if (pos > it.length) {
        if (at < list.length - 1) {
          it = list[at + 1]
          pos = 0
        } else
          pos = it.length
      }
    } else {
      var r = it.positionToRectangle(pos)
      var y = dir > 0 ? r.y + r.height * 1.5 : r.y - r.height * 0.5
      if (y >= 0 && y < it.height)
        pos = it.positionAt(r.x, y)
      else if (dir > 0 && at < list.length - 1) {
        it = list[at + 1]
        pos = it.positionAt(Math.min(r.x, it.width - 1), 1)
      } else if (dir < 0 && at > 0) {
        it = list[at - 1]
        pos = it.positionAt(Math.min(r.x, it.width - 1), Math.max(0, it.height - 2))
      } else
        pos = dir > 0 ? it.length : 0
    }
    sel.focusEnd = {
      "item": it,
      "pos": pos
    }
    sel.selectRange(sel.anchor, sel.focusEnd)
    sel.started()
    // Keep the moving end on screen.
    if (sel.scroller) {
      var fr = it.positionToRectangle(pos)
      var fy = it.mapToItem(sel.scope, fr.x, fr.y).y + sel.scope.y
      var f2 = sel.scroller
      var max = Math.max(0, f2.contentHeight - f2.height)
      if (fy < f2.contentY + Tokens.px(8))
        f2.contentY = Math.max(0, fy - Tokens.px(24))
      else if (fy + fr.height > f2.contentY + f2.height - Tokens.px(8))
        f2.contentY = Math.min(max, fy + fr.height - f2.height + Tokens.px(24))
    }
    return true
  }

  DragHandler {
    id: drag
    target: null
    acceptedButtons: Qt.LeftButton
    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
    // Nothing under it (a text's own selection, the Flickable) may take the drag back.
    grabPermissions: PointerHandler.CanTakeOverFromAnything
    onActiveChanged: {
      if (drag.active) {
        sel.anchor = sel.hit(sel.pointIn(drag.centroid.pressPosition))
        sel.started()
        sel.extendTo(drag.centroid.position)
      } else {
        edge.stop()
      }
    }
    onCentroidChanged: if (drag.active) {
      sel.extendTo(drag.centroid.position)
      edge.dir = drag.centroid.position.y < Tokens.px(12) ? -1 : (drag.centroid.position.y > sel.height - Tokens.px(12) ? 1 : 0)
      if (edge.dir !== 0 && sel.scroller)
        edge.start()
      else
        edge.stop()
    }
  }

  // Past an edge while dragging: scroll and keep extending.
  Timer {
    id: edge
    property int dir: 0
    interval: 30
    repeat: true
    onTriggered: {
      var f = sel.scroller
      if (!f || !drag.active || edge.dir === 0) {
        edge.stop()
        return
      }
      var max = Math.max(0, f.contentHeight - f.height)
      f.contentY = Math.max(0, Math.min(max, f.contentY + edge.dir * Tokens.px(18)))
      sel.extendTo(drag.centroid.position)
    }
  }

  // Shift+click extends from the anchor (from the start of the first text when there is none).
  TapHandler {
    acceptedButtons: Qt.LeftButton
    acceptedModifiers: Qt.ShiftModifier
    grabPermissions: PointerHandler.ApprovesTakeOverByAnything
    onTapped: function (point) {
      var list = sel.selectables()
      if (!list.length)
        return
      if (!sel.anchor || list.indexOf(sel.anchor.item) < 0)
        sel.anchor = {
          "item": list[0],
          "pos": 0
        }
      sel.started()
      sel.extendTo(point.position)
    }
  }
  // A plain click puts the anchor there and clears the selection.
  TapHandler {
    acceptedButtons: Qt.LeftButton
    acceptedModifiers: Qt.NoModifier
    grabPermissions: PointerHandler.ApprovesTakeOverByAnything
    onTapped: function (point) {
      sel.anchor = sel.hit(sel.pointIn(point.position))
      sel.focusEnd = sel.anchor
      sel.clear()
      sel.cleared()
    }
  }
}
