pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "ProseModel.js" as PM

// An extension row's right pane (EXTENSIONS.md): asks the extension for the row's preview when the
// selection settles (60 ms), then draws what comes back: markdown, a streamed text answer, a form
// or an image. Until then it shows the row itself.
Item {
  id: root
  required property var client
  // The row on screen: {extId, itemId, title, subtitle}, or null.
  property var row: null
  property int session: 0
  property var preview: null
  property string streamText: ""
  // troweld's blocks for the stream so far (contract 17.D), or null: then streamText is parsed here.
  property var streamBlocks: null
  property bool streaming: false
  property string streamError: ""
  signal escaped

  readonly property string kind: root.preview ? root.preview.type : ""
  readonly property alias form: extForm
  // Phase 17.B: an action that opens a form (`opens: "form"`) was just run: the skeleton takes the form's shape.
  property bool expectForm: false
  property string shownKey: ""

  // The same row pushed again (the extension refreshed its list) keeps what is on screen and asks again: the pane
  // never blanks (design system → Principles, "Never jump"). A different row starts empty and shows the skeleton.
  onRowChanged: {
    var key = root.row ? root.row.extId + "\u0001" + root.row.itemId : ""
    if (key !== root.shownKey) {
      root.preview = null
      root.streamText = ""
      root.streamBlocks = null
      root.streaming = false
      root.streamError = ""
      root.expectForm = false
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
      if (!root.row || msg.ext !== root.row.extId)
        return
      root.preview = msg.preview
      root.expectForm = false
      if (msg.preview.type === "text") {
        root.streamText = msg.preview.initial || ""
        root.streamBlocks = null
        flick.follow = true
        root.streaming = true
        root.streamError = ""
      }
    }
    function onExtText(msg) {
      if (!root.preview || root.preview.type !== "text" || root.preview.stream_id !== msg.stream_id)
        return
      if (msg.replace !== null && msg.replace !== undefined)
        root.streamText = msg.replace
      else if (msg.delta)
        root.streamText += msg.delta
      root.streamBlocks = msg.blocks && msg.blocks.length !== undefined ? msg.blocks : null
      if (msg.error) {
        root.streamError = msg.error
        root.streaming = false
      } else if (msg.done)
        root.streaming = false
    }
  }

  // Until a preview arrives: a skeleton after 150 ms (component Loading), shaped like a form when one is coming.
  Skeleton {
    active: root.preview === null && root.row !== null
    visible: active
    form: root.expectForm
    x: root.cardLeft + Tokens.px(20)
    y: root.cardTop + Tokens.px(16)
    width: parent.width - root.cardLeft - root.cardRight - Tokens.px(40)
  }

  // Phase 17.D (design system → Content rendering): markdown and a streamed answer are drawn by Prose from blocks:
  // troweld's (`preview.blocks`, `ext_text.blocks`), else parsed here from the text, never by Qt's MarkdownText.
  // A markdown preview may open with a `title` and a `properties` grid (component Properties). The scroller
  // follows a stream unless the reader scrolled up.
  readonly property var proseBlocks: root.kind === "markdown" ? PM.blocksOf(root.preview.blocks, root.preview.markdown) : (root.kind === "text" ? PM.blocksOf(root.streamBlocks, root.streamText) : [])
  readonly property var properties: root.kind === "markdown" && root.preview.properties ? root.preview.properties : []
  readonly property bool hasFooter: root.kind === "markdown" && !!root.preview.footer
  // The detail card ViewBase draws under this pane (margins 6, left 4): text is padded 16 × 20 inside it.
  readonly property int cardTop: 6
  readonly property int cardLeft: 4
  readonly property int cardRight: 6

  // The design system's tag tones by the protocol's names (ok, warn, blue, muted, …).
  function toneName(t) {
    return ({
        "ok": "success",
        "warn": "warning",
        "blue": "info",
        "accent": "accent",
        "danger": "danger",
        "success": "success",
        "warning": "warning",
        "info": "info"
      })[t] || ""
  }

  FontMetrics {
    id: labelMetrics
    font.family: Type.label.family
    font.pixelSize: Type.label.size
    font.weight: Type.label.weight
  }

  Flickable {
    id: flick
    visible: root.kind === "markdown" || root.kind === "text"
    anchors.fill: parent
    anchors.topMargin: root.cardTop
    anchors.leftMargin: root.cardLeft
    anchors.rightMargin: root.cardRight
    anchors.bottomMargin: root.cardTop + (root.hasFooter ? Tokens.px(33) : 0)
    contentWidth: width
    contentHeight: content.implicitHeight + Tokens.px(32)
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
      x: Tokens.px(20)
      y: Tokens.px(16)
      width: flick.width - Tokens.px(40)
      spacing: Tokens.px(12)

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
          Text {
            visible: headSub.subtitle.length > 0
            width: Math.min(implicitWidth, headSub.width)
            height: Math.max(implicitHeight, Tokens.px(20))
            verticalAlignment: Text.AlignVCenter
            text: headSub.subtitle
            wrapMode: Text.Wrap
            color: Tokens.textSecondary
            font.family: Type.caption.family
            font.pixelSize: Type.caption.size
            font.features: Type.features
          }
          Repeater {
            model: headSub.tags
            delegate: AccessoryChip {
              required property var modelData
              text: modelData.text || ""
              tone: modelData.tone || ""
            }
          }
        }
      }

      // Properties: labels in a 96-128 px column, values that wrap (never elide), a tone drawn as a tag, a note after.
      Column {
        id: propRows
        visible: root.properties.length > 0
        width: parent.width
        spacing: Tokens.px(8)
        readonly property real labelWidth: {
          var w = 0
          for (var i = 0; i < root.properties.length; i++)
            w = Math.max(w, labelMetrics.advanceWidth(root.properties[i].label || ""))
          return Math.max(Tokens.px(96), Math.min(Tokens.px(128), Math.ceil(w) + Tokens.px(4)))
        }
        Repeater {
          model: root.properties
          delegate: Item {
            id: propRow
            required property var modelData
            readonly property string tone: root.toneName(propRow.modelData.tone || "")
            readonly property bool tagged: !!modelData.tone
            width: propRows.width
            height: Math.max(labelText.implicitHeight, valueFlow.implicitHeight)
            Text {
              id: labelText
              width: propRows.labelWidth
              text: propRow.modelData.label || ""
              // 12 px on the values' 13 px line: one pixel down puts both on one baseline.
              topPadding: Math.round(Type.body.size - Type.label.size)
              wrapMode: Text.Wrap
              color: Tokens.textSecondary
              font.family: Type.label.family
              font.pixelSize: Type.label.size
              font.weight: Type.label.weight
              font.features: Type.features
              lineHeightMode: Text.FixedHeight
              lineHeight: Type.body.lineHeight
            }
            Flow {
              id: valueFlow
              x: propRows.labelWidth + Tokens.px(12)
              width: propRow.width - x
              spacing: Tokens.px(6)
              // A tag: 20 px, the tone's soft fill and colour (component Accessory).
              Rectangle {
                visible: propRow.tagged
                width: Math.min(tagText.implicitWidth + Tokens.px(12), valueFlow.width)
                height: Type.body.lineHeight
                color: "transparent"
                Rectangle {
                  anchors.verticalCenter: parent.verticalCenter
                  width: parent.width
                  height: Tokens.px(20)
                  radius: Tokens.radiusXs
                  color: Tokens.toneSoft(propRow.tone)
                  Text {
                    id: tagText
                    anchors.centerIn: parent
                    width: Math.min(implicitWidth, valueFlow.width - Tokens.px(12))
                    elide: Text.ElideRight
                    text: propRow.modelData.value === undefined ? "" : String(propRow.modelData.value)
                    color: Tokens.tone(propRow.tone)
                    font.family: Type.sans
                    font.pixelSize: Tokens.px(11)
                    font.weight: Font.Medium
                    font.features: Type.features
                  }
                }
              }
              Text {
                visible: !propRow.tagged
                width: Math.min(implicitWidth, valueFlow.width)
                text: propRow.modelData.value === undefined ? "" : String(propRow.modelData.value)
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                color: Tokens.text
                font.family: Type.body.family
                font.pixelSize: Type.body.size
                font.features: Type.features
                lineHeightMode: Text.FixedHeight
                lineHeight: Type.body.lineHeight
              }
              Text {
                visible: !!propRow.modelData.note
                width: Math.min(implicitWidth, valueFlow.width)
                text: propRow.modelData.note || ""
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                color: Tokens.textSecondary
                font.family: Type.caption.family
                font.pixelSize: Type.caption.size
                font.features: Type.features
                lineHeightMode: Text.FixedHeight
                lineHeight: Type.body.lineHeight
              }
            }
          }
        }
      }

      Rectangle {
        visible: root.properties.length > 0 && root.proseBlocks.length > 0
        width: parent.width
        height: 1
        color: Tokens.border
      }

      Prose {
        id: prose
        width: parent.width
        blocks: root.proseBlocks
        caret: root.kind === "text" && root.streaming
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
              onTapped: root.client.extRun(root.row.extId, root.row.itemId, "retry", root.session, null)
            }
          }
        }
      }
    }
  }

  // The footer line (Phase 14), under a rule, outside the scroller.
  Rectangle {
    visible: root.hasFooter
    x: root.cardLeft + Tokens.px(20)
    width: parent.width - x - root.cardRight - Tokens.px(20)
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
    anchors.leftMargin: root.cardLeft + Tokens.px(20)
    anchors.rightMargin: root.cardRight + Tokens.px(20)
    anchors.bottomMargin: root.cardTop + Tokens.px(9)
    elide: Text.ElideRight
    text: root.hasFooter ? root.preview.footer : ""
    color: Tokens.textSecondary
    font.family: Type.caption.family
    font.pixelSize: Type.caption.size
    font.features: Type.features
  }

  ExtForm {
    id: extForm
    visible: root.kind === "form"
    anchors.fill: parent
    form: root.kind === "form" ? root.preview : ({})
    onSubmit: function (actionId, values) {
      root.client.extRun(root.row.extId, root.row.itemId, actionId, root.session, values)
    }
    onEscaped: root.escaped()
  }

  Image {
    visible: root.kind === "image"
    anchors.fill: parent
    anchors.topMargin: root.cardTop + Tokens.px(16)
    anchors.bottomMargin: root.cardTop + Tokens.px(16)
    anchors.leftMargin: root.cardLeft + Tokens.px(20)
    anchors.rightMargin: root.cardRight + Tokens.px(20)
    fillMode: Image.PreserveAspectFit
    asynchronous: true
    source: root.kind === "image" && root.preview.file ? "file://" + root.preview.file : ""
  }
}
