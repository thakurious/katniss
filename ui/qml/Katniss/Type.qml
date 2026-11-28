pragma Singleton
import QtQuick

// Phase 17: the design system's type (README → Type, decision D2). The interface is Inter with cv11 and
// ss01, data is JetBrains Mono; when either is not installed the Omarchy font takes its place. Sizes are at
// Omarchy font base 12 and scale with it. Weights 400, 500 and 600 only.
//
// Use: `font.family: Type.sans; font.pixelSize: Type.rowTitle.size; font.weight: Type.rowTitle.weight;
// lineHeight: Type.rowTitle.lineHeight; lineHeightMode: Text.FixedHeight`, or `Type.apply(item, Type.body)`.
QtObject {
  id: root

  function firstInstalled(names, fallback) {
    var have = Qt.fontFamilies()
    for (var i = 0; i < names.length; i++)
      if (have.indexOf(names[i]) >= 0)
        return names[i]
    return fallback
  }

  readonly property string sans: firstInstalled(["Inter Variable", "Inter"], Theme.fontFamily)
  readonly property string mono: firstInstalled(["JetBrains Mono", "JetBrainsMono Nerd Font", "JetBrainsMono NF"], Theme.monoFamily)
  readonly property bool interInstalled: sans === "Inter Variable" || sans === "Inter"
  // Inter's alternate 1, open digits and straight-sided a (cv11, ss01); nothing for other faces.
  readonly property var features: interInstalled ? ({
      "cv11": 1,
      "ss01": 1
    }) : ({})

  readonly property real scale: Theme.fontBase / 12
  function style(size, lineHeight, weight, tracking, family) {
    return {
      "size": Math.round(size * scale),
      "lineHeight": Math.round(lineHeight * scale),
      "weight": weight,
      "tracking": tracking || 0,
      "family": family || sans
    }
  }

  readonly property var query: style(17, 24, Font.Normal)
  readonly property var titleLg: style(18, 24, Font.DemiBold, -0.01)
  readonly property var heading: style(15, 20, Font.DemiBold)
  readonly property var subheading: style(13, 20, Font.DemiBold)
  readonly property var rowTitle: style(13, 18, Font.Medium)
  readonly property var body: style(13, 20, Font.Normal)
  readonly property var label: style(12, 16, Font.Medium)
  readonly property var caption: style(12, 16, Font.Normal)
  readonly property var section: style(11, 16, Font.DemiBold, 0.02)
  readonly property var keycap: style(11, 14, Font.Medium)
  readonly property var code: style(12, 18, Font.Normal, 0, mono)
  readonly property var numeric: style(12, 16, Font.Medium, 0, mono)
  readonly property var numericLg: style(32, 36, Font.Medium, 0, mono)

  // Sets family, size, weight, tracking (em → px), features and a fixed line height on a Text-like item.
  function apply(item, s) {
    item.font.family = s.family
    item.font.pixelSize = s.size
    item.font.weight = s.weight
    item.font.letterSpacing = s.tracking * s.size
    if (s.family === root.sans)
      item.font.features = root.features
    if (item.lineHeightMode !== undefined) {
      item.lineHeightMode = Text.FixedHeight
      item.lineHeight = s.lineHeight
    }
  }
}
