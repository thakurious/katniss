import QtQuick

// Phase 17.B (component EmptyState): what a list or pane shows when there is nothing, or when something failed.
// A 40 px tile with a 20 px icon, a title, a subtitle (≤ 360 px), and an optional action with its key. `error` turns
// the tile danger. Callers keep the old API (title, detail, action); `icon`, `error` and `actionKeys` are new.
Column {
  id: root
  property string title: ""
  property string detail: ""
  property string action: ""
  property string actionKeys: "↵"
  property string icon: error ? "triangle-alert" : "circle-dashed"
  property bool error: false
  signal actionClicked
  spacing: 6
  width: parent ? parent.width : Tokens.listWidth

  Rectangle {
    visible: root.title.length > 0 && root.icon.length > 0
    anchors.horizontalCenter: parent.horizontalCenter
    width: Tokens.px(40)
    height: width
    radius: Tokens.radiusLg
    color: root.error ? Tokens.dangerSoft : Tokens.surface1
    Icon {
      anchors.centerIn: parent
      name: root.icon
      size: Tokens.rowIconSize
      color: root.error ? Tokens.danger : Tokens.textSecondary
    }
  }
  Item {
    width: 1
    height: 4
  }

  Text {
    visible: root.title.length > 0
    width: Math.min(parent.width - 32, Tokens.px(360))
    anchors.horizontalCenter: parent.horizontalCenter
    horizontalAlignment: Text.AlignHCenter
    text: root.title
    color: Tokens.text
    wrapMode: Text.WordWrap
    Component.onCompleted: Type.apply(this, Type.heading)
  }

  Text {
    visible: root.detail.length > 0
    width: Math.min(parent.width - 32, Tokens.px(360))
    anchors.horizontalCenter: parent.horizontalCenter
    horizontalAlignment: Text.AlignHCenter
    text: root.detail
    color: Tokens.textSecondary
    wrapMode: Text.WordWrap
    Component.onCompleted: Type.apply(this, Type.body)
  }

  Item {
    width: 1
    height: root.action.length > 0 ? 6 : 0
  }
  Rectangle {
    visible: root.action.length > 0
    anchors.horizontalCenter: parent.horizontalCenter
    width: actRow.implicitWidth + 24
    height: Tokens.controlHeight
    radius: Tokens.radiusSm
    color: actMouse.containsMouse ? Tokens.selected : Tokens.surface2
    border.width: 1
    border.color: Tokens.borderStrong
    Row {
      id: actRow
      anchors.centerIn: parent
      spacing: 8
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: root.action
        color: Tokens.text
        Component.onCompleted: Type.apply(this, Type.label)
      }
      Keycap {
        visible: root.actionKeys.length > 0
        anchors.verticalCenter: parent.verticalCenter
        label: root.actionKeys
      }
    }
    MouseArea {
      id: actMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.actionClicked()
    }
  }
}
