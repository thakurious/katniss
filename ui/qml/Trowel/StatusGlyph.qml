import QtQuick
import QtQuick.Shapes

// Phase 17.C (component ListItem, glyphs): a row's status in one 14 px shape. ring = to do, half = in progress,
// dashed = suggested, tick = done, spinner = working, progress (value 0..1), dot. `tone` colours it (warning on an
// overdue ring). Drawn with rectangles and a clipped Shape so nothing paints outside the list's clip.
Item {
  id: root
  property string kind: "ring"
  property string tone: ""
  property real value: 0
  property int size: Tokens.px(14)
  width: size
  height: size
  clip: true
  readonly property color ink: root.tone.length ? Tokens.tone(root.tone) : (root.kind === "half" ? Tokens.info : (root.kind === "tick" ? Tokens.success : Tokens.textTertiary))

  // ring, half, dashed: the outline
  Rectangle {
    visible: root.kind === "ring" || root.kind === "half" || root.kind === "progress"
    anchors.fill: parent
    radius: width / 2
    color: "transparent"
    border.width: 1.5
    border.color: root.kind === "progress" ? Tokens.borderStrong : root.ink
  }
  // half: the left half filled inside the ring
  Item {
    visible: root.kind === "half"
    x: 3
    y: 3
    width: (root.size - 6) / 2
    height: root.size - 6
    clip: true
    Rectangle {
      width: root.size - 6
      height: root.size - 6
      radius: width / 2
      color: root.ink
    }
  }
  // dashed: eight short arcs
  Shape {
    visible: root.kind === "dashed" || root.kind === "progress" || root.kind === "spinner"
    anchors.fill: parent
    preferredRendererType: Shape.CurveRenderer
    ShapePath {
      strokeColor: root.kind === "dashed" ? root.ink : (root.tone.length ? root.ink : Tokens.accent)
      strokeWidth: 1.5
      fillColor: "transparent"
      capStyle: ShapePath.FlatCap
      strokeStyle: root.kind === "dashed" ? ShapePath.DashLine : ShapePath.SolidLine
      dashPattern: [2, 2]
      PathAngleArc {
        centerX: root.size / 2
        centerY: root.size / 2
        radiusX: root.size / 2 - 0.75
        radiusY: root.size / 2 - 0.75
        startAngle: -90
        sweepAngle: root.kind === "dashed" ? 360 : (root.kind === "spinner" ? 90 : 360 * Math.max(0, Math.min(1, root.value)))
      }
    }
    RotationAnimation on rotation {
      running: root.kind === "spinner" && root.visible && !Motion.reduceMotion
      loops: Animation.Infinite
      from: 0
      to: 360
      duration: Motion.loopSpinner
    }
  }
  // tick: a filled disc with a check
  Rectangle {
    visible: root.kind === "tick"
    anchors.fill: parent
    radius: width / 2
    color: root.ink
    Icon {
      anchors.centerIn: parent
      name: "check"
      size: Math.round(root.size * 0.72)
      stroke: 2.2
      color: Tokens.window
    }
  }
  Rectangle {
    visible: root.kind === "dot"
    anchors.centerIn: parent
    width: Math.round(root.size * 0.5)
    height: width
    radius: width / 2
    color: root.tone.length ? root.ink : Tokens.accent
  }
}
