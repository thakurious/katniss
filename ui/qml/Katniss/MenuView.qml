pragma ComponentBehavior: Bound
import QtQuick
import "DeskModel.js" as DeskModel

// Omarchy's menu (D35; design system: Katniss views → Omarchy menu): a full-width list with no detail. A row is the
// item's icon, its name, its description inline (the path while searching), and on the right a chevron for a submenu
// or a check for a checked item. ↵ opens a submenu or runs the item; Esc goes back up. The crumb shows the path
// ("Menu › Style").
DeskView {
  id: view
  viewId: "menu"
  placeholder: "Search Omarchy's menu"
  emptyTitle: "No menu entry matches"
  emptyDetail: "Try another word, like theme, install or update."
  followsSystem: true
  // Layout `list`: the body is all list, no detail card.
  paneShown: false
  listView: menuList
  property string node: "root"
  property var trail: []
  crumb: {
    if (view.node === "root")
      return "Omarchy menu"
    var path = String(DeskModel.menuTitle(view.client.omarchyMenu, view.node) || "").split(" › ")
    return path.length > 1 ? path.slice(-2).join(" › ") : "Menu › " + path[0]
  }
  statusText: view.client.menuReady ? (view.rows.count === 1 ? "1 item" : view.rows.count + " items") : "Checking what applies…"
  footerKeys: [["↵", (view.panel.selectedRow && view.panel.selectedRow.opens) ? "Open" : "Run"], ["esc", view.node !== "root" ? "Up" : view.panel.backKey[1]]]

  // The menu's rows by id (label without the ✓, checked), for drawing.
  readonly property var byId: {
    var out = ({})
    var ms = view.client.omarchyMenu || []
    for (var i = 0; i < ms.length; i++)
      out["menu:" + ms[i].id] = ms[i]
    return out
  }

  function setup(params) {
    view.node = (params && params.node) || "root"
    view.trail = []
  }

  function build(q) {
    return DeskModel.menuRows(view.client.omarchyMenu, view.node, q)
  }

  function refresh() {
    view.client.systemCommands()
  }

  function primary() {
    if (view.panel.selectedType !== "menu")
      return
    var r = view.panel.selectedRow
    if (r.opens)
      view.enterNode(r.opens)
    else {
      view.client.systemRun(r.rowId)
      view.panel.dismiss()
    }
  }

  // ↵ on a submenu row: one level down, with the way back kept.
  function enterNode(node) {
    view.trail = view.trail.concat([view.node])
    view.node = node
    view.panel.selection = ""
    view.panel.selectedRow = null
    view.panel.navigated = false
    view.query.text = ""
    view.sync()
  }

  // One level up: the submenu ↵ came from, else the parent. False at the top.
  function back() {
    if (view.node === "root")
      return false
    var stack = view.trail.slice()
    var up = stack.length ? stack.pop() : "root"
    if (!stack.length && up === "root") {
      var ms = view.client.omarchyMenu
      for (var i = 0; i < ms.length; i++)
        if (ms[i].id === view.node)
          up = ms[i].parent || "root"
    }
    view.trail = stack
    view.node = up
    view.panel.selection = ""
    view.panel.selectedRow = null
    view.panel.navigated = false
    view.sync()
    return true
  }

  Component.onCompleted: {
    // `list` layout: the list takes the whole body, and DeskView's own list column is not used.
    var host = menuList.parent
    for (var i = 0; i < host.children.length; i++)
      if (host.children[i] !== menuList)
        host.children[i].visible = false
  }

  listData: [
    SelectList {
      id: menuList
      anchors.fill: parent
      anchors.leftMargin: 6
      anchors.rightMargin: 6
      topMargin: 6
      bottomMargin: 6
      panel: view.panel
      model: view.rows
      delegate: Item {
        id: cell
        required property string rowId
        readonly property var item: view.index[rowId] || ({})
        readonly property var raw: view.byId[rowId] || ({})
        readonly property bool chosen: view.panel.selection === cell.rowId
        width: menuList.width
        height: Tokens.rowHeight

        Rectangle {
          anchors.fill: parent
          radius: Tokens.radiusMd
          color: cell.chosen ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : "transparent")
        }
        Item {
          id: lead
          x: 10
          anchors.verticalCenter: parent.verticalCenter
          width: Tokens.rowIconSize
          height: Tokens.rowIconSize
          Text {
            visible: (cell.item.textGlyph || "").length > 0
            anchors.centerIn: parent
            text: cell.item.textGlyph || ""
            color: cell.chosen ? Tokens.text : Tokens.textSecondary
            font.family: Theme.monoFamily
            font.pixelSize: Tokens.px(15)
          }
          Icon {
            visible: !(cell.item.textGlyph || "").length
            anchors.centerIn: parent
            name: cell.item.opens ? "folder" : "terminal"
            color: cell.chosen ? Tokens.text : Tokens.textSecondary
          }
        }
        Text {
          id: name
          anchors.left: lead.right
          anchors.leftMargin: 10
          anchors.verticalCenter: parent.verticalCenter
          width: Math.min(implicitWidth, cell.width * 0.55)
          text: cell.raw.label || cell.item.title || ""
          elide: Text.ElideRight
          color: Tokens.text
          font.family: Type.sans
          font.pixelSize: Type.rowTitle.size
          font.weight: Type.rowTitle.weight
          font.features: Type.features
        }
        Text {
          anchors.left: name.right
          anchors.leftMargin: 8
          anchors.right: trailing.left
          anchors.rightMargin: 12
          anchors.baseline: name.baseline
          text: cell.item.subtitle || ""
          elide: Text.ElideRight
          color: Tokens.textSecondary
          font.family: Type.sans
          font.pixelSize: Type.body.size
          font.features: Type.features
        }
        Row {
          id: trailing
          anchors.right: parent.right
          anchors.rightMargin: 10
          anchors.verticalCenter: parent.verticalCenter
          spacing: 8
          Icon {
            visible: !!cell.raw.checked
            name: "check"
            color: Tokens.accentText
          }
          Icon {
            visible: !!cell.item.opens
            name: "chevron-right"
            color: Tokens.textTertiary
          }
        }
        MouseArea {
          id: mouse
          anchors.fill: parent
          hoverEnabled: true
          onClicked: view.panel.choose(cell.rowId, true)
          onDoubleClicked: view.panel.openSelected()
        }
      }
    }
  ]
}
