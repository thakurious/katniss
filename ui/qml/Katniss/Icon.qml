import QtQuick
import QtQuick.Shapes
import "LucidePaths.js" as Lucide

// Phase 17 (decision D7): one line-icon set, Lucide, drawn as a stroked vector path so it takes any colour.
// `name` is a Lucide name (icons/lucide/*.svg); an unknown name draws circle-help and warns once.
// The stroke keeps Tokens.iconStroke screen pixels at every size.
Item {
  id: root
  property string name: "circle-help"
  property int size: Tokens.iconSize
  property color color: Tokens.textSecondary
  property real stroke: Tokens.iconStroke
  implicitWidth: size
  implicitHeight: size

  // Katniss's older glyph names (KindIcon, protocol v4 rows and commands) and their Lucide icons.
  readonly property var aliases: ({
      "doc": "file-text",
      "pdf": "file-text",
      "audio": "music",
      "screenshot": "image",
      "text": "text",
      "html": "code",
      "files": "copy",
      "app": "layout-grid",
      "snippet": "braces",
      "process": "activity",
      "refresh": "refresh-cw",
      "record": "circle-dot",
      "progress": "loader-circle",
      "checkcircle": "circle-check",
      "sound": "volume-2",
      "sleep": "moon",
      "bar": "app-window",
      "touchpad": "square",
      "settings": "sliders-horizontal"
    })
  readonly property string resolved: Lucide.has(name) ? name : (aliases[name] || "")
  readonly property bool known: resolved.length > 0
  readonly property string path: Lucide.paths[known ? resolved : "circle-help"]
  onNameChanged: if (!known && name.length) console.warn("Icon: no Lucide icon named \"" + name + "\"; drawing circle-help")

  Shape {
    width: 24
    height: 24
    scale: root.size / 24
    transformOrigin: Item.TopLeft
    preferredRendererType: Shape.CurveRenderer
    antialiasing: true

    ShapePath {
      strokeColor: root.color
      strokeWidth: root.stroke * 24 / Math.max(1, root.size)
      fillColor: "transparent"
      capStyle: ShapePath.RoundCap
      joinStyle: ShapePath.RoundJoin
      PathSvg {
        path: root.path
      }
    }
  }
}
