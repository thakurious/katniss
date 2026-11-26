import QtQuick

// One cell of the Process Monitor's metrics block (05-views-trowel → Process Monitor): the label in `caption`
// `textSecondary`, the latest value in `numeric` (tabular), and the last 60 samples as a line with a soft fill on a
// `border` baseline, scaled to `max` (or the largest sample).
Item {
  id: root
  property var values: []
  property real max: 0
  property string label: ""
  property string caption: ""
  implicitHeight: Tokens.px(16) + Tokens.px(18) + Tokens.px(6) + Tokens.px(32)

  Text {
    id: head
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    text: root.label
    elide: Text.ElideRight
    color: Tokens.textSecondary
    font.family: Type.caption.family
    font.pixelSize: Type.caption.size
    font.features: Type.features
  }
  Text {
    id: value
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: head.bottom
    anchors.topMargin: 2
    text: root.caption
    elide: Text.ElideRight
    color: Tokens.text
    font.family: Type.numeric.family
    font.pixelSize: Type.body.size
    font.weight: Type.numeric.weight
    font.features: {
      "tnum": 1
    }
  }

  Canvas {
    id: canvas
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: value.bottom
    anchors.topMargin: Tokens.px(6)
    anchors.bottom: parent.bottom
    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      var v = root.values || []
      ctx.strokeStyle = Tokens.border
      ctx.lineWidth = 1
      ctx.beginPath()
      ctx.moveTo(0, height - 0.5)
      ctx.lineTo(width, height - 0.5)
      ctx.stroke()
      if (v.length < 2)
        return
      var top = root.max > 0 ? root.max : Math.max.apply(null, v.concat([1e-9]))
      var step = width / 59
      var x0 = width - (v.length - 1) * step
      ctx.beginPath()
      for (var i = 0; i < v.length; i++) {
        var x = x0 + i * step
        var y = height - 1 - (height - 2) * Math.min(1, v[i] / top)
        if (i === 0)
          ctx.moveTo(x, y)
        else
          ctx.lineTo(x, y)
      }
      ctx.strokeStyle = Tokens.accent
      ctx.lineWidth = 1.5
      ctx.lineJoin = "round"
      ctx.stroke()
      ctx.lineTo(width, height)
      ctx.lineTo(x0, height)
      ctx.closePath()
      ctx.fillStyle = Tokens.accentSoft
      ctx.fill()
    }
  }

  onValuesChanged: canvas.requestPaint()
  onWidthChanged: canvas.requestPaint()
  Connections {
    target: Tokens
    function onAccentChanged() {
      canvas.requestPaint()
    }
  }
}
