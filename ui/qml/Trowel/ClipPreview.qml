pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "DeskModel.js" as DeskModel
import "Fmt.js" as Fmt
import "ProseModel.js" as PM

// The Clipboard detail by kind (05-views-trowel → Clipboard history, Detail): text (Prose when it looks like
// Markdown, `body` otherwise), code in a mono code block, a link (domain, URL, Open), a colour (swatch, HEX / RGB / HSL
// rows, each copied by a click), an image (fitted), files (a list), HTML (its text and a "Has formatting" tag).
// Properties at the bottom: Source, Copied, Size or Characters; a one-time code shows its countdown.
// `content` is the `clip_get` reply.
Item {
  id: root
  property var row: ({})
  property var content: ({})
  property real now: Date.now() / 1000
  signal openLink(string url)
  signal copyText(string text)
  clip: true

  readonly property string kind: (row && row.kind) ? row.kind : ""
  readonly property bool loaded: !!(content && content.row && row && content.row.id === row.clipId)
  readonly property string text: loaded && content.text ? String(content.text) : ""
  readonly property var image: loaded && content.image ? content.image : null
  readonly property var files: loaded && content.files ? content.files : []
  readonly property var raw: (root.row && root.row.raw) ? root.row.raw : ({})
  readonly property bool flexible: root.kind === "text" || root.kind === "code" || root.kind === "html" || root.kind === "image"
  // Lines that start like Markdown: a heading, a list item, a fence, a quote, a table.
  readonly property bool markdown: root.kind === "text" && /(^|\n)\s{0,3}(#{1,6}\s|[-*+]\s|\d{1,3}[.)]\s|```|>\s|\|.*\|)/.test(root.text)

  // A one-time code (D38) leaves history by itself: tick while it shows.
  property real tick: Date.now() / 1000
  Timer {
    interval: 1000
    repeat: true
    running: root.visible && !!(root.row && root.row.expiresAt)
    onTriggered: root.tick = Date.now() / 1000
  }

  function pathText(p) {
    return typeof p === "string" ? p : (p && p.display ? p.display : "")
  }

  function fileUrl(path) {
    var parts = String(path).split("/")
    for (var i = 0; i < parts.length; i++)
      parts[i] = encodeURIComponent(parts[i])
    return "file://" + parts.join("/")
  }

  // #RRGGBB[AA] → the HEX, rgb() and hsl() forms.
  function colorForms(hex) {
    var h = String(hex || "").replace("#", "")
    if (h.length < 6)
      return []
    var r = parseInt(h.substr(0, 2), 16), g = parseInt(h.substr(2, 2), 16), b = parseInt(h.substr(4, 2), 16)
    var R = r / 255, G = g / 255, B = b / 255
    var max = Math.max(R, G, B), min = Math.min(R, G, B), l = (max + min) / 2
    var s = 0, hue = 0
    if (max !== min) {
      var d = max - min
      s = l > 0.5 ? d / (2 - max - min) : d / (max + min)
      if (max === R)
        hue = (G - B) / d + (G < B ? 6 : 0)
      else if (max === G)
        hue = (B - R) / d + 2
      else
        hue = (R - G) / d + 4
      hue *= 60
    }
    return ["#" + h.toUpperCase(), "rgb(" + r + ", " + g + ", " + b + ")", "hsl(" + Math.round(hue) + ", " + Math.round(s * 100) + "%, " + Math.round(l * 100) + "%)"]
  }

  readonly property var props: {
    var r = root.raw
    var out = []
    if (root.row && root.row.expiresAt) {
      var left = Math.max(0, Math.round(root.row.expiresAt - root.tick))
      out.push({
        "label": "One-time code",
        "value": "Deletes itself in " + Math.floor(left / 60) + ":" + (left % 60 < 10 ? "0" : "") + (left % 60),
        "tone": "warning"
      })
    }
    out.push({
      "label": "Source",
      "value": r.source_app || ""
    }, {
      "label": "Copied",
      "value": r.last_used ? Fmt.dayTime(r.last_used, root.now) : "",
      "note": r.uses > 1 ? r.uses + " uses" : ""
    })
    if (root.image && root.image.w)
      out.push({
        "label": "Dimensions",
        "value": root.image.w + " × " + root.image.h
      })
    if (root.kind === "files")
      out.push({
        "label": "Files",
        "value": String(root.files.length || r.files || "")
      })
    if ((root.kind === "text" || root.kind === "code" || root.kind === "link") && root.text.length)
      out.push({
        "label": "Characters",
        "value": Fmt.count(root.text.length, "character", "characters").replace(/ characters?$/, "")
      })
    else if (r.bytes)
      out.push({
        "label": "Size",
        "value": DeskModel.bytes(r.bytes)
      })
    return out
  }

  component Scroller: ScrollBar {
    id: bar
    policy: ScrollBar.AsNeeded
    visible: bar.size < 1
    implicitWidth: Tokens.px(8)
    padding: 2
    contentItem: Rectangle {
      implicitWidth: Tokens.px(4)
      radius: width / 2
      color: Tokens.borderStrong
      opacity: bar.active || bar.hovered ? 1 : 0.45
    }
    background: Item {}
  }

  component BodyText: Text {
    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
    textFormat: Text.PlainText
    color: Tokens.text
    font.family: Type.body.family
    font.pixelSize: Type.body.size
    font.features: Type.features
    lineHeightMode: Text.FixedHeight
    lineHeight: Type.body.lineHeight
  }

  // The card's content area (`.tw-detail-scroll`: 16 × 20 inside the card ViewBase draws).
  Item {
    id: frame
    x: 4 + Tokens.px(20)
    y: 6 + Tokens.px(16)
    width: root.width - 10 - Tokens.px(40)
    height: root.height - 12 - Tokens.px(32)
    visible: !!(root.row && root.row.clipId)

    // ---- The clip, above the properties. ----
    Item {
      id: body
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.bottom: rule.top
      anchors.bottomMargin: Tokens.px(12)

      // Text and HTML: the words, scrollable; Markdown-looking text through Prose.
      Flickable {
        id: textFlick
        anchors.fill: parent
        visible: (root.kind === "text" || root.kind === "html") && root.loaded
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        contentWidth: width
        contentHeight: textCol.implicitHeight
        ScrollBar.vertical: Scroller {}
        Column {
          id: textCol
          width: textFlick.width - Tokens.px(8)
          spacing: Tokens.px(8)
          AccessoryChip {
            visible: root.kind === "html"
            text: "Has formatting"
          }
          Prose {
            visible: root.markdown
            width: parent.width
            blocks: root.markdown ? PM.parse(root.text.length > 20000 ? root.text.substring(0, 20000) : root.text) : []
          }
          BodyText {
            visible: !root.markdown
            width: parent.width
            text: root.text.length > 20000 ? root.text.substring(0, 20000) + "…" : root.text
          }
        }
      }

      // Code: a code block (`.tw-codeblock`), mono 12/18, scrollable.
      Rectangle {
        anchors.fill: parent
        visible: root.kind === "code" && root.loaded
        radius: Tokens.radiusSm
        color: Tokens.window
        border.width: 1
        border.color: Tokens.border
        clip: true
        Flickable {
          id: codeFlick
          anchors.fill: parent
          anchors.margins: 1
          clip: true
          boundsBehavior: Flickable.StopAtBounds
          contentWidth: width
          contentHeight: codeText.height + Tokens.px(20)
          ScrollBar.vertical: Scroller {}
          Text {
            id: codeText
            x: Tokens.px(12)
            y: Tokens.px(10)
            width: codeFlick.width - Tokens.px(24)
            text: root.text.length > 20000 ? root.text.substring(0, 20000) + "…" : root.text
            textFormat: Text.PlainText
            wrapMode: Text.WrapAnywhere
            color: Tokens.text
            font.family: Type.code.family
            font.pixelSize: Type.code.size
            lineHeightMode: Text.FixedHeight
            lineHeight: Type.code.lineHeight
          }
        }
      }

      // A link: its domain as the title, the URL, and Open.
      Column {
        width: parent.width
        visible: root.kind === "link"
        spacing: Tokens.px(12)
        DetailHead {
          width: parent.width
          title: (root.row && root.row.domain) ? root.row.domain : "Link"
        }
        Text {
          width: parent.width
          text: root.text.trim() || (root.row && root.row.title ? root.row.title : "")
          textFormat: Text.PlainText
          wrapMode: Text.WrapAnywhere
          maximumLineCount: 6
          elide: Text.ElideRight
          color: Tokens.accentText
          font.family: Type.code.family
          font.pixelSize: Type.code.size
          lineHeightMode: Text.FixedHeight
          lineHeight: Type.code.lineHeight
        }
        Rectangle {
          width: openRow.implicitWidth + Tokens.px(20)
          height: Tokens.controlHeight
          radius: Tokens.radiusSm
          color: openMouse.containsMouse ? Tokens.selected : Tokens.surface2
          border.width: 1
          border.color: Tokens.borderStrong
          Row {
            id: openRow
            anchors.centerIn: parent
            spacing: 6
            Icon {
              anchors.verticalCenter: parent.verticalCenter
              name: "external-link"
              size: Tokens.px(14)
              color: Tokens.textSecondary
            }
            Text {
              anchors.verticalCenter: parent.verticalCenter
              text: "Open in browser"
              color: Tokens.text
              font.family: Type.label.family
              font.pixelSize: Type.label.size
              font.weight: Type.label.weight
              font.features: Type.features
            }
          }
          MouseArea {
            id: openMouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: root.openLink(root.text.trim())
          }
        }
      }

      // A colour: the swatch, then one row per form; a click copies it.
      Column {
        width: parent.width
        visible: root.kind === "color"
        spacing: Tokens.px(12)
        Rectangle {
          width: Tokens.px(64)
          height: width
          radius: Tokens.radiusMd
          color: (root.row && root.row.color) ? root.row.color : "transparent"
          border.width: 1
          border.color: Tokens.border
        }
        Column {
          width: parent.width
          spacing: 0
          Repeater {
            model: root.colorForms(root.row ? root.row.color : "")
            delegate: Rectangle {
              id: form
              required property var modelData
              required property int index
              width: parent ? parent.width : 0
              height: Tokens.px(32)
              radius: Tokens.radiusSm
              color: formMouse.containsMouse ? Tokens.surface2 : "transparent"
              Text {
                x: Tokens.px(8)
                anchors.verticalCenter: parent.verticalCenter
                width: Tokens.px(48)
                text: ["HEX", "RGB", "HSL"][form.index]
                color: Tokens.textSecondary
                font.family: Type.label.family
                font.pixelSize: Type.label.size
                font.weight: Type.label.weight
                font.features: Type.features
              }
              Text {
                x: Tokens.px(8) + Tokens.px(56)
                anchors.verticalCenter: parent.verticalCenter
                text: form.modelData
                color: Tokens.text
                font.family: Type.code.family
                font.pixelSize: Type.code.size
              }
              Icon {
                anchors.right: parent.right
                anchors.rightMargin: Tokens.px(8)
                anchors.verticalCenter: parent.verticalCenter
                name: "copy"
                size: Tokens.px(14)
                color: formMouse.containsMouse ? Tokens.textSecondary : Tokens.textTertiary
              }
              MouseArea {
                id: formMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.copyText(form.modelData)
              }
            }
          }
        }
      }

      // An image, fitted.
      Image {
        id: pic
        anchors.fill: parent
        visible: root.kind === "image"
        source: root.image ? root.fileUrl(root.pathText(root.image.file)) : ""
        fillMode: Image.PreserveAspectFit
        horizontalAlignment: Image.AlignHCenter
        verticalAlignment: Image.AlignVCenter
        asynchronous: true
        cache: false
        sourceSize.width: Math.max(Math.round(width), 132)
        sourceSize.height: Math.max(Math.round(height), 132)
      }
      Rectangle {
        anchors.fill: parent
        visible: root.kind === "image" && pic.status !== Image.Ready
        radius: Tokens.radiusSm
        color: Tokens.surface2
        Icon {
          anchors.centerIn: parent
          name: "image"
          size: Tokens.px(24)
          color: Tokens.textTertiary
        }
      }

      // Files: one row each, the name and its folder inline.
      ListView {
        anchors.fill: parent
        visible: root.kind === "files"
        clip: true
        model: root.files
        boundsBehavior: Flickable.StopAtBounds
        delegate: Item {
          id: fileRow
          required property var modelData
          readonly property string path: root.pathText(modelData)
          width: ListView.view ? ListView.view.width : 0
          height: Tokens.px(32)
          Icon {
            id: fileIcon
            anchors.verticalCenter: parent.verticalCenter
            name: /\.(png|jpe?g|webp|gif|bmp|tiff?|heic|avif)$/i.test(fileRow.path) ? "file-image" : (/\.pdf$/i.test(fileRow.path) ? "file-text" : "file")
            color: Tokens.textSecondary
          }
          Text {
            id: fileName
            anchors.left: fileIcon.right
            anchors.leftMargin: Tokens.px(10)
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, fileRow.width - x)
            text: fileRow.path.split("/").pop()
            elide: Text.ElideMiddle
            color: Tokens.text
            font.family: Type.rowTitle.family
            font.pixelSize: Type.rowTitle.size
            font.weight: Type.rowTitle.weight
            font.features: Type.features
          }
          Text {
            anchors.left: fileName.right
            anchors.leftMargin: Tokens.px(8)
            anchors.right: parent.right
            anchors.baseline: fileName.baseline
            text: fileRow.path.replace(/\/[^\/]*$/, "") || "/"
            elide: Text.ElideMiddle
            color: Tokens.textSecondary
            font.family: Type.body.family
            font.pixelSize: Type.body.size
            font.features: Type.features
          }
        }
      }

      // Waiting for `clip_get`: nothing for 150 ms, then a skeleton.
      Skeleton {
        width: parent.width
        visible: !root.loaded && root.flexible && root.kind !== "image"
        active: visible
      }
    }

    Rectangle {
      id: rule
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.bottom: propGrid.top
      anchors.bottomMargin: Tokens.px(12)
      height: 1
      color: Tokens.border
    }

    PropGrid {
      id: propGrid
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.bottom: parent.bottom
      items: root.props
    }
  }
}
