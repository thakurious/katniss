import QtQuick
import "Katniss"

// Quick Look (UI-DESIGN §7; design system: Katniss views → Quick Look): its own 1200 × 800 window with the panel's
// tokens. A 44 px title bar (the file's name, where the match is as a tag, "Esc closes"), then the preview fitted on
// `window`. ← / → show the previous / next result (`step`), Space or Esc closes, Ctrl ↵ reveals the file in the file
// manager, Ctrl C copies its path. Phase 17.Q round 2 (design system → Keyboard): ↵ opens the file (the result's primary)
// and closes, Ctrl W closes from here too; every other global key does nothing (no list, no actions, no scopes).
Item {
  id: root
  required property var client
  property var row: ({})
  property var preview: ({})
  // How many results there are and which one this is, for "3 of 12" (0: unknown).
  property int position: 0
  property int total: 0
  signal closed
  // ← (-1) / → (+1): the owner moves the search's selection and hands the new row and preview back.
  signal step(int by)
  focus: true

  readonly property string name: (root.row && (root.row.name || root.row.title)) ? (root.row.name || root.row.title) : "Quick Look"

  Keys.onPressed: function (event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    if (event.key === Qt.Key_Escape || (event.key === Qt.Key_Space && !ctrl)) {
      root.closed()
    } else if (event.key === Qt.Key_Left && !ctrl) {
      root.step(-1)
    } else if (event.key === Qt.Key_Right && !ctrl) {
      root.step(1)
    } else if (ctrl && event.key === Qt.Key_W) {
      root.closed()
    } else if (!ctrl && !(event.modifiers & Qt.ShiftModifier) && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
      root.client.openRow(root.row)
      root.closed()
    } else if (ctrl && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
      root.client.revealRow(root.row)
    } else if (ctrl && !(event.modifiers & Qt.ShiftModifier) && event.key === Qt.Key_C) {
      root.client.copyPath(root.row)
    } else {
      return
    }
    event.accepted = true
  }

  Rectangle {
    anchors.fill: parent
    color: Tokens.window
  }

  // Title bar
  Item {
    id: bar
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    height: Tokens.px(44)

    Row {
      anchors.left: parent.left
      anchors.leftMargin: Tokens.space4
      anchors.right: hints.left
      anchors.rightMargin: Tokens.space4
      anchors.verticalCenter: parent.verticalCenter
      spacing: Tokens.space2
      Text {
        id: title
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, parent.width - (place.visible ? place.width + 8 : 0) - (count.visible ? count.width + 8 : 0))
        text: root.name
        elide: Text.ElideMiddle
        color: Tokens.text
        font.family: Type.sans
        font.pixelSize: Type.rowTitle.size
        font.weight: Font.DemiBold
        font.features: Type.features
      }
      PlaceBadge {
        id: place
        anchors.verticalCenter: parent.verticalCenter
        text: (root.row && root.row.place) ? root.row.place : ""
      }
      Text {
        id: count
        visible: root.total > 1 && root.position > 0
        anchors.verticalCenter: parent.verticalCenter
        text: root.position + " of " + root.total
        color: Tokens.textTertiary
        font.family: Type.sans
        font.pixelSize: Type.caption.size
        font.features: {
          "tnum": 1
        }
      }
    }

    Row {
      id: hints
      anchors.right: parent.right
      anchors.rightMargin: Tokens.space4
      anchors.verticalCenter: parent.verticalCenter
      spacing: Tokens.space2
      Keycap {
        anchors.verticalCenter: parent.verticalCenter
        visible: root.total > 1
        label: "←"
      }
      Keycap {
        anchors.verticalCenter: parent.verticalCenter
        visible: root.total > 1
        label: "→"
      }
      Item {
        visible: root.total > 1
        width: 4
        height: 1
      }
      Keycap {
        anchors.verticalCenter: parent.verticalCenter
        label: "esc"
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: "closes"
        color: Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.caption)
      }
    }

    Rectangle {
      anchors.bottom: parent.bottom
      width: parent.width
      height: 1
      color: Tokens.border
    }
  }

  PreviewPane {
    anchors.top: bar.bottom
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    anchors.margins: Tokens.space4
    preview: root.preview
    row: root.row
  }
}
