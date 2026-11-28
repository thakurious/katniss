pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "ProseModel.js" as PM
import "LucidePaths.js" as Lucide

// Phase 17.D (design system → Content rendering, components Prose and CodeBlock): draws a list of blocks
// (contract 17.C/D/E §1: heading, paragraph, list, code, quote, table, divider) with native items and the design
// tokens only. 12 px between blocks, at most 64 characters per line (body 13/20); headings 1-2 `heading`, 3+
// `subheading`; lists with a 20 px hanging indent and tertiary markers; code in a window-filled block with a copy
// affordance that scrolls sideways; tables that scroll when wide. Every text is selectable (Ctrl C copies).
//
// The block list is read by index (Repeater over a count), so a new list with the same shape, as a stream
// produces on every delta, rebinds the delegates in place instead of rebuilding them.
//
// Phase 17.G (protocol v5 blocks an extension may send): callout, sources, transcript, diff, mail, turn and properties
// (components Callout, Sources, Transcript, ChangeDiff, MailPreview, AskAnswer's turn, Properties). These take the
// full width; text blocks keep the 64ch measure. A sources row or a link reaches the outermost Prose as
// `linkOpened("source:N")` / `citeActivated(n)`.
//
// Phase 17.Q (`ext-ui-4`): timeline (28 px rows: the time in `numeric` fitted to the widest, a tone icon or dot on a
// rail, the title, meta in `textTertiary`; "N more" after 500), metrics (Metrics: 1–4 tiles a row, the Process
// Monitor's component) and image (a local file fitted to the reading width, `radiusMd`, ≤ `max_height`, a skeleton
// while it loads, an error state with the alt text, the alt as its caption). `selectByMouse: false` hands the mouse to
// a ProseSelection laid over the surface (one selection across blocks); every text and code block is selectable by it.
Column {
  id: root
  property var blocks: []
  property color ink: Tokens.text
  // The streaming caret after the last text; the outermost Prose blinks it and hands the phase down.
  property bool caret: false
  property bool caretOn: true
  property int depth: 0
  // A nested Prose (list item, quote) routes links to the outermost one.
  property var host: null
  readonly property int count: root.blocks ? root.blocks.length : 0
  // A long document is drawn in batches (Phase 17.Q acceptance: a 64 KiB note swaps within 50 ms): the first
  // `firstBatch` blocks (more than fill the card) on the frame the blocks arrive, then `batch` more each frame. A
  // stream (the same document growing) and a nested Prose draw everything at once, as before.
  readonly property int firstBatch: 24
  readonly property int batch: 24
  property int shown: 0
  property string docKey: ""
  // Also on creation: a Prose made with its blocks already bound gets no blocksChanged.
  Component.onCompleted: root.reflow()
  onBlocksChanged: root.reflow()
  function reflow() {
    // `count` may still hold the old length here (its binding updates after this handler), so read the blocks.
    var n = root.blocks ? root.blocks.length : 0
    var b0 = n > 0 ? root.blocks[0] : null
    var key = b0 ? (b0.type || "") + ":" + String(b0.html || b0.text || b0.title || "").slice(0, 80) : ""
    var sameDoc = key === root.docKey
    root.docKey = key
    if (root.host !== null || n <= root.firstBatch)
      root.shown = n
    else if (sameDoc && root.shown > 0)
      root.shown = n // a stream growing, or the same note again: all at once, as before
    else
      root.shown = root.firstBatch
  }

  // The first batch waits ~2 frames so the visible part paints before any more is built.
  Timer {
    interval: 32
    repeat: true
    running: root.shown < root.count
    onTriggered: root.shown = Math.min(root.count, root.shown + root.batch)
  }
  // 64ch of body text, as CSS measures it (the width of "0").
  readonly property real measure: Math.min(width, Math.ceil(zero.advanceWidth * 64))

  // The reading zone's focused source row (a `sources` block draws it selected), handed down to nested Prose.
  property int focusedSource: -1
  // Each text selects by mouse on its own (true), or a ProseSelection over the surface does it across blocks (false).
  property bool selectByMouse: true
  readonly property bool mouseSelects: root.host ? root.host.mouseSelects : root.selectByMouse
  // Any link the reader activates (the outermost Prose only); cite:N also arrives as citeActivated.
  signal linkOpened(string link)
  signal citeActivated(int n)

  spacing: Tokens.px(12)

  function openLink(link) {
    if (root.host) {
      root.host.openLink(link)
      return
    }
    root.linkOpened(link)
    if (link.indexOf("cite:") === 0)
      root.citeActivated(parseInt(link.slice(5), 10))
    else if (link.indexOf("source:") === 0 || link.indexOf("suggest:") === 0)
      return // The pane sends these to the extension.
    else if (link.indexOf("obsidian-wiki:") === 0)
      return // Opening a vault note is the extension's to do (a later protocol action); nothing here yet.
    else
      Qt.openUrlExternally(link)
  }

  // A fixed 20 px line in Qt rich text draws its glyphs at the bottom: `lead` is the space above them.
  readonly property real lead: Math.max(0, Type.body.lineHeight - Math.ceil(bodyMetrics.height))
  FontMetrics {
    id: bodyMetrics
    font.family: Type.body.family
    font.pixelSize: Type.body.size
  }

  TextMetrics {
    id: zero
    font.family: Type.body.family
    font.pixelSize: Type.body.size
    text: "0"
  }

  Timer {
    running: root.caret && root.host === null && !Motion.reduceMotion
    interval: 530
    repeat: true
    onTriggered: root.caretOn = !root.caretOn
    onRunningChanged: root.caretOn = true
  }

  // A stream that has produced nothing yet: the caret alone.
  ProseText {
    selectByMouse: root.mouseSelects
    visible: root.count === 0 && root.caret && root.host === null
    width: root.measure
    caret: true
    caretOn: root.caretOn
    color: root.ink
  }

  Repeater {
    model: root.count
    delegate: Loader {
      id: cell
      required property int index
      // A cell past `shown` keeps its old block, hidden: nothing is destroyed or laid out again until its batch.
      property var block: ({})
      Binding on block {
        when: cell.index < root.shown
        value: root.blocks[cell.index] || ({})
        restoreMode: Binding.RestoreNone
      }
      visible: cell.index < root.shown
      readonly property bool withCaret: root.caret && index === root.count - 1
      readonly property bool wide: ["callout", "sources", "transcript", "diff", "mail", "turn", "properties", "timeline", "metrics", "image"].indexOf(cell.block.type) >= 0
      // A selection across blocks finds the block a text belongs to by this.
      readonly property bool proseCell: true
      width: cell.wide ? root.width : root.measure
      sourceComponent: {
        switch (cell.block.type) {
        case "callout":
          return calloutC
        case "sources":
          return sourcesC
        case "transcript":
          return transcriptC
        case "diff":
          return diffC
        case "mail":
          return mailC
        case "turn":
          return turnC
        case "properties":
          return propertiesC
        case "timeline":
          return timelineC
        case "metrics":
          return metricsC
        case "image":
          return imageC
        case "heading":
          return headingC
        case "list":
          return listC
        case "code":
          return codeC
        case "quote":
          return quoteC
        case "table":
          return tableC
        case "divider":
          return dividerC
        default:
          return paragraphC
        }
      }

      Component {
        id: paragraphC
        ProseText {
          selectByMouse: root.mouseSelects
          html: cell.block.html || ""
          color: root.ink
          caret: cell.withCaret
          caretOn: root.caretOn
          onLinkActivated: link => root.openLink(link)
        }
      }

      Component {
        id: headingC
        Item {
          readonly property int extra: cell.index === 0 ? 0 : Tokens.px(cell.block.level <= 2 ? 8 : 4)
          implicitHeight: headingText.implicitHeight + extra
          ProseText {
            selectByMouse: root.mouseSelects
            id: headingText
            y: parent.extra
            width: parent.width
            html: cell.block.html || ""
            style: cell.block.level <= 2 ? Type.heading : Type.subheading
            color: root.ink
            caret: cell.withCaret
            caretOn: root.caretOn
            onLinkActivated: link => root.openLink(link)
          }
        }
      }

      // Callout: 10 × 12 padding, radius-sm, the tone's soft fill (neutral: surface-2), a 16 px tone icon, 10 px gap; an
      // optional title in semibold above the text.
      Component {
        id: calloutC
        Rectangle {
          id: callout
          readonly property string tone: cell.block.tone || "neutral"
          implicitHeight: calloutBody.implicitHeight + Tokens.px(20)
          radius: Tokens.radiusSm
          color: callout.tone === "neutral" ? Tokens.surface2 : Tokens.toneSoft(callout.tone)
          Icon {
            x: Tokens.px(12)
            y: Tokens.px(10) + Tokens.px(2)
            name: ({
                "info": "info",
                "warning": "triangle-alert",
                "danger": "circle-x"
              })[callout.tone] || "info"
            color: callout.tone === "neutral" ? Tokens.textSecondary : Tokens.tone(callout.tone)
          }
          Column {
            id: calloutBody
            x: Tokens.px(12) + Tokens.iconSize + Tokens.px(10)
            y: Tokens.px(10)
            width: callout.width - x - Tokens.px(12)
            ProseText {
              selectByMouse: root.mouseSelects
              visible: !!cell.block.title
              width: parent.width
              html: cell.block.title || ""
              style: Type.subheading
              color: root.ink
              onLinkActivated: link => root.openLink(link)
            }
            ProseText {
              selectByMouse: root.mouseSelects
              width: parent.width
              html: cell.block.html || ""
              color: root.ink
              caret: cell.withCaret
              caretOn: root.caretOn
              onLinkActivated: link => root.openLink(link)
            }
          }
        }
      }

      Component {
        id: sourcesC
        SourceList {
          items: cell.block.items || []
          focusedN: root.focusedSource
          onActivated: n => root.openLink("source:" + n)
        }
      }

      // Transcript: 44 px mono 11 timestamps in text-tertiary, 10 px gap, the words in body; the speaker's name (12 px
      // semibold, speaker-1…4 cycling) above the first segment of a run; a query hit on an accent-soft band.
      Component {
        id: transcriptC
        Column {
          id: tr
          spacing: Tokens.px(10)
          readonly property var segs: cell.block.segments || []
          // speaker → 0-based colour slot: `speaker_index` (1-based) when given, else order of first appearance.
          readonly property var slots: {
            var m = ({}), next = 0
            for (var i = 0; i < tr.segs.length; i++) {
              var who = tr.segs[i].speaker || ""
              if (m[who] !== undefined)
                continue
              if (tr.segs[i].speaker_index !== undefined)
                m[who] = (Number(tr.segs[i].speaker_index) - 1 + 400) % 4
              else
                m[who] = next++ % 4
            }
            return m
          }
          Repeater {
            model: tr.segs.length
            delegate: Item {
              id: seg
              required property int index
              readonly property var s: tr.segs[index] || ({})
              readonly property bool cont: index > 0 && (tr.segs[index - 1].speaker || "") === (seg.s.speaker || "")
              // The pane scrolls to the first of these when a query filters the transcript; ↑↓ in the reading zone move
              // between them and the pane marks the one it is on (`hitCurrent`: a 2 px focus ring on its band).
              readonly property bool isHit: seg.s.hit === true
              property bool hitCurrent: false
              readonly property int pad: seg.isHit ? Tokens.px(2) : 0
              width: tr.width
              implicitHeight: segBody.implicitHeight + 2 * seg.pad
              Rectangle {
                visible: seg.isHit
                x: -Tokens.px(6)
                width: parent.width + Tokens.px(12)
                height: parent.height
                radius: Tokens.radiusSm
                color: Tokens.accentSoft
                border.width: seg.hitCurrent ? 2 : 0
                border.color: Tokens.focus
              }
              Text {
                y: seg.pad
                width: Tokens.px(44)
                text: seg.s.t || ""
                textFormat: Text.PlainText
                color: Tokens.textTertiary
                font.family: Type.mono
                font.pixelSize: Tokens.px(11)
                font.features: ({
                    "tnum": 1
                  })
                lineHeightMode: Text.FixedHeight
                lineHeight: Type.body.lineHeight
                // The words' first line is 20 px; with a name above them the time sits on the name's line.
                verticalAlignment: Text.AlignVCenter
              }
              Column {
                id: segBody
                x: Tokens.px(54)
                y: seg.pad
                width: parent.width - x
                spacing: Tokens.px(2)
                Text {
                  visible: !seg.cont && !!seg.s.speaker
                  width: parent.width
                  text: seg.s.speaker || ""
                  textFormat: Text.PlainText
                  elide: Text.ElideRight
                  color: Tokens.speakers[tr.slots[seg.s.speaker || ""] || 0]
                  font.family: Type.sans
                  font.pixelSize: Tokens.px(12)
                  font.weight: Font.DemiBold
                  font.features: Type.features
                  lineHeightMode: Text.FixedHeight
                  lineHeight: Tokens.px(16)
                }
                ProseText {
                  selectByMouse: root.mouseSelects
                  copyPrefix: (seg.s.t ? seg.s.t + " " : "") + (seg.s.speaker ? seg.s.speaker + ": " : "")
                  width: parent.width
                  html: seg.s.html || ""
                  color: root.ink
                  onLinkActivated: link => root.openLink(link)
                }
              }
            }
          }
        }
      }

      // ChangeDiff: a 1 px border box, radius-sm; rows 8 × 12 with 112 px labels (12 px medium, text-secondary); the old
      // value struck through in text-tertiary, the new one in text medium.
      Component {
        id: diffC
        Rectangle {
          id: diff
          readonly property var rows: cell.block.rows || []
          implicitHeight: diffCol.implicitHeight + 2
          radius: Tokens.radiusSm
          color: "transparent"
          border.width: 1
          border.color: Tokens.border
          Column {
            id: diffCol
            x: 1
            y: 1
            width: parent.width - 2
            Repeater {
              model: diff.rows.length
              delegate: Item {
                id: dr
                required property int index
                readonly property var r: diff.rows[index] || ({})
                width: diffCol.width
                implicitHeight: Math.max(drLabel.implicitHeight, drValue.implicitHeight) + Tokens.px(16) + (index > 0 ? 1 : 0)
                Rectangle {
                  visible: dr.index > 0
                  width: parent.width
                  height: 1
                  color: Tokens.border
                }
                Text {
                  id: drLabel
                  x: Tokens.px(12)
                  y: Tokens.px(8) + (dr.index > 0 ? 1 : 0)
                  width: Tokens.px(112)
                  text: dr.r.label || ""
                  textFormat: Text.PlainText
                  wrapMode: Text.Wrap
                  color: Tokens.textSecondary
                  font.family: Type.label.family
                  font.pixelSize: Type.label.size
                  font.weight: Type.label.weight
                  font.features: Type.features
                  lineHeightMode: Text.FixedHeight
                  lineHeight: Type.body.lineHeight
                }
                Text {
                  id: drValue
                  x: Tokens.px(12) + Tokens.px(112) + Tokens.px(12)
                  y: drLabel.y
                  width: parent.width - x - Tokens.px(12)
                  textFormat: Text.RichText
                  wrapMode: Text.Wrap
                  text: (dr.r.old !== undefined ? "<span style=\"color:" + Tokens.textTertiary + "; text-decoration:line-through\">" + PM.escapeHtml(dr.r.old) + "</span>&nbsp;&nbsp;" : "") + "<span style=\"font-weight:500\">" + PM.escapeHtml(dr.r["new"] !== undefined ? dr.r["new"] : "") + "</span>"
                  color: Tokens.text
                  font.family: Type.body.family
                  font.pixelSize: Type.body.size
                  font.features: Type.features
                  lineHeightMode: Text.FixedHeight
                  lineHeight: Type.body.lineHeight
                }
              }
            }
          }
        }
      }

      // MailPreview: a window-filled card with a 1 px border; a header grid (56 px labels, 12 px) over a rule, then the body
      // blocks with 12 px padding. `collapsed: true` (a thread's older mail) draws one 32 px line "From · date · subject"
      // with a chevron that opens it (a click, or ↵ on it as a reading-zone stop).
      Component {
        id: mailC
        Rectangle {
          id: mail
          property bool open: !cell.block.collapsed
          // The reading zone's stop on the folded line.
          readonly property string stopKind: mail.open ? "" : "toggle"
          function toggle() {
            mail.open = !mail.open
          }
          clip: true
          readonly property var head: {
            var b = cell.block, out = [["From", b.from || ""], ["To", (b.to || []).join(", ")]]
            if ((b.cc || []).length)
              out.push(["Cc", b.cc.join(", ")])
            out.push(["Subject", b.subject || ""])
            if (b.date)
              out.push(["Date", b.date])
            return out
          }
          implicitHeight: mail.open ? mailHead.implicitHeight + Tokens.px(20) + 1 + mailBody.implicitHeight + Tokens.px(24) : Tokens.px(32)
          radius: Tokens.radiusSm
          color: Tokens.window
          border.width: 1
          border.color: Tokens.border
          Row {
            visible: !mail.open
            x: Tokens.px(12)
            width: parent.width - Tokens.px(24)
            height: Tokens.px(32)
            spacing: Tokens.px(8)
            Icon {
              anchors.verticalCenter: parent.verticalCenter
              name: "chevron-right"
              size: Tokens.px(14)
              color: Tokens.textTertiary
            }
            Text {
              anchors.verticalCenter: parent.verticalCenter
              width: parent.width - Tokens.px(22)
              text: [cell.block.from || "", cell.block.date || "", cell.block.subject || ""].filter(function (x) {
                return x.length > 0
              }).join(" · ")
              textFormat: Text.PlainText
              elide: Text.ElideRight
              color: Tokens.textSecondary
              font.family: Type.caption.family
              font.pixelSize: Type.caption.size
              font.features: Type.features
            }
          }
          TapHandler {
            enabled: !mail.open
            onTapped: mail.toggle()
          }
          Column {
            id: mailHead
            visible: mail.open
            x: Tokens.px(12)
            y: Tokens.px(10)
            width: parent.width - Tokens.px(24)
            spacing: Tokens.px(2)
            Repeater {
              model: mail.head
              delegate: Item {
                id: mh
                required property var modelData
                width: mailHead.width
                implicitHeight: mhValue.implicitHeight
                Text {
                  width: Tokens.px(56)
                  text: mh.modelData[0]
                  color: Tokens.textSecondary
                  font.family: Type.caption.family
                  font.pixelSize: Type.caption.size
                  font.features: Type.features
                }
                Text {
                  id: mhValue
                  x: Tokens.px(56)
                  width: parent.width - x
                  text: mh.modelData[1]
                  textFormat: Text.PlainText
                  wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                  color: Tokens.text
                  font.family: Type.caption.family
                  font.pixelSize: Type.caption.size
                  font.features: Type.features
                }
              }
            }
          }
          Rectangle {
            visible: mail.open
            y: mailHead.y + mailHead.implicitHeight + Tokens.px(10)
            x: 1
            width: parent.width - 2
            height: 1
            color: Tokens.border
          }
          Loader {
            id: mailBody
            visible: mail.open
            x: Tokens.px(12)
            y: mailHead.y + mailHead.implicitHeight + Tokens.px(10) + 1 + Tokens.px(12)
            width: parent.width - Tokens.px(24)
            source: Qt.resolvedUrl("Prose.qml")
          }
          Binding {
            target: mailBody.item
            property: "blocks"
            value: cell.block.blocks || []
          }
          Binding {
            target: mailBody.item
            property: "width"
            value: mailBody.width
          }
          Binding {
            target: mailBody.item
            property: "host"
            value: root.host || root
          }
          Binding {
            target: mailBody.item
            property: "depth"
            value: root.depth
          }
        }
      }

      // A conversation's turn: the question in heading 15/20 under a top rule (none on the first block).
      Component {
        id: turnC
        Item {
          readonly property bool ruled: cell.index > 0
          implicitHeight: turnText.implicitHeight + (ruled ? Tokens.px(13) : 0)
          Rectangle {
            visible: parent.ruled
            width: parent.width
            height: 1
            color: Tokens.border
          }
          Text {
            id: turnText
            y: parent.ruled ? Tokens.px(13) : 0
            width: parent.width
            text: cell.block.question || ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: root.ink
            Component.onCompleted: Type.apply(this, Type.heading)
          }
        }
      }

      Component {
        id: propertiesC
        PropertyRows {
          items: cell.block.items || []
        }
      }

      // Timeline: 28 px rows. The time in `numeric` (tabular) in a column as wide as the widest time, a 16 px tone icon
      // (or a 6 px dot) on a 1 px `border` rail joining the rows, the title (inline H, wraps), then meta in caption
      // `textTertiary` at the right. Rows past 500 are counted in one "N more" line.
      Component {
        id: timelineC
        Column {
          id: tl
          readonly property var items: cell.block.items || []
          readonly property int more: cell.block.more || 0
          readonly property real timeW: {
            var w = 0
            for (var i = 0; i < tl.items.length; i++)
              w = Math.max(w, timeMetrics.advanceWidth(String(tl.items[i].time || "")))
            return Math.ceil(w)
          }
          readonly property real railX: tl.timeW + (tl.timeW > 0 ? Tokens.px(12) : 0)
          readonly property real textX: tl.railX + Tokens.iconSize + Tokens.px(10)
          FontMetrics {
            id: timeMetrics
            font.family: Type.numeric.family
            font.pixelSize: Type.numeric.size
            font.weight: Type.numeric.weight
          }
          Repeater {
            model: tl.items.length
            delegate: Item {
              id: tli
              required property int index
              readonly property var it: tl.items[index] || ({})
              readonly property bool toned: !!tli.it.tone && tli.it.tone !== "neutral"
              readonly property bool hasIcon: !!tli.it.icon && Lucide.has(tli.it.icon)
              readonly property bool last: index === tl.items.length - 1 && tl.more === 0
              width: tl.width
              implicitHeight: Math.max(Tokens.px(28), tlTitle.implicitHeight + Tokens.px(8))
              // The rail: from the row above's marker to the one below, broken around this row's marker.
              Rectangle {
                visible: tli.index > 0
                x: tl.railX + Tokens.iconSize / 2
                width: 1
                height: Tokens.px(14) - Tokens.px(10)
                color: Tokens.border
              }
              Rectangle {
                visible: !tli.last
                x: tl.railX + Tokens.iconSize / 2
                y: Tokens.px(14) + Tokens.px(10)
                width: 1
                height: parent.height - y
                color: Tokens.border
              }
              Text {
                width: tl.timeW
                height: Tokens.px(28)
                verticalAlignment: Text.AlignVCenter
                text: String(tli.it.time || "")
                textFormat: Text.PlainText
                color: Tokens.textSecondary
                font.family: Type.numeric.family
                font.pixelSize: Type.numeric.size
                font.weight: Type.numeric.weight
                font.features: ({
                    "tnum": 1
                  })
              }
              Icon {
                visible: tli.hasIcon
                x: tl.railX
                y: Tokens.px(14) - Tokens.iconSize / 2
                name: tli.hasIcon ? tli.it.icon : "circle"
                color: tli.toned ? Tokens.tone(tli.it.tone) : Tokens.textTertiary
              }
              Rectangle {
                visible: !tli.hasIcon
                x: tl.railX + Tokens.iconSize / 2 - width / 2 + 0.5
                y: Tokens.px(14) - height / 2
                width: Tokens.px(7)
                height: width
                radius: width / 2
                color: tli.toned ? Tokens.tone(tli.it.tone) : Tokens.borderStrong
              }
              ProseText {
                id: tlTitle
                selectByMouse: root.mouseSelects
                copyPrefix: tli.it.time ? String(tli.it.time) + "  " : ""
                x: tl.textX
                y: Tokens.px(4)
                width: tl.width - x - (tlMeta.visible ? tlMeta.width + Tokens.px(12) : 0)
                html: tli.it.html || ""
                color: root.ink
                onLinkActivated: link => root.openLink(link)
              }
              Text {
                id: tlMeta
                visible: !!tli.it.meta
                anchors.right: parent.right
                y: 0
                height: Tokens.px(28)
                width: Math.min(implicitWidth, Math.round(tl.width * 0.36))
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignRight
                text: tli.it.meta || ""
                textFormat: Text.PlainText
                elide: Text.ElideRight
                color: Tokens.textTertiary
                font.family: Type.caption.family
                font.pixelSize: Type.caption.size
                font.features: Type.features
              }
            }
          }
          Text {
            visible: tl.more > 0
            x: tl.textX
            height: Tokens.px(28)
            verticalAlignment: Text.AlignVCenter
            text: tl.more + " more"
            textFormat: Text.PlainText
            color: Tokens.textTertiary
            font.family: Type.caption.family
            font.pixelSize: Type.caption.size
            font.features: Type.features
          }
        }
      }

      Component {
        id: metricsC
        Metrics {
          items: cell.block.items || []
        }
      }

      // Image: a local file fitted to the reading width (never enlarged past its own size), at most `max_height` tall,
      // `radiusMd` corners; a `surface2` skeleton while it loads; an error state (icon and the alt text) when it can't
      // be read; the alt text as a caption under it.
      Component {
        id: imageC
        Column {
          id: imgBlock
          readonly property string path: cell.block.path || ""
          readonly property string alt: cell.block.alt || ""
          readonly property real maxH: cell.block.max_height ? Tokens.px(cell.block.max_height) : Tokens.px(360)
          readonly property bool failed: imgBlock.path.length === 0 || pic.status === Image.Error
          readonly property bool ready: pic.status === Image.Ready
          spacing: Tokens.px(6)
          Item {
            width: imgBlock.width
            height: imgBlock.ready ? Math.min(imgBlock.maxH, Math.min(imgBlock.width, pic.implicitImageWidth) / Math.max(0.01, pic.ratio)) : (imgBlock.failed ? Tokens.px(72) : Math.min(imgBlock.maxH, Tokens.px(160)))
            RoundedImage {
              id: pic
              anchors.fill: parent
              fit: true
              horizontalAlignment: Image.AlignLeft
              radius: Tokens.radiusMd
              source: imgBlock.path.length ? "file://" + imgBlock.path : ""
              sourceSize: Qt.size(Math.round(imgBlock.width * 2), Math.round(imgBlock.maxH * 2))
            }
            Rectangle {
              visible: !imgBlock.ready
              anchors.fill: parent
              radius: Tokens.radiusMd
              color: Tokens.surface2
              opacity: imgBlock.failed ? 1 : skeletonPulse.value
              QtObject {
                id: skeletonPulse
                property real value: 1
              }
              SequentialAnimation {
                running: !imgBlock.ready && !imgBlock.failed && !Motion.reduceMotion
                loops: Animation.Infinite
                NumberAnimation {
                  target: skeletonPulse
                  property: "value"
                  from: 1
                  to: 0.55
                  duration: Motion.loopShimmer / 2
                  easing.type: Easing.InOutQuad
                }
                NumberAnimation {
                  target: skeletonPulse
                  property: "value"
                  from: 0.55
                  to: 1
                  duration: Motion.loopShimmer / 2
                  easing.type: Easing.InOutQuad
                }
              }
              Row {
                visible: imgBlock.failed
                anchors.centerIn: parent
                width: Math.min(implicitWidth, parent.width - Tokens.px(24))
                spacing: Tokens.px(8)
                Icon {
                  anchors.verticalCenter: parent.verticalCenter
                  name: "image"
                  color: Tokens.textTertiary
                }
                Text {
                  anchors.verticalCenter: parent.verticalCenter
                  width: Math.min(implicitWidth, imgBlock.width - Tokens.px(24) - Tokens.iconSize - Tokens.px(8))
                  text: imgBlock.alt.length ? qsTr("Can't show %1").arg(imgBlock.alt) : qsTr("Can't show this image")
                  textFormat: Text.PlainText
                  elide: Text.ElideRight
                  color: Tokens.textSecondary
                  font.family: Type.caption.family
                  font.pixelSize: Type.caption.size
                  font.features: Type.features
                }
              }
            }
          }
          Text {
            visible: imgBlock.alt.length > 0 && !imgBlock.failed
            width: imgBlock.width
            text: imgBlock.alt
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Tokens.textSecondary
            font.family: Type.caption.family
            font.pixelSize: Type.caption.size
            font.features: Type.features
            lineHeightMode: Text.FixedHeight
            lineHeight: Type.caption.lineHeight
          }
        }
      }

      Component {
        id: dividerC
        Item {
          implicitHeight: Tokens.px(9)
          Rectangle {
            y: Tokens.px(4)
            width: parent.width
            height: 1
            color: Tokens.border
          }
        }
      }

      Component {
        id: quoteC
        Item {
          implicitHeight: quoteBody.implicitHeight
          Rectangle {
            width: 2
            height: parent.height
            color: Tokens.borderStrong
          }
          Loader {
            id: quoteBody
            x: Tokens.px(14)
            width: parent.width - x
            source: Qt.resolvedUrl("Prose.qml")
          }
          Binding {
            target: quoteBody.item
            property: "blocks"
            value: cell.block.blocks || []
          }
          Binding {
            target: quoteBody.item
            property: "width"
            value: quoteBody.width
          }
          Binding {
            target: quoteBody.item
            property: "ink"
            value: Tokens.textSecondary
          }
          Binding {
            target: quoteBody.item
            property: "caret"
            value: cell.withCaret
          }
          Binding {
            target: quoteBody.item
            property: "caretOn"
            value: root.caretOn
          }
          Binding {
            target: quoteBody.item
            property: "host"
            value: root.host || root
          }
          Binding {
            target: quoteBody.item
            property: "depth"
            value: root.depth
          }
        }
      }

      Component {
        id: listC
        Column {
          id: list
          spacing: Tokens.px(4)
          readonly property var items: cell.block.items || []
          readonly property bool ordered: !!cell.block.ordered
          readonly property int start: cell.block.start !== undefined ? cell.block.start : 1
          Repeater {
            model: list.items.length
            delegate: Item {
              id: li
              required property int index
              readonly property var item: list.items[index] || ({})
              readonly property bool task: item.checked === true || item.checked === false
              readonly property var nested: item.blocks || []
              readonly property bool caretHere: cell.withCaret && index === list.items.length - 1
              readonly property int gutter: Tokens.px(task ? 24 : 20)
              width: list.width
              implicitHeight: liBody.implicitHeight

              // The marker sits on the first line: a bullet, a number, or a task's check box.
              Text {
                visible: !li.task
                width: list.ordered ? li.gutter - Tokens.px(6) : li.gutter
                horizontalAlignment: list.ordered ? Text.AlignRight : Text.AlignLeft
                leftPadding: list.ordered ? 0 : Tokens.px(4)
                text: list.ordered ? (list.start + li.index) + "." : ["•", "◦", "▪"][Math.min(root.depth, 2)]
                color: Tokens.textTertiary
                font.family: Type.body.family
                font.pixelSize: Type.body.size
                font.features: ({
                    "tnum": 1
                  })
                // Qt's rich text puts a fixed line's extra height above the glyphs: the marker sits the same way.
                y: root.lead
              }
              Rectangle {
                visible: li.task
                y: Math.round(root.lead + bodyMetrics.height / 2 - height / 2)
                width: Tokens.px(16)
                height: width
                radius: Tokens.square ? 0 : 4
                color: li.item.checked === true ? Tokens.accent : "transparent"
                border.width: li.item.checked === true ? 0 : 1.5
                border.color: Tokens.borderStrong
                Icon {
                  visible: li.item.checked === true
                  anchors.centerIn: parent
                  name: "check"
                  size: Tokens.px(11)
                  stroke: 3
                  color: Tokens.textOnAccent
                }
              }

              Column {
                id: liBody
                x: li.gutter
                width: li.width - li.gutter
                spacing: Tokens.px(4)
                ProseText {
                  selectByMouse: root.mouseSelects
                  copyPrefix: li.task ? (li.item.checked === true ? "- [x] " : "- [ ] ") : (list.ordered ? (list.start + li.index) + ". " : "- ")
                  visible: li.item.html !== undefined && li.item.html !== ""
                  width: parent.width
                  html: li.item.html || ""
                  color: root.ink
                  caret: li.caretHere && li.nested.length === 0
                  caretOn: root.caretOn
                  onLinkActivated: link => root.openLink(link)
                }
                Loader {
                  id: liNested
                  active: li.nested.length > 0
                  width: parent.width
                  source: Qt.resolvedUrl("Prose.qml")
                }
                Binding {
                  target: liNested.item
                  property: "blocks"
                  value: li.nested
                }
                Binding {
                  target: liNested.item
                  property: "width"
                  value: liNested.width
                }
                Binding {
                  target: liNested.item
                  property: "spacing"
                  value: Tokens.px(4)
                }
                Binding {
                  target: liNested.item
                  property: "ink"
                  value: root.ink
                }
                Binding {
                  target: liNested.item
                  property: "caret"
                  value: li.caretHere
                }
                Binding {
                  target: liNested.item
                  property: "caretOn"
                  value: root.caretOn
                }
                Binding {
                  target: liNested.item
                  property: "host"
                  value: root.host || root
                }
                Binding {
                  target: liNested.item
                  property: "depth"
                  value: root.depth + 1
                }
              }
            }
          }
        }
      }

      // CodeBlock: window fill, 1 px border, a 28 px bar with the language and a copy button, mono 12/18 that
      // never wraps and scrolls sideways when wide.
      Component {
        id: codeC
        Rectangle {
          id: codeBox
          property bool copied: false
          implicitHeight: bar.height + 1 + codeFlick.height
          color: Tokens.window
          radius: Tokens.radiusSm
          border.width: 1
          border.color: Tokens.border

          Item {
            id: bar
            width: parent.width
            height: Tokens.px(28)
            Text {
              x: Tokens.px(12)
              anchors.verticalCenter: parent.verticalCenter
              text: cell.block.lang || ""
              color: Tokens.textTertiary
              font.family: Type.sans
              font.pixelSize: Tokens.px(11)
              font.weight: Font.Medium
            }
            Rectangle {
              id: copyButton
              anchors.right: parent.right
              anchors.rightMargin: Tokens.px(4)
              anchors.verticalCenter: parent.verticalCenter
              width: copyRow.implicitWidth + Tokens.px(12)
              height: Tokens.px(22)
              radius: Tokens.radiusXs
              color: copyHover.hovered ? Tokens.surface2 : "transparent"
              Row {
                id: copyRow
                anchors.centerIn: parent
                spacing: Tokens.px(4)
                Icon {
                  anchors.verticalCenter: parent.verticalCenter
                  name: codeBox.copied ? "check" : "copy"
                  size: Tokens.px(13)
                  color: codeBox.copied ? Tokens.success : Tokens.textTertiary
                }
                Text {
                  anchors.verticalCenter: parent.verticalCenter
                  text: codeBox.copied ? qsTr("Copied") : qsTr("Copy")
                  color: Tokens.textTertiary
                  font.family: Type.sans
                  font.pixelSize: Tokens.px(11)
                  font.weight: Font.Medium
                }
              }
              HoverHandler {
                id: copyHover
                cursorShape: Qt.PointingHandCursor
              }
              TapHandler {
                onTapped: {
                  code.selectAll()
                  code.copy()
                  code.deselect()
                  codeBox.copied = true
                  copiedTimer.restart()
                }
              }
              Timer {
                id: copiedTimer
                interval: 1400
                onTriggered: codeBox.copied = false
              }
            }
          }
          Rectangle {
            y: bar.height
            x: 1
            width: parent.width - 2
            height: 1
            color: Tokens.border
          }
          Flickable {
            id: codeFlick
            x: 1
            y: bar.height + 1
            width: parent.width - 2
            height: code.implicitHeight + Tokens.px(contentWidth > width ? 24 : 20)
            contentWidth: code.implicitWidth + Tokens.px(24)
            contentHeight: height
            clip: true
            interactive: contentWidth > width
            flickableDirection: Flickable.HorizontalFlick
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.horizontal: ThinBar {}
            TextEdit {
              id: code
              // One selection across blocks (ProseSelection) copies a code block verbatim.
              readonly property bool proseSelectable: true
              readonly property string copyKind: "code"
              readonly property string copyPrefix: ""
              readonly property int cellRow: -1
              x: Tokens.px(12)
              y: Tokens.px(10)
              readOnly: true
              selectByMouse: root.mouseSelects
              wrapMode: TextEdit.NoWrap
              textFormat: TextEdit.RichText
              text: PM.richCode(cell.block.text, {
                "lineHeight": Type.code.lineHeight
              })
              color: Tokens.text
              selectionColor: Tokens.accentSoft
              selectedTextColor: Tokens.text
              font.family: Type.mono
              font.pixelSize: Type.code.size
            }
          }
        }
      }

      // Table: 12/18, header text-secondary semibold over a border-strong rule, rows ruled in border; columns
      // share the width by their natural widths and scroll sideways when they cannot fit.
      Component {
        id: tableC
        Flickable {
          id: tf
          readonly property var header: cell.block.header || []
          readonly property var rows: cell.block.rows || []
          readonly property var align: cell.block.align || []
          readonly property int cols: header.length
          readonly property int padR: Tokens.px(10)
          readonly property var widths: {
            var nat = [], min = [], total = 0
            for (var c = 0; c < tf.cols; c++) {
              var w = tf.measure(headMetrics, tf.header[c])
              var word = tf.longestWord(headMetrics, tf.header[c])
              for (var r = 0; r < tf.rows.length; r++) {
                w = Math.max(w, tf.measure(cellMetrics, tf.rows[r][c]))
                word = Math.max(word, tf.longestWord(cellMetrics, tf.rows[r][c]))
              }
              nat.push(Math.min(Tokens.px(320), Math.ceil(w) + tf.padR + Tokens.px(4)))
              min.push(Math.min(nat[c], Math.max(Tokens.px(48), Math.ceil(word) + tf.padR + Tokens.px(4))))
              total += nat[c]
            }
            // Share the width by natural width; a column that would fall under its longest word keeps that and
            // the rest share what is left. Wider than the pane in sum: the table scrolls.
            var avail = tf.width
            var out = nat.map(function () {
              return -1
            })
            for (var pass = 0; pass < tf.cols; pass++) {
              var left = avail, share = 0
              for (c = 0; c < tf.cols; c++) {
                if (out[c] >= 0)
                  left -= out[c]
                else
                  share += nat[c]
              }
              var fixed = false
              for (c = 0; c < tf.cols; c++) {
                if (out[c] < 0 && share > 0 && nat[c] * left / share < min[c]) {
                  out[c] = min[c]
                  fixed = true
                }
              }
              if (!fixed) {
                for (c = 0; c < tf.cols; c++)
                  if (out[c] < 0)
                    out[c] = share > 0 ? Math.max(min[c], Math.floor(nat[c] * left / share)) : min[c]
                break
              }
            }
            return out
          }
          function textOf(h) {
            return PM.plain(h)
          }
          function measure(fm, h) {
            return fm.advanceWidth(textOf(h))
          }
          function longestWord(fm, h) {
            var words = textOf(h).split(/\s+/), best = 0
            for (var i = 0; i < words.length; i++)
              best = Math.max(best, fm.advanceWidth(words[i]))
            return best
          }
          function alignOf(c) {
            return tf.align[c] === "right" ? TextEdit.AlignRight : (tf.align[c] === "center" ? TextEdit.AlignHCenter : TextEdit.AlignLeft)
          }
          implicitHeight: table.height + (contentWidth > width ? Tokens.px(8) : 0)
          contentWidth: table.width
          contentHeight: height
          clip: true
          interactive: contentWidth > width
          flickableDirection: Flickable.HorizontalFlick
          boundsBehavior: Flickable.StopAtBounds
          ScrollBar.horizontal: ThinBar {}

          FontMetrics {
            id: headMetrics
            font.family: Type.sans
            font.pixelSize: root.tableHead.size
            font.weight: Font.DemiBold
          }
          FontMetrics {
            id: cellMetrics
            font.family: Type.sans
            font.pixelSize: root.tableBody.size
          }

          Column {
            id: table
            Repeater {
              model: tf.rows.length + 1
              delegate: Item {
                id: tr
                required property int index
                readonly property bool head: index === 0
                readonly property var cells: head ? tf.header : (tf.rows[index - 1] || [])
                width: cellsRow.width
                height: cellsRow.height + 1
                Row {
                  id: cellsRow
                  Repeater {
                    model: tf.cols
                    delegate: Item {
                      id: td
                      required property int index
                      width: tf.widths[index] || 0
                      height: cellText.implicitHeight + Tokens.px(12)
                      ProseText {
                        id: cellText
                        selectByMouse: root.mouseSelects
                        cellRow: tr.index
                        y: Tokens.px(6)
                        width: td.width - tf.padR
                        html: tr.cells[td.index] || ""
                        style: tr.head ? root.tableHead : root.tableBody
                        color: tr.head ? Tokens.textSecondary : root.ink
                        horizontalAlignment: tf.alignOf(td.index)
                        onLinkActivated: link => root.openLink(link)
                      }
                    }
                  }
                }
                Rectangle {
                  y: cellsRow.height
                  width: cellsRow.width
                  height: 1
                  color: tr.head ? Tokens.borderStrong : Tokens.border
                }
              }
            }
          }
        }
      }
    }
  }

  // Table text: 12/18, the header semibold.
  readonly property var tableBody: Type.style(12, 18, Font.Normal)
  readonly property var tableHead: Type.style(12, 18, Font.DemiBold)

  // A thin sideways scroll bar: faint while idle, clear while hovered or dragged, absent when all fits.
  component ThinBar: ScrollBar {
    id: thin
    policy: ScrollBar.AsNeeded
    visible: thin.size < 1
    implicitHeight: Tokens.px(6)
    padding: 1
    contentItem: Rectangle {
      implicitHeight: Tokens.px(4)
      radius: height / 2
      color: Tokens.borderStrong
      opacity: thin.active || thin.hovered ? 1 : 0.45
    }
    background: Item {}
  }
}
