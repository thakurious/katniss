import QtQuick

// The fold under the results (05-views-trowel → Search, Sections: Weaker matches; also "Show all 12 files"):
// 26 px, a chevron that turns when open, the label in `label` `textSecondary`; selected is the neutral `selected`
// fill on the `radiusMd` row shape, hover `surface2`.
Rectangle {
  id: root
  property int count: 0
  property bool expanded: false
  property bool selected: false
  // Set for other folds ("Show all 12 files"); empty shows the weaker-matches wording.
  property string label: ""
  signal toggled
  implicitHeight: 26
  implicitWidth: Tokens.listWidth
  radius: Tokens.radiusMd
  color: selected ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : "transparent")

  Row {
    anchors.fill: parent
    anchors.leftMargin: 10 + (Tokens.rowIconSize - Tokens.px(14)) / 2
    anchors.rightMargin: 10
    spacing: 8 + (Tokens.rowIconSize - Tokens.px(14)) / 2
    Icon {
      anchors.verticalCenter: parent.verticalCenter
      name: "chevron-right"
      size: Tokens.px(14)
      rotation: root.expanded ? 90 : 0
      color: root.selected ? Tokens.text : Tokens.textTertiary
      Behavior on rotation {
        NumberAnimation {
          duration: Motion.fast
          easing.type: Easing.Bezier
          easing.bezierCurve: Motion.easeStandard
        }
      }
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: root.label.length ? root.label : (root.expanded ? "Weaker matches" : (root.count + " weaker " + (root.count === 1 ? "match" : "matches")))
      color: root.selected ? Tokens.text : Tokens.textSecondary
      font.family: Type.label.family
      font.pixelSize: Type.label.size
      font.weight: Type.label.weight
      font.features: Type.features
    }
  }

  MouseArea {
    id: mouse
    anchors.fill: parent
    hoverEnabled: true
    onClicked: root.toggled()
  }
}
