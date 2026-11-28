import QtQuick
import QtQuick.Shapes

// Phase 17.B: a 14 px ring with a turning arc (component Toast, progress). Still under Reduce Motion.
Item {
  id: root
  property bool running: true
  property int size: Tokens.px(14)
  property color color: Tokens.text
  width: size
  height: size
  Rectangle {
    anchors.fill: parent
    radius: width / 2
    color: "transparent"
    border.width: 1.5
    border.color: Tokens.borderStrong
  }
  Shape {
    id: arc
    anchors.fill: parent
    preferredRendererType: Shape.CurveRenderer
    ShapePath {
      strokeColor: root.color
      strokeWidth: 1.5
      fillColor: "transparent"
      capStyle: ShapePath.RoundCap
      PathAngleArc {
        centerX: root.size / 2
        centerY: root.size / 2
        radiusX: root.size / 2 - 0.75
        radiusY: root.size / 2 - 0.75
        startAngle: -90
        sweepAngle: 90
      }
    }
    RotationAnimation on rotation {
      running: root.running && root.visible && !Motion.reduceMotion
      loops: Animation.Infinite
      from: 0
      to: 360
      duration: Motion.loopSpinner
    }
  }
}
