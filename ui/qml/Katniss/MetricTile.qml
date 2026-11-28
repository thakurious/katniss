import QtQuick

// One tile of a `metrics` block (design system → Content rendering, `metrics`; Phase 17.Q): the label in `caption`
// `textSecondary`, the value in `numeric` at 15/20 (tabular; the tone's colour when it has one), an optional one-line
// hint in `textTertiary`, and an optional sparkline: the samples as a 1.5 px line in the tone's colour (else `accent`)
// over its soft fill, on a `border` baseline. A 1 px `border` outline, `radiusMd`, 10 × 12 padding. The Process
// Monitor's CPU/GPU/Memory/Disk cells are these tiles too (ProcPane), so the two look the same.
Rectangle {
  id: root
  property string label: ""
  property string value: ""
  property string tone: ""
  property string hint: ""
  property var values: []
  // The scale's top (0: the largest sample) and how many samples span the width (0: as many as there are), so a
  // filling 60 s history grows in from the right.
  property real max: 0
  property int samples: 0
  // Rows of a block keep their tiles the same height: the block says whether any tile in it has a hint or a line.
  property bool hintRoom: hint.length > 0
  property bool sparkRoom: (values || []).length > 1

  readonly property bool toned: root.tone.length > 0 && root.tone !== "neutral"
  readonly property color lineColor: root.toned ? Tokens.tone(root.tone) : Tokens.accent
  readonly property color fillColor: root.toned ? Tokens.toneSoft(root.tone) : Tokens.accentSoft
  readonly property real valueSize: Math.round(15 * Type.scale)
  readonly property real valueLine: Math.round(20 * Type.scale)
  readonly property real sparkHeight: Tokens.px(28)

  implicitHeight: Tokens.px(10) * 2 + Type.caption.lineHeight + Tokens.px(2) + root.valueLine + (root.hintRoom ? Type.caption.lineHeight : 0) + (root.sparkRoom ? Tokens.px(6) + root.sparkHeight : 0)
  radius: Tokens.radiusMd
  color: "transparent"
  border.width: 1
  border.color: Tokens.border

  Column {
    id: body
    x: Tokens.px(12)
    y: Tokens.px(10)
    width: root.width - Tokens.px(24)
    spacing: 0
    Text {
      width: parent.width
      text: root.label
      textFormat: Text.PlainText
      elide: Text.ElideRight
      color: Tokens.textSecondary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: Type.features
      lineHeightMode: Text.FixedHeight
      lineHeight: Type.caption.lineHeight
    }
    Item {
      width: 1
      height: Tokens.px(2)
    }
    Text {
      width: parent.width
      text: root.value.length ? root.value : "—"
      textFormat: Text.PlainText
      elide: Text.ElideRight
      color: root.toned ? Tokens.tone(root.tone) : Tokens.text
      font.family: Type.numeric.family
      font.pixelSize: root.valueSize
      font.weight: Type.numeric.weight
      font.features: {
        "tnum": 1
      }
      lineHeightMode: Text.FixedHeight
      lineHeight: root.valueLine
    }
    Text {
      visible: root.hintRoom
      width: parent.width
      text: root.hint
      textFormat: Text.PlainText
      elide: Text.ElideRight
      color: Tokens.textTertiary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: Type.features
      lineHeightMode: Text.FixedHeight
      lineHeight: Type.caption.lineHeight
    }
  }

  Canvas {
    id: canvas
    visible: root.sparkRoom
    x: Tokens.px(12)
    width: root.width - Tokens.px(24)
    height: root.sparkHeight
    anchors.bottom: parent.bottom
    anchors.bottomMargin: Tokens.px(10)
    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      var v = (root.values || []).filter(function (x) {
        return typeof x === "number" && isFinite(x)
      })
      // A tile that has no samples (another tile of the row has a line) stays empty.
      if (!v.length)
        return
      ctx.strokeStyle = Tokens.border
      ctx.lineWidth = 1
      ctx.beginPath()
      ctx.moveTo(0, height - 0.5)
      ctx.lineTo(width, height - 0.5)
      ctx.stroke()
      if (v.length < 2)
        return
      var top = root.max > 0 ? root.max : Math.max.apply(null, v.concat([1e-9]))
      var bottom = Math.min(0, Math.min.apply(null, v))
      var span = Math.max(1e-9, top - bottom)
      var n = Math.max(v.length, root.samples)
      var step = width / Math.max(1, n - 1)
      var x0 = width - (v.length - 1) * step
      ctx.beginPath()
      for (var i = 0; i < v.length; i++) {
        var x = x0 + i * step
        var y = height - 1 - (height - 2) * Math.max(0, Math.min(1, (v[i] - bottom) / span))
        if (i === 0)
          ctx.moveTo(x, y)
        else
          ctx.lineTo(x, y)
      }
      ctx.strokeStyle = root.lineColor
      ctx.lineWidth = 1.5
      ctx.lineJoin = "round"
      ctx.stroke()
      ctx.lineTo(width, height)
      ctx.lineTo(x0, height)
      ctx.closePath()
      ctx.fillStyle = root.fillColor
      ctx.fill()
    }
  }

  onValuesChanged: canvas.requestPaint()
  onWidthChanged: canvas.requestPaint()
  onLineColorChanged: canvas.requestPaint()
  onFillColorChanged: canvas.requestPaint()
  onMaxChanged: canvas.requestPaint()
}
