pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import "Fmt.js" as Fmt

// Search → an app or a command (05-views-panel → Search, Detail App): the 48 px app icon, the name in `titleLg`,
// its description, Properties (Launched, Last used, Desktop file) and the app's own actions. A command shows its
// line icon, what ↵ does, and where it comes from.
Item {
  id: root
  property var row: ({})
  property real now: Date.now() / 1000
  clip: true

  readonly property var app: (row && row.raw) ? row.raw : ({})
  readonly property bool isCommand: !!(row && row.rowType === "command")
  readonly property string iconSource: {
    if (row && row.icon && String(row.icon).length)
      return "file://" + row.icon
    if (row && row.iconName && String(row.iconName).length)
      return Quickshell.iconPath(row.iconName, true)
    return ""
  }
  readonly property string description: {
    var r = root.row || {}
    if (root.isCommand)
      return r.subtitle || r.comment || ""
    var parts = []
    if (r.generic)
      parts.push(r.generic)
    if (r.comment && r.comment !== r.generic)
      parts.push(r.comment)
    return parts.join(". ")
  }
  // What ↵ does with a command, in one line.
  readonly property string enterText: {
    var r = root.row || {}
    if (!root.isCommand)
      return ""
    if (r.confirm)
      return "↵ asks first, then runs it."
    if (r.accessory === "On" || r.accessory === "Off")
      return "It's " + r.accessory.toLowerCase() + " now; ↵ switches it."
    if (r.raw && r.raw.menu)
      return r.raw.opens ? "↵ opens this part of Omarchy's menu." : "↵ runs it, as Omarchy's menu does."
    return (r.raw && r.raw.system) ? "↵ runs it." : "↵ opens it."
  }
  readonly property var props: {
    var r = root.row || {}
    if (root.isCommand)
      return [{
          "label": "Source",
          "value": r.raw && r.raw.menu ? "Omarchy menu" : (r.raw && r.raw.system ? "System" : (r.accessory && r.accessory !== "On" && r.accessory !== "Off" ? r.accessory : "Katniss"))
        }]
    var n = r.launches || 0
    var src = root.app.source
    return [{
        "label": "Launched",
        "value": n ? (n === 1 ? "Once" : n + " times") : "Not from Katniss yet"
      }, {
        "label": "Last used",
        "value": root.app.last_launched ? Fmt.dayTime(root.app.last_launched, root.now) : ""
      }, {
        "label": "Desktop file",
        "value": src ? (typeof src === "string" ? src : (src.display || "")) : "",
        "mono": true
      }]
  }

  DetailFrame {
    anchors.fill: parent
    swapKey: root.row ? (root.row.rowId || root.row.name || "") : ""

    // The app's own icon at 48 px; a command (or an app without one) gets its line icon on a 48 px tile.
    Item {
      width: Tokens.px(48)
      height: Tokens.px(48)
      Image {
        id: big
        anchors.fill: parent
        visible: !root.isCommand && status === Image.Ready
        source: root.isCommand ? "" : root.iconSource
        sourceSize.width: Tokens.px(48) * 2
        sourceSize.height: Tokens.px(48) * 2
        asynchronous: true
        smooth: true
        mipmap: true
        fillMode: Image.PreserveAspectFit
      }
      Rectangle {
        anchors.fill: parent
        visible: !big.visible
        radius: Tokens.radiusMd
        color: Tokens.surface2
        Icon {
          anchors.centerIn: parent
          size: Tokens.px(24)
          name: root.isCommand ? (root.row && root.row.glyph ? root.row.glyph : "command") : "layout-grid"
          color: Tokens.textSecondary
        }
      }
    }

    DetailHead {
      width: parent.width
      title: (root.row && root.row.name) ? root.row.name : ""
    }

    Text {
      width: parent.width
      visible: root.description.length > 0
      text: root.description
      wrapMode: Text.Wrap
      color: Tokens.textSecondary
      font.family: Type.body.family
      font.pixelSize: Type.body.size
      font.features: Type.features
      lineHeightMode: Text.FixedHeight
      lineHeight: Type.body.lineHeight
    }

    Text {
      width: parent.width
      visible: root.enterText.length > 0
      text: root.enterText
      wrapMode: Text.Wrap
      color: Tokens.textSecondary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: Type.features
    }

    Rectangle {
      width: parent.width
      height: 1
      color: Tokens.border
    }

    PropGrid {
      width: parent.width
      items: root.props
    }

    // The desktop entry's own actions ("New Private Window"); Ctrl+K runs them.
    Column {
      width: parent.width
      visible: !root.isCommand && (root.app.actions || []).length > 0
      spacing: 0
      Text {
        height: Tokens.sectionHeight
        verticalAlignment: Text.AlignBottom
        bottomPadding: 6
        text: "Actions"
        color: Tokens.textSecondary
        font.family: Type.section.family
        font.pixelSize: Type.section.size
        font.weight: Type.section.weight
        font.letterSpacing: Type.section.tracking * Type.section.size
        font.features: Type.features
      }
      Repeater {
        model: root.isCommand ? [] : (root.app.actions || [])
        delegate: Item {
          id: act
          required property var modelData
          width: parent ? parent.width : 0
          height: Tokens.px(28)
          Icon {
            anchors.verticalCenter: parent.verticalCenter
            name: "app-window"
            color: Tokens.textSecondary
          }
          Text {
            anchors.verticalCenter: parent.verticalCenter
            x: Tokens.iconSize + Tokens.px(10)
            width: parent.width - x
            text: act.modelData.name || act.modelData.id
            elide: Text.ElideRight
            color: Tokens.text
            font.family: Type.body.family
            font.pixelSize: Type.body.size
            font.features: Type.features
          }
        }
      }
    }
  }
}
