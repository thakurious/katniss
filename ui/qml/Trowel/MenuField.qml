pragma ComponentBehavior: Bound
import QtQuick

// Phase 17.E (component Dropdown → menu): the list a dropdown or a tags field opens, in a popover. Items are
// {label, checked?, isNew?}; 32 px rows (`.tw-item`), the highlighted one `selected`, the current value with a check;
// at most 8 rows show, the rest scroll. With `filterable` a filter row sits on top showing what was typed (the field
// that opened the menu keeps the keys and feeds `filterText`).
PopField {
  id: root
  property var items: []
  property int at: 0
  property bool filterable: false
  property string filterText: ""
  property string filterHint: "Filter"
  // A check column: dropdowns mark the current value; tag suggestions have none.
  property bool checks: true
  // The key shown on the highlighted row (tag suggestions: ↵ takes it).
  property string atKey: ""
  property string emptyText: "Nothing matches"
  signal picked(int index)

  readonly property int itemHeight: Tokens.px(32)
  height: (root.filterable ? itemHeight + 9 : 0) + Math.max(1, Math.min(8, root.items.length)) * itemHeight + 2 * padding

  Column {
    width: root.width - 2 * root.padding
    Item {
      visible: root.filterable
      width: parent.width
      height: root.itemHeight
      Icon {
        x: 8
        anchors.verticalCenter: parent.verticalCenter
        name: "search"
        color: Tokens.textTertiary
      }
      Text {
        id: filterLabel
        x: 8 + Tokens.iconSize + 10
        anchors.verticalCenter: parent.verticalCenter
        text: root.filterText.length ? root.filterText : root.filterHint
        color: root.filterText.length ? Tokens.text : Tokens.textTertiary
        font.family: Type.sans
        font.features: Type.features
        font.pixelSize: Type.body.size
      }
      // A caret after what was typed: the keys are the field's, the text is drawn here.
      Rectangle {
        x: filterLabel.x + (root.filterText.length ? filterLabel.implicitWidth + 1 : 0)
        anchors.verticalCenter: parent.verticalCenter
        width: 1
        height: Tokens.px(16)
        color: Tokens.accent
      }
    }
    Rectangle {
      visible: root.filterable
      x: 6
      width: parent.width - 12
      height: 1
      color: Tokens.border
    }
    Item {
      visible: root.filterable
      width: 1
      height: 8
    }
    Text {
      visible: root.items.length === 0
      width: parent.width
      height: root.itemHeight
      leftPadding: 8
      verticalAlignment: Text.AlignVCenter
      text: root.emptyText
      color: Tokens.textTertiary
      font.family: Type.sans
      font.pixelSize: Type.body.size
    }
    ListView {
      id: list
      width: parent.width
      height: Math.min(8, root.items.length) * root.itemHeight
      clip: true
      interactive: contentHeight > height
      boundsBehavior: Flickable.StopAtBounds
      model: root.items
      currentIndex: root.at
      highlightFollowsCurrentItem: false
      onCurrentIndexChanged: list.positionViewAtIndex(Math.max(0, currentIndex), ListView.Contain)
      delegate: Rectangle {
        id: item
        required property var modelData
        required property int index
        width: list.width
        height: root.itemHeight
        radius: Tokens.radiusMd
        color: index === root.at ? Tokens.selected : (mouse.containsMouse ? Theme.alpha(Tokens.selected, 0.5) : "transparent")
        Icon {
          id: check
          visible: root.checks
          x: 8
          anchors.verticalCenter: parent.verticalCenter
          name: item.modelData.isNew ? "plus" : "check"
          color: item.modelData.isNew ? Tokens.accentText : Tokens.text
          opacity: item.modelData.checked || item.modelData.isNew ? 1 : 0
        }
        Text {
          x: root.checks ? 8 + Tokens.iconSize + 10 : 8
          width: parent.width - x - (keys.visible ? keys.width + 16 : 8)
          anchors.verticalCenter: parent.verticalCenter
          text: item.modelData.label
          elide: Text.ElideRight
          color: item.modelData.isNew ? Tokens.accentText : Tokens.text
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.body.size
        }
        Keycap {
          id: keys
          visible: root.atKey.length > 0 && item.index === root.at
          anchors.right: parent.right
          anchors.rightMargin: 8
          anchors.verticalCenter: parent.verticalCenter
          label: root.atKey
        }
        MouseArea {
          id: mouse
          anchors.fill: parent
          hoverEnabled: true
          onClicked: root.picked(item.index)
        }
      }
    }
  }
}
