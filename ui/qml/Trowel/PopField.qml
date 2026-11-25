import QtQuick

// Phase 17.E (`.tw-pop`): a popover under a form field (dropdown list, tag suggestions, calendar). `raised`,
// `radiusLg`, 6 px padding, a 1 px border and the raised shadow. Its content goes in `default`.
Item {
  id: root
  default property alias content: inner.data
  property int padding: 6
  implicitWidth: inner.childrenRect.width + 2 * padding
  implicitHeight: inner.childrenRect.height + 2 * padding

  // shadow-raised (0 12 32): two soft layers under the card; the theme's shadow colour.
  Rectangle {
    anchors.fill: parent
    anchors.topMargin: 10
    anchors.bottomMargin: -14
    anchors.leftMargin: -6
    anchors.rightMargin: -6
    radius: Tokens.radiusLg + 8
    color: Tokens.shadowRaised
    opacity: 0.18
  }
  Rectangle {
    anchors.fill: parent
    anchors.topMargin: 4
    anchors.bottomMargin: -6
    anchors.leftMargin: -2
    anchors.rightMargin: -2
    radius: Tokens.radiusLg + 3
    color: Tokens.shadowRaised
    opacity: 0.28
  }
  Rectangle {
    anchors.fill: parent
    radius: Tokens.radiusLg
    color: Tokens.raised
    border.width: 1
    border.color: Tokens.border
  }
  Item {
    id: inner
    x: root.padding
    y: root.padding
    width: root.width - 2 * root.padding
    height: root.height - 2 * root.padding
  }
}
