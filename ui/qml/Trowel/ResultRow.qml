import QtQuick
import "Fmt.js" as Fmt

// A file result (05-views-trowel → Search, Rows → File): a 20 px kind icon or thumbnail, the file name (middle
// ellipsis) with the query's words as marks (semibold), the folder or the matched passage under it in 12/16
// `textSecondary`, and on the right where in the file it matched and when it was modified. The marks are the
// row's found words (the «» in its excerpt) unless `query` is set.
Rectangle {
  id: root
  property var row: ({})
  property bool selected: false
  property string thumbFile: ""
  // The query as typed: its words are marked in the name.
  property string query: ""
  property real now: Date.now() / 1000
  signal clicked
  signal opened
  implicitHeight: Tokens.richRowHeight
  implicitWidth: Tokens.listWidth
  radius: Tokens.radiusMd
  color: selected ? Tokens.selected : (rowMouse.containsMouse ? Tokens.surface2 : "transparent")
  opacity: row && row.weak ? 0.85 : 1

  readonly property string name: (root.row && (root.row.title || root.row.name)) ? (root.row.title || root.row.name) : ""
  readonly property var raw: root.row && root.row.raw ? root.row.raw : ({})
  readonly property string dateText: root.raw.modified ? Fmt.day(root.raw.modified, root.now) : ""
  readonly property string kindIcon: ({
      "image": "image",
      "screenshot": "image",
      "pdf": "file-text",
      "doc": "file-text",
      "video": "video",
      "audio": "music",
      "code": "file-code"
    })[root.row && root.row.kind ? root.row.kind : ""] || "file"

  // The name with the query's words (two letters or more) in semibold; "" when nothing matches.
  readonly property string markedName: {
    var found = []
    var re = /«([^»]+)»/g
    var m
    var excerpt = root.row && root.row.excerpt ? String(root.row.excerpt) : ""
    while ((m = re.exec(excerpt)) !== null)
      found.push(m[1])
    var source = root.query.length ? root.query : found.join(" ")
    var words = String(source).replace(/^\s*code:\s*/i, "").toLowerCase().split(/[\s.,;:!?"'()\[\]{}<>\/\\|@#$%^&*+=~`_-]+/).filter(function (w) {
      return w.length >= 2
    })
    if (!words.length || !root.name.length)
      return ""
    var lower = root.name.toLowerCase()
    var spans = []
    for (var w = 0; w < words.length; w++) {
      var at = lower.indexOf(words[w])
      while (at >= 0 && spans.length < 20) {
        spans.push([at, at + words[w].length])
        at = lower.indexOf(words[w], at + words[w].length)
      }
    }
    if (!spans.length)
      return ""
    spans.sort(function (a, b) {
      return a[0] - b[0]
    })
    var out = ""
    var pos = 0
    for (var i = 0; i < spans.length; i++) {
      if (spans[i][0] < pos)
        continue
      out += Fmt.escapeHtml(root.name.substring(pos, spans[i][0])) + "<span style=\"font-weight:600\">" + Fmt.escapeHtml(root.name.substring(spans[i][0], spans[i][1])) + "</span>"
      pos = spans[i][1]
    }
    return out + Fmt.escapeHtml(root.name.substring(pos))
  }

  Item {
    id: lead
    anchors.left: parent.left
    anchors.leftMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    width: Tokens.rowIconSize
    height: Tokens.rowIconSize
    Icon {
      anchors.centerIn: parent
      visible: thumbImg.status !== Image.Ready
      name: root.kindIcon
      color: root.selected ? Tokens.text : Tokens.textSecondary
    }
    Image {
      id: thumbImg
      anchors.fill: parent
      source: root.thumbFile.length ? "file://" + root.thumbFile : ""
      sourceSize.width: Tokens.rowIconSize * 2
      sourceSize.height: Tokens.rowIconSize * 2
      asynchronous: true
      cache: true
      fillMode: Image.PreserveAspectCrop
      visible: status === Image.Ready
    }
  }

  Column {
    anchors.left: lead.right
    anchors.leftMargin: 10
    anchors.right: side.left
    anchors.rightMargin: 8
    anchors.verticalCenter: parent.verticalCenter
    spacing: 0

    Item {
      width: parent.width
      height: Type.rowTitle.lineHeight
      Text {
        id: plainTitle
        width: parent.width
        anchors.verticalCenter: parent.verticalCenter
        visible: !richTitle.visible
        text: root.name
        textFormat: Text.PlainText
        elide: Text.ElideMiddle
        color: Tokens.text
        font.family: Type.rowTitle.family
        font.pixelSize: Type.rowTitle.size
        font.weight: Type.rowTitle.weight
        font.features: Type.features
      }
      // Marks only when the whole name fits: rich text can't elide in the middle.
      Text {
        id: richTitle
        anchors.verticalCenter: parent.verticalCenter
        visible: root.markedName.length > 0 && plainTitle.implicitWidth <= parent.width
        text: root.markedName
        textFormat: Text.RichText
        color: Tokens.text
        font.family: Type.rowTitle.family
        font.pixelSize: Type.rowTitle.size
        font.weight: Font.Normal
        font.features: Type.features
      }
    }

    Text {
      width: parent.width
      visible: text.trim().length > 0
      text: {
        var r = root.row || {}
        if (r.excerpt && r.matched_words && r.kind !== "code")
          return String(r.excerpt).replace(/«/g, "").replace(/»/g, "").replace(/\s+/g, " ")
        return r.folder || r.reason || ""
      }
      textFormat: Text.PlainText
      color: Tokens.textSecondary
      font.family: (root.row && root.row.kind === "code") ? Type.mono : Type.sans
      font.pixelSize: Type.caption.size
      font.features: (root.row && root.row.kind === "code") ? ({}) : Type.features
      elide: Text.ElideRight
    }
  }

  Row {
    id: side
    anchors.right: parent.right
    anchors.rightMargin: 10
    anchors.verticalCenter: parent.verticalCenter
    spacing: 6
    PlaceBadge {
      id: place
      anchors.verticalCenter: parent.verticalCenter
      text: (root.row && root.row.place) ? root.row.place : ""
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      visible: text.length > 0
      text: root.dateText
      color: Tokens.textSecondary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: {
        "tnum": 1
      }
    }
  }

  MouseArea {
    id: rowMouse
    anchors.fill: parent
    hoverEnabled: true
    onClicked: root.clicked()
    onDoubleClicked: root.opened()
  }
}
