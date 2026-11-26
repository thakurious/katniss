pragma ComponentBehavior: Bound
import QtQuick
import Quickshell.Io
import "DeskModel.js" as DeskModel

// Pick Theme (design system: Trowel views → Themes): a full-width grid, 3 columns. Each cell is the theme's first
// wallpaper (else its colours as five dots on its background), its name under it, and on the current theme a
// `success` check with "Current". ↑/↓ move a row, ←/→ a cell (on an empty query), ↵ applies.
DeskView {
  id: view
  viewId: "themes"
  crumb: "Pick theme"
  placeholder: "Search themes"
  emptyTitle: view.client.themes.length ? "No theme matches" : "No themes found"
  emptyDetail: view.client.themes.length ? "Try another name." : "Omarchy's themes live in /usr/share/omarchy/themes."
  followsSystem: true
  // Layout `grid`: the body is all list, no detail card.
  paneShown: false
  listView: grid
  rowStep: 3
  statusText: view.client.currentTheme.length ? "Current theme: " + view.client.currentTheme : ""
  footerKeys: [["↵", "Apply"], view.panel.backKey]

  // name → {wallpaper, colors: [bg, fg, accent, red, yellow, green, blue]}, read from each theme's folder.
  property var looks: ({})

  function build(q) {
    return DeskModel.themeRows(view.client.themes, view.client.currentTheme, q)
  }

  function refresh() {
    view.client.systemCommands()
  }

  function primary() {
    if (view.panel.selectedType !== "theme")
      return
    view.client.systemRun(view.panel.selectedRow.rowId)
    view.panel.closeWithToast("Theme: " + view.panel.selectedRow.title)
  }

  // ←/→ move one cell while the query is empty (the caret has nowhere to go then).
  function key(event) {
    if (view.query.composing())
      return false
    var mods = event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier | Qt.ShiftModifier)
    if ((event.key === Qt.Key_Left || event.key === Qt.Key_Right) && !mods && !view.query.text.length) {
      view.panel.moveSelection(event.key === Qt.Key_Left ? -1 : 1)
      return true
    }
    return false
  }

  // A theme's folder: the user's own first (~/.config/omarchy/themes), then Omarchy's; "Tokyo Night" → tokyo-night.
  function readLooks() {
    var names = view.client.themes || []
    if (!names.length)
      return
    looksProc.command = ["bash", "-c", "for n in \"$@\"; do s=$(printf %s \"$n\" | tr 'A-Z ' 'a-z-'); d=\"$HOME/.config/omarchy/themes/$s\"; [ -d \"$d\" ] || d=\"/usr/share/omarchy/themes/$s\"; " + "b=$(ls \"$d/backgrounds\" 2>/dev/null | LC_ALL=C sort | grep -iE '\\.(jpe?g|png|webp)$' | head -n 1); c=\"$d/colors.toml\"; " + "g() { sed -n \"s/^$1 *= *\\\"\\(#[0-9a-fA-F]*\\)\\\".*/\\1/p\" \"$c\" 2>/dev/null | head -n 1; }; " + "printf '%s\\t%s\\t%s %s %s %s %s %s %s\\n' \"$n\" \"${b:+$d/backgrounds/$b}\" \"$(g background)\" \"$(g foreground)\" \"$(g accent)\" \"$(g red)\" \"$(g yellow)\" \"$(g green)\" \"$(g blue)\"; done", "trowel"].concat(names)
    looksProc.running = true
  }

  Connections {
    target: view.client
    function onThemesChanged() {
      view.readLooks()
    }
  }
  Component.onCompleted: {
    view.readLooks()
    // The grid takes the whole body: the list column is as wide as the view, and DeskView's own list is not used.
    var host = grid.parent
    for (var i = 0; i < host.children.length; i++)
      if (host.children[i] !== grid)
        host.children[i].visible = false
  }

  Process {
    id: looksProc
    stdout: StdioCollector {
      onStreamFinished: {
        var out = ({})
        String(text).split("\n").forEach(function (l) {
          var f = l.split("\t")
          if (f.length < 3)
            return
          out[f[0]] = {
            "wallpaper": f[1],
            "colors": f[2].split(" ").filter(function (c) {
              return c.length
            })
          }
        })
        view.looks = out
      }
    }
  }

  listData: [
    GridView {
      id: grid
      anchors.fill: parent
      model: view.rows
      clip: true
      leftMargin: 8
      rightMargin: 8
      topMargin: 8
      bottomMargin: 6
      cellWidth: Math.floor((width - 16) / 3)
      cellHeight: Math.round((cellWidth - 8) * 10 / 16) + Tokens.px(44)
      cacheBuffer: 400
      boundsBehavior: Flickable.StopAtBounds

      Connections {
        target: view.panel
        function onSelectionChanged() {
          if (!view.active)
            return
          for (var i = 0; i < view.rows.count; i++)
            if (view.rows.get(i).rowId === view.panel.selection) {
              grid.positionViewAtIndex(i, GridView.Contain)
              return
            }
        }
      }

      delegate: Item {
        id: cell
        required property string rowId
        required property string title
        readonly property var item: view.index[rowId] || ({})
        readonly property var look: view.looks[cell.title] || ({})
        readonly property var colors: cell.look.colors || []
        readonly property bool chosen: view.panel.selection === cell.rowId
        readonly property bool isCurrent: cell.item.accessory === "Current"
        width: grid.cellWidth
        height: grid.cellHeight

        Rectangle {
          anchors.fill: parent
          anchors.margins: 4
          radius: Tokens.radiusMd
          color: cell.chosen ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : "transparent")
        }

        // The thumbnail: the wallpaper, or the theme's colours on its background.
        Rectangle {
          id: thumb
          x: 10
          y: 10
          width: cell.width - 20
          height: Math.round(width * 10 / 16)
          radius: Tokens.radiusSm
          color: cell.colors.length ? cell.colors[0] : Tokens.surface1
          border.width: 1
          border.color: Tokens.border
          clip: true
          // The wallpaper inside the 1 px border, its corners following the thumbnail's.
          RoundedImage {
            id: wall
            anchors.fill: parent
            anchors.margins: 1
            radius: Math.max(0, thumb.radius - 1)
            source: cell.look.wallpaper ? "file://" + cell.look.wallpaper : ""
            sourceSize: Qt.size(width * 2, height * 2)
          }
          Row {
            visible: wall.status !== Image.Ready && cell.colors.length > 2
            anchors.centerIn: parent
            spacing: 8
            Repeater {
              model: cell.colors.slice(2, 7)
              delegate: Rectangle {
                required property string modelData
                width: Tokens.px(16)
                height: width
                radius: width / 2
                color: modelData
                border.width: 1
                border.color: Qt.rgba(1, 1, 1, 0.12)
              }
            }
          }
        }

        Item {
          anchors.left: thumb.left
          anchors.right: thumb.right
          anchors.top: thumb.bottom
          anchors.bottom: parent.bottom
          anchors.bottomMargin: 4
          Text {
            anchors.left: parent.left
            anchors.leftMargin: 2
            anchors.right: currentTag.visible ? currentTag.left : parent.right
            anchors.rightMargin: 8
            anchors.verticalCenter: parent.verticalCenter
            text: cell.title
            elide: Text.ElideRight
            color: Tokens.text
            font.family: Type.sans
            font.pixelSize: Type.rowTitle.size
            font.weight: Type.rowTitle.weight
            font.features: Type.features
          }
          Row {
            id: currentTag
            visible: cell.isCurrent
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: 4
            Icon {
              anchors.verticalCenter: parent.verticalCenter
              name: "circle-check"
              size: Tokens.px(14)
              color: Tokens.success
            }
            Text {
              anchors.verticalCenter: parent.verticalCenter
              text: "Current"
              color: Tokens.success
              Component.onCompleted: Type.apply(this, Type.label)
            }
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
