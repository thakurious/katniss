import QtQuick

// Phase 17.B (component ConfirmSheet): asks before something that cannot be undone. Covers the panel with the scrim;
// ↵ confirms, Esc cancels (the panel routes keys here while it is open). `ask(spec, onConfirm)` with
// spec = {title, message, confirm_label, destructive}.
Item {
  id: root
  property var spec: ({})
  property var onConfirm: null
  readonly property bool open: visible
  visible: false
  signal finished

  function ask(s, fn) {
    root.spec = s || {}
    root.onConfirm = fn
    root.visible = true
    scrim.opacity = 0
    sheet.opacity = 0
    sheet.scale = 0.96
    appear.restart()
  }
  function cancel() {
    root.visible = false
    root.onConfirm = null
    root.finished()
  }
  function confirm() {
    var fn = root.onConfirm
    root.visible = false
    root.onConfirm = null
    root.finished()
    if (fn)
      fn()
  }

  Rectangle {
    id: scrim
    anchors.fill: parent
    color: Qt.rgba(Tokens.scrim.r, Tokens.scrim.g, Tokens.scrim.b, 0.6)
    MouseArea {
      anchors.fill: parent
      onClicked: root.cancel()
    }
  }
  ParallelAnimation {
    id: appear
    NumberAnimation { target: scrim; property: "opacity"; to: 1; duration: Motion.slow; easing.type: Easing.Bezier; easing.bezierCurve: Motion.easeOut }
    NumberAnimation { target: sheet; property: "opacity"; to: 1; duration: Motion.slow; easing.type: Easing.Bezier; easing.bezierCurve: Motion.easeOut }
    NumberAnimation { target: sheet; property: "scale"; to: 1; duration: Motion.slow; easing.type: Easing.Bezier; easing.bezierCurve: Motion.easeOut }
  }

  Rectangle {
    id: sheet
    anchors.centerIn: parent
    width: Tokens.px(360)
    height: body.implicitHeight + 40
    radius: Tokens.radiusLg
    color: Tokens.raised
    border.width: 1
    border.color: Tokens.border
    MouseArea {
      anchors.fill: parent
    }
    Column {
      id: body
      x: 20
      y: 20
      width: parent.width - 40
      spacing: 8
      Rectangle {
        visible: root.spec.destructive !== false
        width: Tokens.px(32)
        height: width
        radius: Tokens.radiusMd
        color: Tokens.dangerSoft
        Icon {
          anchors.centerIn: parent
          name: "trash-2"
          color: Tokens.danger
        }
      }
      Text {
        width: parent.width
        text: root.spec.title || ""
        wrapMode: Text.WordWrap
        color: Tokens.text
        Component.onCompleted: Type.apply(this, Type.heading)
      }
      Text {
        width: parent.width
        visible: text.length > 0
        text: root.spec.message || ""
        wrapMode: Text.WordWrap
        color: Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.body)
      }
      Item {
        width: 1
        height: 6
      }
      Row {
        anchors.right: parent.right
        spacing: 8
        SheetButton {
          label: "Cancel"
          keys: "esc"
          onClicked: root.cancel()
        }
        SheetButton {
          label: root.spec.confirm_label || "Continue"
          keys: "↵"
          danger: root.spec.destructive !== false
          primary: root.spec.destructive === false
          onClicked: root.confirm()
        }
      }
    }
  }

  component SheetButton: Rectangle {
    id: btn
    property string label: ""
    property string keys: ""
    property bool danger: false
    property bool primary: false
    signal clicked
    width: btnRow.implicitWidth + 24
    height: Tokens.controlHeight
    radius: Tokens.radiusSm
    color: danger ? Tokens.danger : (primary ? Tokens.accent : Tokens.surface2)
    border.width: danger || primary ? 0 : 1
    border.color: Tokens.borderStrong
    readonly property color ink: danger ? Tokens.window : (primary ? Tokens.textOnAccent : Tokens.text)
    Row {
      id: btnRow
      anchors.centerIn: parent
      spacing: 8
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: btn.label
        color: btn.ink
        font.family: Type.sans
        font.pixelSize: Type.label.size
        font.weight: Font.DemiBold
      }
      Keycap {
        anchors.verticalCenter: parent.verticalCenter
        label: btn.keys
        ink: btn.ink
        onFill: btn.danger || btn.primary
      }
    }
    MouseArea {
      anchors.fill: parent
      onClicked: btn.clicked()
    }
  }
}
