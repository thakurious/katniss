pragma ComponentBehavior: Bound
import QtQuick

// A `metrics` block (design system → Content rendering; Phase 17.Q): 1–4 MetricTiles in a row, 8 px apart, five or
// more wrapping into rows of four. `items` are the block's `[{label, value, tone?, hint?, sparkline?}]`, and may also
// carry `max` and `samples` (the Process Monitor's fixed 0–100 % scale and 60 s window). Every tile of the block
// keeps the same height, so a row never staggers.
Grid {
  id: root
  property var items: []
  readonly property int count: root.items ? root.items.length : 0
  readonly property int perRow: Math.max(1, Math.min(4, root.count))
  readonly property real tileWidth: Math.floor((root.width - (root.perRow - 1) * root.columnSpacing) / root.perRow)
  readonly property bool anyHint: (root.items || []).some(function (m) {
    return !!m && !!m.hint
  })
  readonly property bool anySpark: (root.items || []).some(function (m) {
    return !!m && !!m.sparkline && m.sparkline.length > 1
  })

  columns: root.perRow
  columnSpacing: Tokens.px(8)
  rowSpacing: Tokens.px(8)

  Repeater {
    model: root.count
    delegate: MetricTile {
      required property int index
      readonly property var m: root.items[index] || ({})
      width: root.tileWidth
      label: m.label || ""
      value: m.value !== undefined && m.value !== null ? String(m.value) : ""
      tone: m.tone || ""
      hint: m.hint || ""
      values: m.sparkline || []
      max: m.max || 0
      samples: m.samples || 0
      hintRoom: root.anyHint
      sparkRoom: root.anySpark
    }
  }
}
