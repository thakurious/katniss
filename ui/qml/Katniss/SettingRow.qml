import QtQuick

// A setting in the Settings list (DECISIONS D26; design system: Agents and integrations → rows): the setting's icon, its name,
// and the current value as plain text on the right ("Super D", "On", "4 folders"). One 36 px ListRow.
ListRow {
  id: root
  property var entry: null
  iconName: root.entry && root.entry.icon ? root.entry.icon : "sliders-horizontal"
  title: root.entry ? root.entry.title : ""
  implicitWidth: Tokens.listWidth
}
