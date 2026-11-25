import QtQuick

// SearchPanelView.swift PanelRow: padding 8×5, radius 8, thumb 36.
Rectangle {
  id: root
  property var row: ({})
  property bool selected: false
  property string thumbFile: ""
  signal clicked
  signal opened
  implicitHeight: Tokens.richRowHeight
  implicitWidth: 314
  radius: Tokens.radiusMd
  color: selected ? Tokens.selected : (rowMouse.containsMouse ? Tokens.surface2 : "transparent")

  SelectBar {
    on: root.selected
  }
  opacity: row && row.weak ? 0.85 : 1

  Row {
    anchors.fill: parent
    anchors.leftMargin: 8
    anchors.rightMargin: 8
    anchors.topMargin: 5
    anchors.bottomMargin: 5
    spacing: 10

    Item {
      width: 32
      height: 32
      anchors.verticalCenter: parent.verticalCenter

      KindIcon {
        anchors.centerIn: parent
        kind: (root.row && root.row.kind) ? root.row.kind : "doc"
        side: 22
        visible: thumbImg.status !== Image.Ready
      }

      Image {
        id: thumbImg
        anchors.fill: parent
        source: root.thumbFile.length ? "file://" + root.thumbFile : ""
        sourceSize.width: 36
        sourceSize.height: 36
        asynchronous: true
        cache: true
        fillMode: Image.PreserveAspectCrop
        visible: status === Image.Ready
      }

      Rectangle {
        anchors.fill: parent
        radius: Tokens.radiusSm
        color: "transparent"
        border.width: 0
      }
    }

    Column {
      width: parent.width - 46
      anchors.verticalCenter: parent.verticalCenter
      spacing: 2

      Row {
        spacing: 6
        width: parent.width

        Text {
          width: Math.min(implicitWidth, parent.width - (place.visible ? place.implicitWidth + 6 : 0))
          text: (root.row && (root.row.title || root.row.name)) ? (root.row.title || root.row.name) : ""
          horizontalAlignment: Text.AlignLeft
          color: Tokens.text
          font.family: Type.sans
          font.pixelSize: Type.rowTitle.size
          font.weight: Type.rowTitle.weight
          elide: Text.ElideMiddle
        }

        PlaceBadge {
          id: place
          text: (root.row && root.row.place) ? root.row.place : ""
          anchors.verticalCenter: parent.verticalCenter
        }
      }

      Text {
        width: parent.width
        text: {
          var r = root.row || {}
          if (r.excerpt && r.matched_words && r.kind !== "code")
            return String(r.excerpt).replace(/«/g, "").replace(/»/g, "")
          return r.folder || r.reason || ""
        }
        color: Tokens.textSecondary
        font.family: (root.row && root.row.kind === "code") ? Theme.monoFamily : Type.sans
        font.pixelSize: Type.caption.size
        elide: Text.ElideRight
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
