import QtQuick
import QtQuick.Controls
import Quickshell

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
  property bool streaming: false
  property string streamError: ""
  signal escaped

  readonly property string kind: root.preview ? root.preview.type : ""
  readonly property alias form: extForm

  onRowChanged: {
    root.preview = null
    root.streamText = ""
    root.streaming = false
    root.streamError = ""
    askTimer.restart()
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
      if (msg.preview.type === "text") {
        root.streamText = msg.preview.initial || ""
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
      if (msg.error) {
        root.streamError = msg.error
        root.streaming = false
      } else if (msg.done)
        root.streaming = false
    }
  }

  // The row itself, until a preview arrives.
  Column {
    visible: root.preview === null && root.row !== null
    anchors.centerIn: parent
    width: parent.width - 48
    spacing: 6
    Text {
      width: parent.width
      horizontalAlignment: Text.AlignHCenter
      text: root.row ? root.row.title : ""
      color: Theme.foreground
      font.family: Theme.fontFamily
      font.pixelSize: Theme.emptyTitleSize
      font.weight: Font.DemiBold
      wrapMode: Text.WordWrap
    }
    Text {
      width: parent.width
      horizontalAlignment: Text.AlignHCenter
      visible: text.length > 0
      text: root.row ? root.row.subtitle : ""
      color: Theme.secondary
      font.family: Theme.fontFamily
      font.pixelSize: Theme.captionSize
      wrapMode: Text.WordWrap
    }
  }

  // Markdown, and a streamed answer: selectable text in a scroller that follows the stream unless the
  // reader scrolled up. Phase 14: a markdown preview may open with a `title` and a `properties` block
  // (label / value rows, a value with a `tone` is drawn as a capsule), then the text.
  Flickable {
    id: flick
    visible: root.kind === "markdown" || root.kind === "text"
    anchors.fill: parent
    anchors.margins: 20
    anchors.bottomMargin: root.kind === "markdown" && root.preview && root.preview.footer ? 40 : 18
    contentHeight: content.implicitHeight
    clip: true
    property bool follow: true
    onMovingChanged: if (moving) follow = atYEnd
    onContentHeightChanged: if (follow && root.kind === "text") contentY = Math.max(0, contentHeight - height)
    Column {
      id: content
      width: flick.width
      spacing: 14
      Text {
        visible: root.kind === "markdown" && !!root.preview && !!root.preview.title
        width: parent.width
        text: root.preview && root.preview.title ? root.preview.title : ""
        wrapMode: Text.WordWrap
        color: Theme.foreground
        font.family: Theme.fontFamily
        font.pixelSize: Math.round(Theme.rowTitleSize * 1.35)
        font.weight: Font.DemiBold
      }
      // The properties, as a plain object so the rows below can share them.
      QtObject {
        id: props
        readonly property var items: root.kind === "markdown" && root.preview && root.preview.properties ? root.preview.properties : []
      }
      Column {
        id: propRows
        visible: props.items.length > 0
        width: parent.width
        spacing: 9
        Repeater {
          model: props.items
          delegate: Item {
            id: propRow
            required property var modelData
            width: propRows.width
            height: Math.max(valueRow.implicitHeight, labelText.implicitHeight)
            Text {
              id: labelText
              width: 84
              text: propRow.modelData.label
              color: Theme.secondary
              font.family: Theme.fontFamily
              font.pixelSize: Theme.captionSize
              anchors.verticalCenter: parent.verticalCenter
            }
            Row {
              id: valueRow
              anchors.left: labelText.right
              anchors.leftMargin: 10
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              spacing: 6
              AccessoryChip {
                visible: !!propRow.modelData.tone
                text: propRow.modelData.value
                tone: propRow.modelData.tone || ""
                anchors.verticalCenter: parent.verticalCenter
              }
              Text {
                visible: !propRow.modelData.tone
                width: Math.min(implicitWidth, valueRow.width)
                text: propRow.modelData.value
                elide: Text.ElideRight
                color: Theme.foreground
                font.family: Theme.fontFamily
                font.pixelSize: Theme.rowTitleSize
                anchors.verticalCenter: parent.verticalCenter
              }
              Text {
                visible: !!propRow.modelData.note
                text: propRow.modelData.note || ""
                color: Theme.secondary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.captionSize
                anchors.verticalCenter: parent.verticalCenter
              }
            }
          }
        }
      }
      Rectangle {
        visible: props.items.length > 0 && root.kind === "markdown" && !!root.preview && !!root.preview.markdown
        width: parent.width
        height: Theme.hairlineWidth()
        color: Theme.hairline
      }
      TextEdit {
        id: body
        visible: root.kind === "text" || (!!root.preview && !!root.preview.markdown)
        width: flick.width
        readOnly: true
        selectByMouse: true
        wrapMode: TextEdit.Wrap
        textFormat: root.kind === "markdown" ? TextEdit.MarkdownText : TextEdit.PlainText
        text: root.kind === "markdown" ? (root.preview.markdown || "") : (root.streamText + (root.streaming ? "▍" : ""))
        color: Theme.foreground
        selectedTextColor: Theme.background
        selectionColor: Theme.accent
        font.family: Theme.fontFamily
        font.pixelSize: Theme.rowTitleSize
        onLinkActivated: function (link) {
          Qt.openUrlExternally(link)
        }
      }
    }
  }

  Row {
    visible: root.kind === "text" && root.streamError.length > 0
    anchors.left: parent.left
    anchors.bottom: parent.bottom
    anchors.margins: 18
    spacing: 10
    Text {
      text: root.streamError
      color: Theme.urgentText
      font.pixelSize: Theme.captionSize
    }
    Text {
      text: "Retry"
      color: Theme.accentText
      font.pixelSize: Theme.captionSize
      MouseArea {
        anchors.fill: parent
        onClicked: root.client.extRun(root.row.extId, root.row.itemId, "retry", root.session, null)
      }
    }
  }

  Text {
    visible: root.kind === "markdown" && !!root.preview && !!root.preview.footer
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    anchors.margins: 14
    elide: Text.ElideRight
    text: root.preview && root.preview.footer ? root.preview.footer : ""
    color: Theme.secondary
    font.pixelSize: Theme.captionSize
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
    anchors.margins: 18
    fillMode: Image.PreserveAspectFit
    asynchronous: true
    source: root.kind === "image" && root.preview.file ? "file://" + root.preview.file : ""
  }
}
