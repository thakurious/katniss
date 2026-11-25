pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "ProseModel.js" as PM

// Phase 17.D (design system → Content rendering, components Prose and CodeBlock): draws a list of blocks
// (contract 17.C/D/E §1: heading, paragraph, list, code, quote, table, divider) with native items and the design
// tokens only. 12 px between blocks, at most 64 characters per line (body 13/20); headings 1-2 `heading`, 3+
// `subheading`; lists with a 20 px hanging indent and tertiary markers; code in a window-filled block with a copy
// affordance that scrolls sideways; tables that scroll when wide. Every text is selectable (Ctrl C copies).
//
// The block list is read by index (Repeater over a count), so a new list with the same shape, as a stream
// produces on every delta, rebinds the delegates in place instead of rebuilding them.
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
  // 64ch of body text, as CSS measures it (the width of "0").
  readonly property real measure: Math.min(width, Math.ceil(zero.advanceWidth * 64))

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
      readonly property var block: root.blocks[index] || ({})
      readonly property bool withCaret: root.caret && index === root.count - 1
      width: root.measure
      sourceComponent: {
        switch (cell.block.type) {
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
              x: Tokens.px(12)
              y: Tokens.px(10)
              readOnly: true
              selectByMouse: true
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
