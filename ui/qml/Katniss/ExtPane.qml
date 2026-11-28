pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "ProseModel.js" as PM
import "ExtModel.js" as ExtModel

// An extension row's right pane (EXTENSIONS.md): asks the extension for the row's preview when the
// selection settles (60 ms), then draws what comes back: markdown, a streamed text answer, a form
// or an image. Until then it shows the row itself.
//
// Phase 17.G (protocol v5): the same surface is a `detail` view's whole body (`detail: true`): the detail card at full
// width, content ≤ 680 px with 20 × 28 padding, fed by `ext_view_detail` (`showDetail`). A text preview is an answer
// drawn from typed parts (component AskAnswer): the `question`, the thinking line, the Markdown, the Sources block and
// the follow-up chips. The reading zone (design system → Keyboard): `read()` gives the card the keys and a 2 px focus
// ring; ↑↓ scroll 3 lines, Space / PgUp / PgDn a page, Home / End, Tab / Shift+Tab walk links, citations, sources and
// chips, ↵ opens the focused one, Ctrl+A selects everything and Ctrl+C copies the selection (or everything) as plain
// text; Esc, ← or a typed character give the keys back to the field.
//
// Phase 17.Q: a mouse drag (or Shift+click) selects across blocks (ProseSelection over the card); Ctrl+C copies that
// selection in block order. When a transcript has query hits, ↑↓ in the reading zone move between them (the card
// scrolls the hit a third down and rings it) and a chip at the card's bottom right says "2 of 5".
FocusScope {
  id: root
  required property var client
  // The row on screen: {extId, itemId, title, subtitle}, or null.
  property var row: null
  property int session: 0
  // A detail view: the extension it belongs to (there is no row) and the full-width card.
  property string ext: ""
  property bool detail: false
  property var preview: null
  // A text preview's stream (ExtModel.newStream / applyText): text, katniss-paneld's blocks, status, sources, suggestions…
  property var stream: ExtModel.newStream({})
  readonly property string streamText: root.stream.text
  readonly property var streamBlocks: root.stream.blocks
  readonly property bool streaming: root.kind === "text" && root.stream.streaming
  readonly property string streamError: root.kind === "text" ? root.stream.error : ""
  // Keys the reading zone doesn't take (Ctrl+K, an action's Ctrl+digit): the view's handler, returning true if used.
  property var keyFallback: null
  // A form field's leftover keys that mean the same everywhere (Ctrl W, Ctrl K): KeyRouter.zoneKey.
  property var formKeyFallback: null
  signal escaped
  // A character typed in the reading zone: it goes to the query.
  signal typed(string text)

  readonly property string kind: root.preview ? root.preview.type : ""
  readonly property alias form: extForm
  // Phase 17.B: an action that opens a form (`opens: "form"`) was just run: the skeleton takes the form's shape.
  property bool expectForm: false
  property string shownKey: ""
  readonly property string extId: root.row ? root.row.extId : root.ext
  readonly property string itemId: root.row ? String(root.row.itemId) : ""

  // The same row pushed again (the extension refreshed its list) keeps what is on screen and asks again: the pane
  // never blanks (design system → Principles, "Never jump"). A different row starts empty and shows the skeleton.
  onRowChanged: {
    if (root.detail)
      return
    var key = root.row ? root.row.extId + "\u0001" + root.row.itemId : ""
    if (key !== root.shownKey) {
      root.preview = null
      root.stream = ExtModel.newStream({})
      root.expectForm = false
      root.stopAt = -1
      root.resetHits()
      flick.contentY = 0
      flick.follow = true
    }
    root.shownKey = key
    askTimer.restart()
  }
  function waitForForm() {
    root.expectForm = true
    if (root.kind !== "form")
      root.preview = null
  }

  function focusForm() {
    if (root.kind === "form") {
      extForm.focusFirst()
      return true
    }
    return false
  }

  // Nothing on screen (a view opens, or another is pushed).
  function clear() {
    root.preview = null
    root.stream = ExtModel.newStream({})
    root.expectForm = false
    root.shownKey = ""
    root.stopAt = -1
    root.resetHits()
    flick.contentY = 0
    flick.follow = true
  }

  // Shows a preview: from `ext_preview`, or a detail view's `ext_view_detail`. The same stream sent again keeps what it
  // streamed; the same kind keeps the scroll, unless a query hit is to be shown.
  function take(p) {
    var old = root.preview
    var sameStream = old && p && p.type === "text" && old.type === "text" && old.stream_id === p.stream_id
    root.preview = p
    root.expectForm = false
    if (p && p.type === "text" && !sameStream) {
      root.stream = ExtModel.newStream(p)
      flick.follow = true
    }
    if (!old || !p || old.type !== p.type) {
      flick.contentY = 0
      root.stopAt = -1
    }
    hitTimer.restart()
  }

  function showDetail(p) {
    root.take(p)
  }

  // What the push trail keeps of this pane, and puts back.
  function snapshot() {
    return {
      "preview": root.preview,
      "stream": root.stream,
      "contentY": flick.contentY,
      "shownKey": root.shownKey
    }
  }
  function restore(s) {
    root.preview = s ? s.preview : null
    root.stream = s && s.stream ? s.stream : ExtModel.newStream({})
    root.shownKey = s ? s.shownKey || "" : ""
    root.expectForm = false
    root.stopAt = -1
    flick.follow = false
    Qt.callLater(function () {
      flick.contentY = s ? s.contentY || 0 : 0
    })
  }

  // ---- Actions the pane sends: a source, a follow-up suggestion. ----
  function act(actionId) {
    root.client.extRun(root.extId, root.itemId, actionId, root.session, null)
  }
  // Every source on screen: the stream's and the `sources` blocks'.
  readonly property var sources: ExtModel.allSources(root.kind === "text" ? root.stream.sources : [], root.beforeBlocks.concat(root.proseBlocks))
  function openSource(n) {
    if (!ExtModel.sourceFor(root.sources, n))
      return false
    root.act("source:" + n)
    return true
  }
  function suggest(i) {
    root.act("suggest:" + i)
  }

  Timer {
    id: askTimer
    interval: 60
    onTriggered: {
      if (root.row && root.row.itemId !== undefined)
        root.client.extSelect(root.row.extId, root.row.itemId, root.session)
    }
  }

  Connections {
    target: root.client
    function onExtPreview(msg) {
      if (root.detail || !root.row || msg.ext !== root.row.extId)
        return
      root.take(msg.preview)
    }
    function onExtText(msg) {
      if (!root.preview || root.preview.type !== "text" || root.preview.stream_id !== msg.stream_id)
        return
      if (msg.ext && root.extId && msg.ext !== root.extId)
        return
      root.stream = ExtModel.applyText(root.stream, msg)
    }
  }

  // Until a preview arrives: a skeleton after 150 ms (component Loading), shaped like a form when one is coming.
  Skeleton {
    active: root.preview === null && (root.row !== null || (root.detail && root.ext.length > 0))
    visible: active
    form: root.expectForm
    x: root.cardLeft + root.padX
    y: root.cardTop + root.padY
    width: root.contentWidth
  }

  // Phase 17.D (design system → Content rendering): markdown and a streamed answer are drawn by Prose from blocks:
  // katniss-paneld's (`preview.blocks`, `ext_text.blocks`), else parsed here from the text, never by Qt's MarkdownText.
  // A markdown preview may open with a `title` and a `properties` grid (component Properties). The scroller
  // follows a stream unless the reader scrolled up.
  readonly property var proseBlocks: root.kind === "markdown" ? PM.blocksOf(root.preview.blocks, root.preview.markdown) : (root.kind === "text" ? PM.blocksOf(root.stream.blocks, root.stream.text) : [])
  readonly property var properties: root.kind === "markdown" && root.preview.properties ? root.preview.properties : []
  // A stream's `blocks_before` (earlier turns of a conversation), drawn above its question.
  readonly property var beforeBlocks: root.kind === "text" && root.preview.blocks_before && root.preview.blocks_before.length !== undefined ? root.preview.blocks_before : []
  readonly property bool hasFooter: root.kind === "markdown" && !!root.preview.footer
  readonly property string question: root.kind === "text" && root.preview.question ? String(root.preview.question) : ""
  readonly property var thinking: root.kind === "text" ? ExtModel.thinking(root.stream) : ({
      "phase": "none",
      "text": ""
    })
  // The action bar's status for an answer ("Answered in 4.2 s · 3 sources · sonnet").
  readonly property string answerStatus: root.kind === "text" ? ExtModel.answerStatus(root.stream) : ""
  // The detail card ViewBase draws under this pane (margins 6, left 4 beside a list): text is padded 16 × 20 inside
  // it, or 20 × 28 in a detail view whose content column is at most 680 px (`.tw-body.detail-only`).
  readonly property int cardTop: 6
  readonly property int cardLeft: root.detail ? 6 : 4
  readonly property int cardRight: 6
  readonly property int padX: Tokens.px(root.detail ? 28 : 20)
  readonly property int padY: Tokens.px(root.detail ? 20 : 16)
  readonly property real contentWidth: root.detail ? Math.min(flick.width, Tokens.px(680)) - 2 * root.padX : flick.width - 2 * root.padX
  // What the harness and the view read about the layout.
  readonly property real cardWidth: root.width - root.cardLeft - root.cardRight
  readonly property real scrollY: flick.contentY

  // ---- The reading zone. ----
  readonly property bool reading: reader.activeFocus
  readonly property bool readable: root.kind === "markdown" || root.kind === "text"
  property var stops: []
  property int stopAt: -1
  readonly property var stop: root.stopAt >= 0 && root.stopAt < root.stops.length ? root.stops[root.stopAt] : null
  property bool allSelected: false

  function read() {
    if (!root.readable)
      return false
    root.stopAt = -1
    root.allSelected = false
    reader.forceActiveFocus()
    return true
  }
  function leaveReading() {
    root.deselectAll()
    root.stopAt = -1
    root.escaped()
  }
  onReadingChanged: if (!root.reading) {
    root.stopAt = -1
  }

  function walk(item, fn) {
    if (!item || !item.visible)
      return
    fn(item)
    var kids = item.children
    for (var i = 0; i < kids.length; i++)
      root.walk(kids[i], fn)
  }

  // The Tab stops in reading order: each link and citation in the text, each source row, each suggestion chip.
  function collectStops() {
    var out = []
    root.walk(content, function (it) {
      if (it.proseText === true) {
        var spans = PM.linkSpans(it.html)
        for (var i = 0; i < spans.length; i++) {
          var s = spans[i]
          var end = Math.min(s.end, it.length)
          if (s.start >= end)
            continue
          var a = it.positionToRectangle(s.start)
          var b = it.positionToRectangle(end)
          var w = Math.abs(b.y - a.y) < 1 ? b.x - a.x : it.width - a.x
          var p = it.mapToItem(content, a.x, a.y)
          out.push({
            "kind": s.href.indexOf("cite:") === 0 ? "cite" : "link",
            "href": s.href,
            "x": p.x,
            "y": p.y,
            "w": Math.max(4, w),
            "h": a.height
          })
        }
      } else if (it.stopKind === "source" || it.stopKind === "suggest" || it.stopKind === "toggle") {
        var q = it.mapToItem(content, 0, 0)
        out.push({
          "kind": it.stopKind,
          "n": it.stopKind === "source" ? it.stopN : -1,
          "index": it.stopKind === "suggest" ? it.stopIndex : -1,
          "item": it,
          "x": q.x,
          "y": q.y,
          "w": it.width,
          "h": it.height
        })
      }
    })
    out.sort(function (l, r) {
      return Math.abs(l.y - r.y) > 4 ? l.y - r.y : l.x - r.x
    })
    return out
  }

  function nextStop(step) {
    root.stops = root.collectStops()
    var n = root.stops.length
    if (!n) {
      root.stopAt = -1
      return false
    }
    root.stopAt = root.stopAt < 0 ? (step > 0 ? 0 : n - 1) : (root.stopAt + step + n) % n
    var s = root.stops[root.stopAt]
    if (s.y < flick.contentY + Tokens.px(8))
      flick.contentY = Math.max(0, s.y - Tokens.px(24))
    else if (s.y + s.h > flick.contentY + flick.height - Tokens.px(8))
      flick.contentY = Math.min(Math.max(0, flick.contentHeight - flick.height), s.y + s.h - flick.height + Tokens.px(24))
    return true
  }

  function activateStop() {
    var s = root.stop
    if (!s)
      return false
    if (s.kind === "source")
      root.openSource(s.n)
    else if (s.kind === "suggest")
      root.suggest(s.index)
    else if (s.kind === "toggle")
      s.item.toggle()
    else
      prose.openLink(s.href)
    return true
  }

  function scrollBy(dy) {
    var max = Math.max(0, flick.contentHeight - flick.height)
    flick.contentY = Math.max(0, Math.min(max, flick.contentY + dy))
    flick.follow = flick.contentY >= max - 1
    return true
  }
  function page(dir) {
    return root.scrollBy(dir * Math.max(Tokens.px(60), flick.height - Tokens.px(40)))
  }

  // Every selectable text on the card in reading order (the texts and code blocks of the Prose).
  function texts() {
    return selection.selectables()
  }
  function selectEverything() {
    var t = root.texts()
    for (var i = 0; i < t.length; i++)
      t[i].selectAll()
    root.allSelected = true
  }
  function deselectAll() {
    var t = root.texts()
    for (var i = 0; i < t.length; i++)
      t[i].deselect()
    root.allSelected = false
  }

  // Everything on the card as plain text: the title, subtitle and properties, the question, the blocks (code fenced
  // and tables as Markdown), the sources.
  function plainText() {
    var parts = []
    if (root.kind === "markdown") {
      if (root.preview.title)
        parts.push(String(root.preview.title))
      if (root.preview.subtitle)
        parts.push(String(root.preview.subtitle))
      if (root.properties.length)
        parts.push(root.properties.map(function (p) {
          return p.label + ": " + p.value + (p.note ? " (" + p.note + ")" : "")
        }).join("\n"))
    }
    if (root.beforeBlocks.length)
      parts.push(PM.blocksText(root.beforeBlocks))
    if (root.question.length)
      parts.push(root.question)
    var body = PM.blocksText(root.proseBlocks)
    if (body.length)
      parts.push(body)
    if (root.kind === "text" && root.stream.sources.length)
      parts.push(PM.blocksText([{
          "type": "sources",
          "items": root.stream.sources
        }]))
    return parts.join("\n\n")
  }
  // The selection across blocks as plain text ("" when nothing is selected).
  function selectedText() {
    return selection.text()
  }
  // What Ctrl+C copies: the selection (across blocks, in block order), else everything.
  function copyText() {
    if (!root.allSelected) {
      var t = selection.text()
      if (t.length)
        return t
    }
    return root.plainText()
  }
  property string lastCopied: ""
  // Copies a plain string (a row's title from Ctrl+C in the list).
  function copyPlain(t) {
    clipboard.text = t
    clipboard.selectAll()
    clipboard.copy()
    clipboard.deselect()
    root.lastCopied = t
    return true
  }
  function copy() {
    var t = root.copyText()
    clipboard.text = t
    clipboard.selectAll()
    clipboard.copy()
    clipboard.deselect()
    root.lastCopied = t
    return true
  }

  // The reading zone's keys (also what the harness sends). True when used.
  function readerKey(event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    var shift = event.modifiers & Qt.ShiftModifier
    var k = event.key
    if (k === Qt.Key_Escape || (k === Qt.Key_Left && !ctrl && !shift)) {
      root.leaveReading()
      return true
    }
    // Shift+arrows select across blocks (design system → Content rendering): ↑↓ a line, ←→ a character.
    if (shift && !ctrl && (k === Qt.Key_Up || k === Qt.Key_Down || k === Qt.Key_Left || k === Qt.Key_Right)) {
      root.allSelected = false
      selection.extendBy(k === Qt.Key_Up || k === Qt.Key_Left ? -1 : 1, k === Qt.Key_Up || k === Qt.Key_Down ? "line" : "char")
      return true
    }
    // A transcript with query hits: ↑↓ move between them (no wrap); otherwise they scroll 3 lines.
    if ((k === Qt.Key_Up || k === Qt.Key_Down) && !ctrl && !shift && root.hitCount > 0)
      return root.showHit(root.hitAt + (k === Qt.Key_Up ? -1 : 1)) || true
    if (k === Qt.Key_Up)
      return root.scrollBy(-3 * Type.body.lineHeight)
    if (k === Qt.Key_Down)
      return root.scrollBy(3 * Type.body.lineHeight)
    if (k === Qt.Key_PageUp || (k === Qt.Key_Space && shift))
      return root.page(-1)
    if (k === Qt.Key_PageDown || k === Qt.Key_Space)
      return root.page(1)
    if (k === Qt.Key_Home)
      return root.scrollBy(-flick.contentHeight)
    if (k === Qt.Key_End)
      return root.scrollBy(flick.contentHeight)
    if (k === Qt.Key_Tab && !ctrl)
      return root.nextStop(1) || true
    if (k === Qt.Key_Backtab)
      return root.nextStop(-1) || true
    if ((k === Qt.Key_Return || k === Qt.Key_Enter) && !ctrl && !shift)
      return root.activateStop() || true
    if (ctrl && k === Qt.Key_A) {
      root.selectEverything()
      return true
    }
    if (ctrl && k === Qt.Key_C)
      return root.copy()
    if (ctrl && k >= Qt.Key_1 && k <= Qt.Key_9 && root.openSource(k - Qt.Key_0))
      return true
    if (root.keyFallback && root.keyFallback(event))
      return true
    // A character goes to the query (and the keys with it).
    if (!ctrl && event.text && event.text.length === 1 && event.text >= " " && event.text !== "\u007f") {
      root.deselectAll()
      root.typed(event.text)
      return true
    }
    return false
  }

  // ---- A transcript's query hits (segments with `hit`): which one the card is on, of how many. ----
  property int hitAt: -1
  property int hitCount: 0
  function hitItems() {
    var out = []
    root.walk(content, function (it) {
      if (it.isHit !== undefined) {
        if (it.isHit === true)
          out.push(it)
        else
          it.hitCurrent = false
      }
    })
    out.sort(function (a, b) {
      return a.mapToItem(content, 0, 0).y - b.mapToItem(content, 0, 0).y
    })
    return out
  }
  function resetHits() {
    root.hitAt = -1
    root.hitCount = 0
  }
  // Goes to hit `i` (clamped): scrolls it a third down the card and rings it. False when there are none.
  function showHit(i) {
    var hits = root.hitItems()
    root.hitCount = hits.length
    if (!hits.length) {
      root.hitAt = -1
      return false
    }
    root.hitAt = Math.max(0, Math.min(hits.length - 1, i))
    for (var k = 0; k < hits.length; k++)
      hits[k].hitCurrent = k === root.hitAt
    var y = hits[root.hitAt].mapToItem(content, 0, 0).y + content.y
    flick.contentY = Math.max(0, Math.min(Math.max(0, flick.contentHeight - flick.height), y - flick.height / 3))
    flick.follow = false
    return true
  }

  // Scrolls a query's first hit (a transcript segment with `hit`) into view, a third down the card.
  Timer {
    id: hitTimer
    interval: 30
    onTriggered: root.showHit(0)
  }

  TextEdit {
    id: clipboard
    visible: false
    textFormat: TextEdit.PlainText
  }

  FocusScope {
    id: reader
    anchors.fill: parent
    anchors.topMargin: root.cardTop
    anchors.leftMargin: root.cardLeft
    anchors.rightMargin: root.cardRight
    anchors.bottomMargin: root.cardTop + (root.hasFooter ? Tokens.px(33) : 0)
    visible: root.readable
    Keys.onPressed: function (event) {
      if (root.readerKey(event))
        event.accepted = true
    }

    Flickable {
      id: flick
      anchors.fill: parent
      contentWidth: width
      contentHeight: content.implicitHeight + 2 * root.padY
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      property bool follow: true
      onMovingChanged: if (moving)
        follow = atYEnd
      onContentHeightChanged: if (follow && root.kind === "text")
        contentY = Math.max(0, contentHeight - height)
      ScrollBar.vertical: ScrollBar {
        id: vbar
        policy: ScrollBar.AsNeeded
        visible: vbar.size < 1
        implicitWidth: Tokens.px(8)
        padding: 2
        contentItem: Rectangle {
          implicitWidth: Tokens.px(4)
          radius: width / 2
          color: Tokens.borderStrong
          opacity: vbar.active || vbar.hovered ? 1 : 0.45
        }
        background: Item {}
      }

      Column {
        id: content
        x: root.padX
        y: root.padY
        width: root.contentWidth
        spacing: Tokens.px(root.detail ? 14 : 12)

        // The title, then (component Properties, `.tw-dsub`) an optional line 4 px under it: the subtitle in 12 px
        // text-secondary and the `tags` as accessories, 6 px apart, wrapping.
        Column {
          // From the data, not the children's `visible` (a hidden parent hides them, and would stay hidden).
          visible: root.kind === "markdown" && (!!root.preview.title || !!root.preview.subtitle || (!!root.preview.tags && root.preview.tags.length > 0))
          width: parent.width
          spacing: Tokens.px(4)
          Text {
            id: titleText
            visible: root.kind === "markdown" && !!root.preview.title
            width: parent.width
            text: root.kind === "markdown" && root.preview.title ? root.preview.title : ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Tokens.text
            font.family: Type.titleLg.family
            font.pixelSize: Type.titleLg.size
            font.weight: Type.titleLg.weight
            font.letterSpacing: Type.titleLg.tracking * Type.titleLg.size
            font.features: Type.features
            lineHeightMode: Text.FixedHeight
            lineHeight: Type.titleLg.lineHeight
          }
          Flow {
            id: headSub
            readonly property string subtitle: root.kind === "markdown" && root.preview.subtitle ? String(root.preview.subtitle) : ""
            readonly property var tags: root.kind === "markdown" && root.preview.tags && root.preview.tags.length !== undefined ? root.preview.tags : []
            visible: subtitle.length > 0 || tags.length > 0
            width: parent.width
            spacing: Tokens.px(6)
            Repeater {
              model: headSub.tags
              delegate: AccessoryChip {
                required property var modelData
                text: modelData.text || ""
                tone: modelData.tone || ""
              }
            }
            Text {
              visible: headSub.subtitle.length > 0
              width: Math.min(implicitWidth, headSub.width)
              height: Math.max(implicitHeight, Tokens.px(20))
              verticalAlignment: Text.AlignVCenter
              text: headSub.subtitle
              textFormat: Text.PlainText
              wrapMode: Text.Wrap
              color: Tokens.textSecondary
              font.family: Type.caption.family
              font.pixelSize: Type.caption.size
              font.features: Type.features
            }
          }
        }

        PropertyRows {
          visible: root.properties.length > 0
          width: parent.width
          items: root.properties
        }

        Rectangle {
          visible: root.properties.length > 0 && root.proseBlocks.length > 0
          width: parent.width
          height: 1
          color: Tokens.border
        }

        Prose {
          visible: root.beforeBlocks.length > 0
          width: parent.width
          selectByMouse: false
          blocks: root.beforeBlocks
          onCiteActivated: n => root.openSource(n)
          onLinkOpened: link => {
            if (link.indexOf("source:") === 0)
              root.openSource(parseInt(link.slice(7), 10))
          }
        }

        // An answer's turn (`.tw-turn-q`): the question in heading 15/20, under a rule when earlier turns are above.
        Rectangle {
          visible: root.beforeBlocks.length > 0 && root.question.length > 0
          width: parent.width
          height: 1
          color: Tokens.border
        }
        Text {
          visible: root.question.length > 0
          width: parent.width
          text: root.question
          textFormat: Text.PlainText
          wrapMode: Text.Wrap
          color: Tokens.text
          Component.onCompleted: Type.apply(this, Type.heading)
        }

        ThinkingLine {
          phase: root.thinking.phase
          text: root.thinking.text
        }

        Prose {
          id: prose
          width: parent.width
          selectByMouse: false
          blocks: root.proseBlocks
          caret: root.kind === "text" && root.streaming && (root.stream.gotText || root.thinking.phase === "none")
          focusedSource: root.stop && root.stop.kind === "source" ? root.stop.n : -1
          onCiteActivated: n => root.openSource(n)
          onLinkOpened: link => {
            if (link.indexOf("source:") === 0)
              root.openSource(parseInt(link.slice(7), 10))
          }
        }

        // The answer's sources (stream part `sources`), under it.
        SourceList {
          visible: root.kind === "text" && root.stream.sources.length > 0
          width: parent.width
          items: root.kind === "text" ? root.stream.sources : []
          focusedN: root.stop && root.stop.kind === "source" ? root.stop.n : -1
          onActivated: n => root.openSource(n)
        }

        SuggestionChips {
          visible: root.kind === "text" && root.stream.suggestions.length > 0
          width: parent.width
          items: root.kind === "text" ? root.stream.suggestions : []
          focusedIndex: root.stop && root.stop.kind === "suggest" ? root.stop.index : -1
          onActivated: i => root.suggest(i)
        }

        // A stream that failed (component Callout, danger): the message and Retry.
        Rectangle {
          id: errorCallout
          visible: root.kind === "text" && root.streamError.length > 0
          width: parent.width
          height: errorRow.implicitHeight + Tokens.px(20)
          radius: Tokens.radiusSm
          color: Tokens.dangerSoft
          Row {
            id: errorRow
            x: Tokens.px(12)
            y: Tokens.px(10)
            width: parent.width - Tokens.px(24)
            spacing: Tokens.px(10)
            Icon {
              y: Tokens.px(2)
              name: "circle-x"
              color: Tokens.danger
            }
            Text {
              width: errorRow.width - Tokens.iconSize - retry.width - Tokens.px(20)
              text: root.streamError
              textFormat: Text.PlainText
              wrapMode: Text.Wrap
              color: Tokens.text
              font.family: Type.body.family
              font.pixelSize: Type.body.size
              font.features: Type.features
              lineHeightMode: Text.FixedHeight
              lineHeight: Type.body.lineHeight
            }
            Text {
              id: retry
              text: qsTr("Retry")
              color: Tokens.accentText
              font.family: Type.label.family
              font.pixelSize: Type.label.size
              font.weight: Font.DemiBold
              lineHeightMode: Text.FixedHeight
              lineHeight: Type.body.lineHeight
              HoverHandler {
                cursorShape: Qt.PointingHandCursor
              }
              TapHandler {
                onTapped: root.act("retry")
              }
            }
          }
        }
      }

      // The focused stop's ring (2 px focus), drawn over the text in the content's coordinates.
      Rectangle {
        visible: root.reading && root.stop !== null && (root.stop.kind === "link" || root.stop.kind === "cite")
        x: root.stop ? content.x + root.stop.x - 2 : 0
        y: root.stop ? content.y + root.stop.y - 1 : 0
        width: root.stop ? root.stop.w + 4 : 0
        height: root.stop ? root.stop.h + 2 : 0
        radius: Tokens.radiusXs
        color: "transparent"
        border.width: 2
        border.color: Tokens.focus
      }
      Rectangle {
        visible: root.reading && root.stop !== null && (root.stop.kind === "source" || root.stop.kind === "suggest" || root.stop.kind === "toggle")
        x: root.stop ? content.x + root.stop.x - 2 : 0
        y: root.stop ? content.y + root.stop.y - 2 : 0
        width: root.stop ? root.stop.w + 4 : 0
        height: root.stop ? root.stop.h + 4 : 0
        radius: Tokens.radiusMd + 2
        color: "transparent"
        border.width: 2
        border.color: Tokens.focus
      }
    }

    // One selection across the card's blocks: a drag or Shift+click (it also gives the card the keys).
    ProseSelection {
      id: selection
      anchors.fill: flick
      scope: content
      scroller: flick
      onStarted: {
        if (!root.reading)
          root.read()
        root.allSelected = false
      }
      onCleared: root.allSelected = false
    }

    // Which transcript hit the card is on ("2 of 5"), with the keys that move it while reading.
    Rectangle {
      id: hitChip
      visible: root.hitCount > 0 && root.readable
      anchors.right: parent.right
      anchors.bottom: parent.bottom
      anchors.rightMargin: Tokens.px(14)
      anchors.bottomMargin: Tokens.px(10)
      width: hitRow.implicitWidth + Tokens.px(16)
      height: Tokens.px(26)
      radius: Tokens.radiusSm
      // Opaque (the popover surface): it floats over the text it scrolls past.
      color: Tokens.raised
      border.width: 1
      border.color: Tokens.border
      z: 2
      Row {
        id: hitRow
        anchors.centerIn: parent
        spacing: Tokens.px(6)
        Text {
          anchors.verticalCenter: parent.verticalCenter
          text: qsTr("%1 of %2").arg(Math.max(1, root.hitAt + 1)).arg(root.hitCount)
          textFormat: Text.PlainText
          color: Tokens.textSecondary
          font.family: Type.caption.family
          font.pixelSize: Type.caption.size
          font.features: ({
              "tnum": 1
            })
        }
        Keycap {
          visible: root.reading
          anchors.verticalCenter: parent.verticalCenter
          label: "↑"
        }
        Keycap {
          visible: root.reading
          anchors.verticalCenter: parent.verticalCenter
          label: "↓"
        }
      }
    }

    // A click on the card reads it (design system → Keyboard, "clicking the detail card").
    TapHandler {
      acceptedButtons: Qt.LeftButton
      grabPermissions: PointerHandler.ApprovesTakeOverByAnything
      onTapped: if (!root.reading)
        root.read()
    }
  }

  // The reading zone's ring: 2 px focus around the card (`.tw-detail.reading`).
  Rectangle {
    visible: root.reading
    x: root.cardLeft
    y: root.cardTop
    width: root.width - root.cardLeft - root.cardRight
    height: root.height - 2 * root.cardTop
    radius: Tokens.radiusMd
    color: "transparent"
    border.width: 2
    border.color: Tokens.focus
    z: 3
  }

  // The footer line (Phase 14), under a rule, outside the scroller.
  Rectangle {
    visible: root.hasFooter
    x: root.cardLeft + root.padX
    width: parent.width - x - root.cardRight - root.padX
    anchors.bottom: parent.bottom
    anchors.bottomMargin: root.cardTop + Tokens.px(32)
    height: 1
    color: Tokens.border
  }
  Text {
    visible: root.hasFooter
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    anchors.leftMargin: root.cardLeft + root.padX
    anchors.rightMargin: root.cardRight + root.padX
    anchors.bottomMargin: root.cardTop + Tokens.px(9)
    elide: Text.ElideRight
    text: root.hasFooter ? root.preview.footer : ""
    textFormat: Text.PlainText
    color: Tokens.textSecondary
    font.family: Type.caption.family
    font.pixelSize: Type.caption.size
    font.features: Type.features
  }

  ExtForm {
    id: extForm
    visible: root.kind === "form"
    anchors.fill: parent
    anchors.leftMargin: root.detail ? root.cardLeft + root.padX - 20 : 0
    anchors.topMargin: root.detail ? root.cardTop + root.padY - 16 : 0
    form: root.kind === "form" ? root.preview : ({})
    onSubmit: function (actionId, values) {
      root.client.extRun(root.extId, root.itemId, actionId, root.session, values)
    }
    onEscaped: root.escaped()
    globalKey: root.formKeyFallback
  }

  // An image preview, fitted, with `radiusMd` corners.
  RoundedImage {
    visible: root.kind === "image"
    anchors.fill: parent
    anchors.topMargin: root.cardTop + root.padY
    anchors.bottomMargin: root.cardTop + root.padY
    anchors.leftMargin: root.cardLeft + root.padX
    anchors.rightMargin: root.cardRight + root.padX
    fit: true
    source: root.kind === "image" && root.preview.file ? "file://" + root.preview.file : ""
  }
}
