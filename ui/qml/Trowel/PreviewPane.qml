import QtQuick
import QtQuick.Controls
import "DeskModel.js" as DeskModel
import "Fmt.js" as Fmt

// The file detail in search (05-views-trowel → Search, Detail File): the file name in `titleLg` with where it matched,
// the preview filling the middle (PROTOCOL preview types: an image or PDF page fitted, code with line numbers and the
// matched words, a passage with marks, audio and video with the moment bar), then Properties (Kind, Size, Modified,
// Folder). DigUp PreviewPicture / CodeLines / Passage — not an embedded editor.
// `upstream/Sources/DigUpApp/Previews.swift`
Item {
  id: root
  property var preview: ({})
  property var row: ({})
  // The query as typed: its words are marked in passages and code lines.
  property string query: ""
  clip: true

  // `upstream/Sources/DigUpApp/Previews.swift:401` Passage.marked: the row's found words (the «»
  // in its excerpt, which carry prefix matches like "Grok4" for "grok") and the query's words,
  // two letters or more, marked as whole words. Case-insensitive; no diacritic folding here.
  readonly property var markWords: {
    var words = []
    var seen = ({})
    function add(w) {
      var k = String(w).toLowerCase()
      if (k.length >= 2 && !seen[k]) {
        seen[k] = true
        words.push(k)
      }
    }
    var excerpt = (row && row.excerpt) ? String(row.excerpt) : ""
    var re = /«([^»]+)»/g
    var m
    while ((m = re.exec(excerpt)) !== null)
      add(m[1])
    var q = String(root.query || "").replace(/^\s*code:\s*/i, "")
    var parts = q.split(/[\s.,;:!?"'()\[\]{}<>\/\\|@#$%^&*+=~`]+/)
    for (var i = 0; i < parts.length; i++)
      add(parts[i])
    words.sort(function (a, b) {
      return b.length - a.length
    })
    return words
  }

  function isWordChar(ch) {
    return ch.length > 0 && (/[0-9_]/.test(ch) || ch.toLowerCase() !== ch.toUpperCase())
  }

  function escapeHtml(t) {
    return t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
  }

  // Rich text with the words marked, or "" when nothing is marked (the plain path is cheaper).
  function marked(text, keepSpaces) {
    var words = root.markWords
    if (!words.length || !text.length)
      return ""
    var lower = text.toLowerCase()
    var spans = []
    for (var w = 0; w < words.length && spans.length < 500; w++) {
      var word = words[w]
      var from = 0
      while (spans.length < 500) {
        var at = lower.indexOf(word, from)
        if (at < 0)
          break
        from = at + word.length
        var end = at + word.length
        if ((at > 0 && isWordChar(text.charAt(at - 1))) || (end < text.length && isWordChar(text.charAt(end))))
          continue
        var overlaps = false
        for (var k = 0; k < spans.length; k++) {
          if (at < spans[k][1] && end > spans[k][0]) {
            overlaps = true
            break
          }
        }
        if (!overlaps)
          spans.push([at, end])
      }
    }
    if (!spans.length)
      return ""
    spans.sort(function (a, b) {
      return a[0] - b[0]
    })
    var out = ""
    var pos = 0
    for (var j = 0; j < spans.length; j++) {
      out += escapeHtml(text.substring(pos, spans[j][0]))
      out += "<span style=\"background-color:" + Tokens.accentSoft + ";color:" + Tokens.text + ";font-weight:600\">" + escapeHtml(text.substring(spans[j][0], spans[j][1])) + "</span>"
      pos = spans[j][1]
    }
    out += escapeHtml(text.substring(pos))
    if (keepSpaces)
      return "<span style=\"white-space:pre\">" + out + "</span>"
    return out.replace(/\n/g, "<br>")
  }

  readonly property string ptype: (preview && preview.type) ? preview.type : ""
  readonly property bool showPicture: ptype === "image" || ptype === "pdf_page" || ptype === "video"
  readonly property bool showCode: ptype === "code"
  readonly property bool showText: ptype === "text"
  readonly property bool showAudio: ptype === "audio"
  readonly property var codeLines: (preview && preview.lines) ? preview.lines : []
  readonly property string passageBody: {
    var source = (preview && preview.text) ? String(preview.text) : ""
    if (source.length <= 900)
      return source
    var start = 0
    var excerpt = (row && row.excerpt) ? String(row.excerpt) : ""
    var marked = excerpt.match(/«([^»]+)»/)
    var needle = marked && marked[1] ? marked[1] : ""
    if (needle.length >= 2) {
      var idx = source.toLowerCase().indexOf(needle.toLowerCase())
      if (idx > 200)
        start = Math.max(0, idx - 160)
    }
    var window = source.substring(start, start + 900)
    return (start > 0 ? "…" : "") + window + (start + 900 < source.length ? "…" : "")
  }

  readonly property int focusLine: {
    if (preview && preview.focus_line)
      return Math.round(Number(preview.focus_line))
    if (row && row.focus)
      return Math.round(Number(row.focus))
    if (row && row.loc)
      return Math.round(Number(row.loc))
    return 0
  }

  function fileUrl(path) {
    var f = path ? String(path) : ""
    if (!f.length)
      return ""
    if (f.indexOf("file:") === 0)
      return f
    var parts = f.split("/")
    for (var i = 0; i < parts.length; i++)
      parts[i] = encodeURIComponent(parts[i])
    return "file://" + parts.join("/")
  }

  function picturePath() {
    if (!root.preview)
      return ""
    var f = root.preview.file || root.preview.frame || ""
    if (f && String(f).length)
      return String(f)
    if (root.showPicture && root.row) {
      var kind = root.row.kind || ""
      if (kind === "image" || kind === "screenshot" || kind === "pdf" || kind === "video")
        // A non-UTF-8 path's key is "b64:…" (Client.rowKey); the daemon's preview file is used then.
        return String(root.row.rowId || "").indexOf("b64:") === 0 ? "" : (root.row.rowId || "")
    }
    return ""
  }

  readonly property bool hasRow: !!(root.row && (root.row.name || root.row.title))
  readonly property var raw: root.row && root.row.raw ? root.row.raw : ({})
  readonly property bool hasPreview: root.showPicture || root.showCode || root.showText || root.showAudio
  readonly property var props: {
    if (!root.hasRow)
      return []
    var kinds = {
      "image": "Image",
      "screenshot": "Screenshot",
      "pdf": "PDF",
      "doc": "Document",
      "video": "Video",
      "audio": "Audio",
      "code": "Code",
      "txt": "Text",
      "text": "Text",
      "md": "Markdown"
    }
    var k = root.row.kind || ""
    return [{
        "label": "Kind",
        "value": kinds[k] || (k ? k.charAt(0).toUpperCase() + k.slice(1) : "")
      }, {
        "label": "Size",
        "value": root.raw.size ? DeskModel.bytes(root.raw.size) : ""
      }, {
        "label": "Length",
        "value": root.raw.duration ? Fmt.duration(root.raw.duration) : ""
      }, {
        "label": "Modified",
        "value": root.raw.modified ? Fmt.dayTime(root.raw.modified, Date.now() / 1000) : ""
      }, {
        "label": "Folder",
        "value": root.row.folder || ""
      }]
  }

  // The card's content area (`.tw-detail-scroll`: 16 × 20 inside the card ViewBase draws).
  Column {
    id: frame
    visible: root.hasRow
    x: 4 + Tokens.px(20)
    y: 6 + Tokens.px(16)
    width: root.width - 10 - Tokens.px(40)
    height: root.height - 12 - Tokens.px(32)
    spacing: Tokens.px(12)

    DetailHead {
      id: head
      width: parent.width
      titleLines: 2
      title: root.hasRow ? (root.row.title || root.row.name) : ""
      tags: root.row && root.row.place ? [{
          "text": root.row.place
        }] : []
    }

    // The preview: a `window` box with a 1 px border (`.tw-codeblock`), as tall as the card allows.
    Rectangle {
      id: card
      width: parent.width
      height: Math.max(Tokens.px(96), frame.height - head.height - props.height - frame.spacing * 2)
      radius: Tokens.radiusSm
      color: Tokens.window
      border.width: 1
      border.color: Tokens.border
      clip: true

      // The picture (an image, a PDF page, a video frame), fitted, with `radiusMd` corners (Quick Look draws this pane too).
      RoundedImage {
        id: pic
        anchors.fill: parent
        anchors.margins: 1
        visible: root.showPicture
        fit: true
        source: root.showPicture ? root.fileUrl(root.picturePath()) : ""
        sourceSize: Qt.size(Math.max(Math.round(width), 132), Math.max(Math.round(height), 132))
      }

      Rectangle {
        visible: root.ptype === "pdf_page" && root.preview && root.preview.band
        width: parent.width
        y: {
          var b = root.preview && root.preview.band
          if (!b || b.length < 2)
            return 0
          return parent.height * b[0]
        }
        height: {
          var b = root.preview && root.preview.band
          if (!b || b.length < 2)
            return 0
          return parent.height * Math.max(0, b[1] - b[0])
        }
        color: Tokens.accentSoft
      }

      ListView {
        id: codeView
        anchors.fill: parent
        anchors.margins: 1
        visible: root.showCode
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        model: root.codeLines
        ScrollBar.vertical: ScrollBar {
          id: codeBar
          policy: ScrollBar.AsNeeded
          visible: codeBar.size < 1
          implicitWidth: Tokens.px(8)
          padding: 2
          contentItem: Rectangle {
            implicitWidth: Tokens.px(4)
            radius: width / 2
            color: Tokens.borderStrong
            opacity: codeBar.active || codeBar.hovered ? 1 : 0.45
          }
          background: Item {}
        }

        header: Item {
          width: 1
          height: Tokens.px(8)
        }
        footer: Item {
          width: 1
          height: Tokens.px(8)
        }

        delegate: Item {
          width: codeView.width
          height: Type.code.lineHeight
          readonly property var lineObj: (typeof modelData !== "undefined") ? modelData : ({})
          readonly property int lineNo: Number(lineObj && lineObj.n ? lineObj.n : index + 1)
          readonly property bool isFocus: root.focusLine > 0 && lineNo === root.focusLine

          Rectangle {
            anchors.fill: parent
            visible: parent.isFocus
            color: Tokens.accentSoft
          }

          Text {
            id: numText
            anchors.left: parent.left
            anchors.leftMargin: Tokens.px(8)
            anchors.verticalCenter: parent.verticalCenter
            width: Tokens.px(32)
            text: String(lineNo)
            color: parent.isFocus ? Tokens.textSecondary : Tokens.textTertiary
            font.family: Type.code.family
            font.pixelSize: Type.code.size
            font.features: {
              "tnum": 1
            }
            horizontalAlignment: Text.AlignRight
          }

          Text {
            id: lineText
            anchors.left: numText.right
            anchors.leftMargin: Tokens.px(12)
            anchors.right: parent.right
            anchors.rightMargin: Tokens.px(10)
            anchors.verticalCenter: parent.verticalCenter
            readonly property string plain: (lineObj && lineObj.text) ? String(lineObj.text) : ""
            readonly property string rich: root.marked(plain, true)
            text: rich.length ? rich : plain
            textFormat: rich.length ? Text.RichText : Text.PlainText
            color: Tokens.text
            font.family: Type.code.family
            font.pixelSize: Type.code.size
            wrapMode: Text.NoWrap
            elide: Text.ElideRight
          }
        }

        onModelChanged: Qt.callLater(root.scrollCodeToFocus)
      }

      Flickable {
        id: passageFlick
        anchors.fill: parent
        anchors.margins: 1
        visible: root.showText
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        contentWidth: width
        contentHeight: passageText.height + Tokens.px(24)
        ScrollBar.vertical: ScrollBar {
          id: passageBar
          policy: ScrollBar.AsNeeded
          visible: passageBar.size < 1
          implicitWidth: Tokens.px(8)
          padding: 2
          contentItem: Rectangle {
            implicitWidth: Tokens.px(4)
            radius: width / 2
            color: Tokens.borderStrong
            opacity: passageBar.active || passageBar.hovered ? 1 : 0.45
          }
          background: Item {}
        }

        Text {
          id: passageText
          x: Tokens.px(12)
          y: Tokens.px(10)
          width: passageFlick.width - Tokens.px(24)
          readonly property string rich: root.marked(root.passageBody, false)
          text: rich.length ? rich : root.passageBody
          textFormat: rich.length ? Text.RichText : Text.PlainText
          color: Tokens.text
          font.family: Type.body.family
          font.pixelSize: Type.body.size
          font.features: Type.features
          lineHeightMode: Text.FixedHeight
          lineHeight: Type.body.lineHeight
          wrapMode: Text.Wrap
        }
      }

      // Audio: the line icon over the moment bar.
      Icon {
        anchors.centerIn: parent
        anchors.verticalCenterOffset: -Tokens.px(8)
        visible: root.showAudio
        name: "audio-lines"
        size: Tokens.px(32)
        color: Tokens.textTertiary
      }

      MomentBar {
        visible: root.showAudio || root.ptype === "video"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Tokens.px(12)
        onImage: root.ptype === "video"
        start: root.preview && root.preview.start ? root.preview.start : 0
        end: root.preview && root.preview.end ? root.preview.end : 0
        duration: root.preview && root.preview.duration ? root.preview.duration : 1
      }

      // Waiting for the preview: nothing for 150 ms, then a skeleton (never a centred copy of the row).
      Skeleton {
        x: Tokens.px(12)
        y: Tokens.px(12)
        width: parent.width - Tokens.px(24)
        visible: !root.hasPreview && !root.reasonOnly
        active: visible
      }

      // No preview for this file: say why, quietly.
      Column {
        anchors.centerIn: parent
        width: parent.width - Tokens.px(32)
        visible: root.reasonOnly || (root.showPicture && pic.status === Image.Error && !root.picturePath())
        spacing: Tokens.px(6)
        Icon {
          anchors.horizontalCenter: parent.horizontalCenter
          name: "eye-off"
          size: Tokens.rowIconSize
          color: Tokens.textTertiary
        }
        Text {
          width: parent.width
          horizontalAlignment: Text.AlignHCenter
          text: root.row && root.row.reason ? root.row.reason : "No preview for this file"
          wrapMode: Text.WordWrap
          color: Tokens.textSecondary
          font.family: Type.caption.family
          font.pixelSize: Type.caption.size
          font.features: Type.features
        }
      }
    }

    PropGrid {
      id: props
      width: parent.width
      items: root.props
    }
  }

  // A row the daemon can't preview: its reason, no skeleton.
  readonly property bool reasonOnly: !root.hasPreview && !!(root.row && root.row.reason) && !root.ptype

  function scrollCodeToFocus() {
    if (!root.showCode || !codeView.count)
      return
    var want = root.focusLine
    if (want <= 0) {
      codeView.positionViewAtBeginning()
      return
    }
    for (var i = 0; i < codeView.count; i++) {
      var it = root.codeLines[i]
      var n = it && it.n ? Number(it.n) : i + 1
      if (n === want) {
        codeView.positionViewAtIndex(Math.max(0, i - 2), ListView.Beginning)
        return
      }
    }
  }

  onPtypeChanged: Qt.callLater(scrollCodeToFocus)
  onFocusLineChanged: Qt.callLater(scrollCodeToFocus)
}
