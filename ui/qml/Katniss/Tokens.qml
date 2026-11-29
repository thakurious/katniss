pragma Singleton
import QtQuick
import "ThemeModel.js" as Model

// Phase 17: the design system's tokens (a private Claude Design canvas, README → Visual
// foundations), derived live from the Omarchy theme that Theme.qml loads. New and restyled components use
// these; Theme.qml's older tokens stay until the last component that reads them is ported, then go.
QtObject {
  id: root

  // ---- colour: ThemeModel.derive on the theme's background, foreground, accent and the panel opacity ----
  readonly property var model: Model.derive({
    "background": String(Theme.background),
    "foreground": String(Theme.foreground),
    "accent": String(Theme.accent)
  }, Theme.panelAlpha)

  function rgba(c) {
    return Qt.rgba(c[0], c[1], c[2], c[3])
  }

  readonly property bool light: model.mode === "light"
  readonly property color window: rgba(model.window)
  readonly property color surface1: rgba(model.surface1)
  readonly property color surface2: rgba(model.surface2)
  readonly property color selected: rgba(model.selected)
  readonly property color raised: rgba(model.raised)
  readonly property color border: rgba(model.border)
  readonly property color borderStrong: rgba(model.borderStrong)
  readonly property color text: rgba(model.text)
  readonly property color textSecondary: rgba(model.textSecondary)
  readonly property color textTertiary: rgba(model.textTertiary)
  readonly property color accent: rgba(model.accent)
  readonly property color accentText: rgba(model.accentText)
  readonly property color accentSoft: rgba(model.accentSoft)
  // The design token "on-accent". Not `onAccent`: QML reads on+Capital as a signal handler and never binds it.
  readonly property color textOnAccent: rgba(model.onAccent)
  readonly property color focus: rgba(model.focus)
  readonly property color success: rgba(model.success)
  readonly property color successSoft: rgba(model.successSoft)
  readonly property color warning: rgba(model.warning)
  readonly property color warningSoft: rgba(model.warningSoft)
  readonly property color danger: rgba(model.danger)
  readonly property color dangerSoft: rgba(model.dangerSoft)
  readonly property color info: rgba(model.info)
  readonly property color infoSoft: rgba(model.infoSoft)
  readonly property color scrim: rgba(model.scrim)
  readonly property color shadowRaised: rgba(model.shadowRaised)
  readonly property color shadowWindow: rgba(model.shadowWindow)
  // Transcript speakers cycle through these (design system: speaker-1…4).
  // ---- the Island (design system README: its own fixed near-black palette) and her face on it (A17.12) ----
  readonly property color islandFill: "#0b0b0d"
  readonly property color islandInk: "#f4f4f5"
  readonly property color islandDim: "#a1a1aa"
  // The person's voice: a fixed cold white, so it never reads as hers.
  readonly property color islandYou: "#e6edff"
  // Her light: the theme accent's hue, saturation at least 78 %, lightness 72 % (over 8:1 on the fill in every
  // theme). A grey accent has no hue: an ember (hue 0.04) stands in.
  readonly property real islandHue: accent.hslHue < 0 ? 0.04 : accent.hslHue
  readonly property real islandSat: Math.max(accent.hslSaturation, 0.78)
  readonly property color islandGlow: Qt.hsla(islandHue, islandSat, 0.72, 1)
  readonly property color islandGlowSoft: Qt.hsla(islandHue, islandSat, 0.72, 0.22)
  readonly property color islandGlowText: Qt.hsla(islandHue, islandSat, 0.80, 1)
  readonly property color islandSuccess: "#9ee6b4"
  readonly property color islandWarning: "#f2c48d"
  readonly property color islandTrack: Qt.rgba(islandInk.r, islandInk.g, islandInk.b, 0.1)
  readonly property color islandTrackHover: Qt.rgba(islandInk.r, islandInk.g, islandInk.b, 0.18)

  readonly property var speakers: [info, success, warning, accentText]

  // A tone by name, as the protocol and rows name them: text colour and soft fill.
  function tone(name) {
    switch (name) {
    case "accent":
      return accentText
    case "success":
      return success
    case "warning":
      return warning
    case "danger":
      return danger
    case "info":
      return info
    default:
      return textSecondary
    }
  }
  function toneSoft(name) {
    switch (name) {
    case "accent":
      return accentSoft
    case "success":
      return successSoft
    case "warning":
      return warningSoft
    case "danger":
      return dangerSoft
    case "info":
      return infoSoft
    default:
      return surface2
    }
  }

  // ---- size: every length is at Omarchy font base 12 and scales by base / 12 ----
  readonly property real scale: Theme.fontBase / 12
  function px(n) {
    return Math.round(n * scale)
  }

  readonly property int spaceHalf: 2
  readonly property int space1: 4
  readonly property int space1h: 6
  readonly property int space2: 8
  readonly property int space3: 12
  readonly property int space4: 16
  readonly property int space5: 20
  readonly property int space6: 24
  readonly property int space8: 32

  // Radii nest window → popover → row → control → tag; a theme with corner radius 0 squares them all.
  readonly property bool square: Theme.cornerRadius <= 0
  readonly property int radiusXs: square ? 0 : 4
  readonly property int radiusSm: square ? 0 : 6
  readonly property int radiusMd: square ? 0 : 8
  readonly property int radiusLg: square ? 0 : 10
  readonly property int radiusWindow: square ? 0 : 12
  readonly property int radiusFull: 999

  readonly property int windowWidth: px(820)
  readonly property int windowHeight: px(520)
  readonly property int listWidth: px(328)
  readonly property int searchBarHeight: px(52)
  readonly property int scopeBarHeight: px(36)
  readonly property int actionBarHeight: px(40)
  readonly property int rowHeight: px(36)
  readonly property int richRowHeight: px(48)
  readonly property int sectionHeight: px(28)
  readonly property int controlHeight: px(30)
  readonly property int iconSize: px(16)
  readonly property int rowIconSize: px(20)
  readonly property int keycapHeight: px(20)
  // Icons keep a 1.75 px stroke at every size (design system → Iconography).
  readonly property real iconStroke: 1.75
}
