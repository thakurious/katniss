pragma ComponentBehavior: Bound
import QtQuick

// Phase 17.E (component DatePicker → `.tw-cal`): the calendar a date field opens on ↓, in a 252 px popover.
// `grid` is ExtModel.monthGrid(); `cursor` the ISO day the keyboard is on. 30 px day cells: today outlined
// (`borderStrong`), the chosen day `accent` with `textOnAccent`, the cursor `selected`, days of other months
// `textTertiary`; the footer names the quick keys. The date field keeps the keys; clicks come back as signals.
PopField {
  id: root
  property var grid: ({
      "title": "",
      "weeks": []
    })
  property string cursor: ""
  signal picked(string iso)
  signal month(int step)

  width: Tokens.px(252)
  height: col.implicitHeight + 2 * padding

  Column {
    id: col
    width: root.width - 2 * root.padding
    spacing: 0
    Item {
      width: parent.width
      height: Tokens.px(20) + 12
      Text {
        x: 6
        y: 4
        text: root.grid.title
        color: Tokens.text
        font.family: Type.sans
        font.features: Type.features
        font.pixelSize: Type.subheading.size
        font.weight: Type.subheading.weight
      }
      Row {
        anchors.right: parent.right
        anchors.rightMargin: 2
        y: 2
        spacing: 2
        Repeater {
          model: [-1, 1]
          delegate: Rectangle {
            id: arrow
            required property int modelData
            width: Tokens.px(22)
            height: Tokens.px(22)
            radius: Tokens.radiusXs
            color: arrowMouse.containsMouse ? Tokens.selected : "transparent"
            Icon {
              anchors.centerIn: parent
              name: arrow.modelData < 0 ? "chevron-left" : "chevron-right"
              size: Tokens.px(14)
              color: Tokens.textSecondary
            }
            MouseArea {
              id: arrowMouse
              anchors.fill: parent
              hoverEnabled: true
              onClicked: root.month(arrow.modelData)
            }
          }
        }
      }
    }
    Grid {
      id: days
      columns: 7
      columnSpacing: 2
      rowSpacing: 2
      readonly property real cell: (col.width - 6 * 2) / 7
      Repeater {
        model: ["M", "T", "W", "T", "F", "S", "S"]
        delegate: Text {
          required property string modelData
          width: days.cell
          height: Tokens.px(22)
          horizontalAlignment: Text.AlignHCenter
          verticalAlignment: Text.AlignVCenter
          text: modelData
          color: Tokens.textTertiary
          font.family: Type.sans
          font.pixelSize: Type.keycap.size
          font.weight: Font.Medium
        }
      }
      Repeater {
        model: [].concat.apply([], root.grid.weeks)
        delegate: Rectangle {
          id: day
          required property var modelData
          readonly property bool cursor: modelData.iso === root.cursor
          width: days.cell
          height: Tokens.px(30)
          radius: Tokens.radiusSm
          color: modelData.selected ? Tokens.accent : (cursor ? Tokens.selected : (dayMouse.containsMouse ? Theme.alpha(Tokens.selected, 0.5) : "transparent"))
          border.width: modelData.today && !modelData.selected ? 1 : 0
          border.color: Tokens.borderStrong
          Text {
            anchors.centerIn: parent
            text: day.modelData.day
            color: day.modelData.selected ? Tokens.textOnAccent : (day.modelData.other ? Tokens.textTertiary : Tokens.text)
            font.family: Type.sans
            font.pixelSize: Type.caption.size
            font.weight: day.modelData.selected ? Font.DemiBold : Font.Normal
            font.features: {
              "tnum": 1
            }
          }
          MouseArea {
            id: dayMouse
            anchors.fill: parent
            hoverEnabled: true
            onClicked: root.picked(day.modelData.iso)
          }
        }
      }
    }
    Item {
      width: 1
      height: 6
    }
    Rectangle {
      width: parent.width
      height: 1
      color: Tokens.border
    }
    Flow {
      width: parent.width
      topPadding: 8
      bottomPadding: 2
      leftPadding: 4
      rightPadding: 4
      spacing: 6
      Repeater {
        model: [["T", "Today"], ["M", "Tomorrow"], ["W", "Next week"], ["X", "None"]]
        delegate: Row {
          id: hint
          required property var modelData
          spacing: 4
          Keycap {
            label: hint.modelData[0]
          }
          Text {
            anchors.verticalCenter: parent.verticalCenter
            text: hint.modelData[1]
            color: Tokens.textSecondary
            font.family: Type.sans
            font.pixelSize: Type.keycap.size
          }
        }
      }
    }
  }
}
