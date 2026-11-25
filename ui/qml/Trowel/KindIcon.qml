import QtQuick
import "LucidePaths.js" as Lucide

// Phase 17.F: a file or row kind ("doc", "image", "folder", "timer"…) drawn with the one line-icon set (Icon, Lucide).
// The API is the old one (kind, side, color); an unknown file kind draws a document, as it always did.
Item {
  id: root
  property string kind: "doc"
  property int side: 24
  property color color: Tokens.textSecondary
  width: side
  height: side

  // Kinds whose Lucide icon is not Icon's own alias.
  readonly property var names: ({
      "doc": "file-text",
      "pdf": "file-text",
      "audio": "music",
      "music": "music",
      "screenshot": "monitor",
      "code": "code",
      "html": "code",
      "files": "copy",
      "app": "layout-grid",
      "snippet": "braces",
      "process": "activity",
      "sleep": "moon",
      "bar": "app-window",
      "touchpad": "square",
      "sound": "volume-2",
      "refresh": "refresh-cw",
      "record": "circle-dot",
      "progress": "loader-circle",
      "checkcircle": "circle-check",
      "settings": "sliders-horizontal"
    })

  function iconName() {
    if (root.names[root.kind] !== undefined)
      return root.names[root.kind]
    return Lucide.has(root.kind) || icon.aliases[root.kind] !== undefined ? root.kind : "file-text"
  }

  Icon {
    id: icon
    anchors.centerIn: parent
    name: root.iconName()
    size: root.side
    color: root.color
  }
}
