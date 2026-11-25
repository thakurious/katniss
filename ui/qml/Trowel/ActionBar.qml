import QtQuick

// Phase 17.B (component ActionBar): the 40 px band at the bottom of every view. Left: the view's status, or the toast
// while one shows. Right: exactly two buttons, the primary action (what ↵ does now) and "Actions Ctrl K". Every other
// shortcut lives in the action panel. Views still describe their keys as `footerKeys` ([key, label] pairs); the bar
// takes the ↵ entry and shows Actions only when the view offers Ctrl+K.
Item {
  id: root
  property string status: ""
  property string statusIcon: ""
  property var footerKeys: []
  property alias toast: toastItem
  signal primaryClicked
  signal actionsClicked
  implicitHeight: Tokens.actionBarHeight

  // The bar paints the panel's own fill, so a curve-rendered icon of a row scrolled just out of the list (Shapes can
  // paint past the list's clip) is covered instead of drawn over the status line.
  Rectangle {
    anchors.fill: parent
    color: Tokens.window
  }

  readonly property var primary: {
    for (var i = 0; i < root.footerKeys.length; i++)
      if (root.footerKeys[i][0] === "↵")
        return root.footerKeys[i]
    return null
  }
  readonly property bool hasActions: root.footerKeys.some(function (k) {
    return String(k[0]).toLowerCase() === "ctrl k"
  })

  Rectangle {
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    height: 1
    color: Tokens.border
  }

  Row {
    id: statusRow
    anchors.left: parent.left
    anchors.leftMargin: Tokens.space4
    anchors.right: buttons.left
    anchors.rightMargin: Tokens.space3
    anchors.verticalCenter: parent.verticalCenter
    spacing: 8
    visible: !toastItem.shown
    Icon {
      visible: root.statusIcon.length > 0
      anchors.verticalCenter: parent.verticalCenter
      name: root.statusIcon || "circle"
      color: Tokens.textTertiary
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      width: statusRow.width - (root.statusIcon.length ? Tokens.iconSize + 8 : 0)
      text: root.status
      elide: Text.ElideRight
      color: Tokens.textSecondary
      Component.onCompleted: Type.apply(this, Type.caption)
    }
  }

  Toast {
    id: toastItem
    anchors.left: parent.left
    anchors.leftMargin: Tokens.space4
    anchors.verticalCenter: parent.verticalCenter
  }

  Row {
    id: buttons
    anchors.right: parent.right
    anchors.rightMargin: Tokens.space2
    anchors.verticalCenter: parent.verticalCenter
    spacing: 4

    BarButton {
      visible: root.primary !== null
      label: root.primary ? root.primary[1] : ""
      keys: "↵"
      strong: true
      onClicked: root.primaryClicked()
    }
    Rectangle {
      visible: root.primary !== null && root.hasActions
      width: 1
      height: Tokens.px(16)
      anchors.verticalCenter: parent.verticalCenter
      color: Tokens.border
    }
    BarButton {
      visible: root.hasActions
      label: "Actions"
      keys: "ctrl K"
      onClicked: root.actionsClicked()
    }
  }

  component BarButton: Rectangle {
    id: btn
    property string label: ""
    property string keys: ""
    property bool strong: false
    signal clicked
    width: btnRow.implicitWidth + 16
    height: Tokens.px(28)
    radius: Tokens.radiusSm
    color: btnMouse.containsMouse ? Tokens.surface2 : "transparent"
    Row {
      id: btnRow
      anchors.centerIn: parent
      spacing: 8
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: btn.label
        color: btn.strong ? Tokens.text : Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.label)
      }
      Keycap {
        anchors.verticalCenter: parent.verticalCenter
        label: btn.keys
      }
    }
    MouseArea {
      id: btnMouse
      anchors.fill: parent
      hoverEnabled: true
      onClicked: btn.clicked()
    }
  }
}
