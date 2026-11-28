import QtQuick

// The detail for Omarchy Commands, Omarchy Menu and Pick Theme (05-views-trowel → Omarchy menu, commands, Themes):
// the title, its description, Properties, and what ↵ will do with it.
Item {
  id: root
  property var row: null

  readonly property string kind: root.row ? (root.row.rowType || "") : ""
  readonly property var props: {
    var r = root.row
    if (!r)
      return []
    if (root.kind === "script")
      return [{
          "label": "Runs",
          "value": String(r.rowId || ""),
          "mono": true
        }, {
          "label": "Opens in",
          "value": r.accessory === "Terminal" ? "A terminal (it asks questions)" : ""
        }]
    if (root.kind === "theme")
      return [{
          "label": "Status",
          "value": r.accessory === "Current" ? "Current" : "",
          "tone": "success"
        }]
    if (root.kind === "menu")
      return [{
          "label": "Opens",
          "value": r.opens ? "A submenu" : ""
        }]
    return []
  }
  readonly property string enterText: {
    var r = root.row
    if (!r)
      return ""
    if (root.kind === "menu")
      return r.opens ? "↵ opens this part of Omarchy's menu." : "↵ runs it, as Omarchy's menu does."
    if (root.kind === "theme")
      return r.accessory === "Current" ? "This is the theme you have now." : "↵ switches every app, the bar and the wallpaper to it."
    return r.accessory === "Terminal" ? "It asks questions, so ↵ opens it in a terminal." : "↵ runs it."
  }

  DetailFrame {
    anchors.fill: parent
    visible: root.row !== null
    swapKey: root.row ? root.row.rowId : ""

    DetailHead {
      width: parent.width
      title: root.row ? (root.row.title || "") : ""
    }
    Text {
      width: parent.width
      visible: text.length > 0
      text: root.row ? (root.row.subtitle || "") : ""
      wrapMode: Text.Wrap
      color: Tokens.textSecondary
      font.family: Type.body.family
      font.pixelSize: Type.body.size
      font.features: Type.features
      lineHeightMode: Text.FixedHeight
      lineHeight: Type.body.lineHeight
    }
    PropGrid {
      width: parent.width
      items: root.props
    }
    Text {
      width: parent.width
      text: root.enterText
      wrapMode: Text.Wrap
      color: Tokens.textSecondary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: Type.features
    }
  }
}
