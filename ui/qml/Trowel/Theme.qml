pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// Omarchy token bridge. trowel-app and the gallery cannot import qs.Commons,
// so this singleton re-reads colors.toml + shell.toml with FileView watch.
// UI-DESIGN §2. Inside omarchy-shell, Color/Style are the live source too;
// these files are the same ones the shell loads, so a theme switch recolors both.
QtObject {
  id: root

  readonly property string home: Quickshell.env("HOME")
  readonly property string stateHome: home + "/.local/state"
  // TROWEL_THEME_DIR points the panel at another theme (the gallery renders each Omarchy theme this way).
  readonly property string currentThemePath: Quickshell.env("TROWEL_THEME_DIR") || (stateHome + "/omarchy/current/theme")

  property color foreground: "#cacccc"
  property color background: "#101315"
  property color accent: "#cacccc"
  property color urgent: "#a55555"
  property color muted: "#707880"

  property int cornerRadius: 12
  property int fontBase: 12
  property string fontFamily: "sans-serif"
  property string monoFamily: "monospace"
  property real selectedFillAlpha: 0.18
  property var shellValues: ({})

  // 0.94 with the compositor's blur: windows behind no longer show through the text (11.7; was 0.75).
  // The panel's opacity: Settings → Panel Background (solid 0.98, frosted 0.94, clear 0.80); Panel.qml sets it.
  property real panelAlpha: 0.94
  readonly property color panelFill: Qt.rgba(background.r, background.g, background.b, panelAlpha)
  // The right pane's card (Phase 13): one step above the panel so preview and list read as two places.
  readonly property color surface: Qt.rgba(foreground.r, foreground.g, foreground.b, 0.035)
  // Captions and hints: 62 % of the foreground, raised on themes where that is under WCAG AA (4.5:1)
  // on the panel (rose-pine, catppuccin-latte, gruvbox: 2.7-3.6). `scripts/contrast-check.py` is the
  // same algorithm and checks every Omarchy theme.
  readonly property real secondaryAlpha: Math.max(0.62, captionAlpha(foreground, background, panelAlpha))
  readonly property color secondary: Qt.rgba(foreground.r, foreground.g, foreground.b, secondaryAlpha)
  // Accent and red as *text* (glyphs, links, errors): the colour itself when it reads, else mixed toward
  // the foreground until it does. Fills and bars keep the pure colours.
  readonly property color accentText: legible(accent, foreground, background, selectedFillAlpha, panelAlpha)
  readonly property color urgentText: legible(urgent, foreground, background, 0, panelAlpha)
  readonly property color hairline: Qt.rgba(foreground.r, foreground.g, foreground.b, 0.14)
  readonly property color keycapFill: Qt.rgba(foreground.r, foreground.g, foreground.b, 0.07)
  readonly property color selectedFill: Qt.rgba(accent.r, accent.g, accent.b, selectedFillAlpha)
  // ---- Tokens (Phase 13): spacing, radii, state layers and semantic tones ----
  readonly property int space1: 4
  readonly property int space2: 8
  readonly property int space3: 12
  readonly property int space4: 16
  readonly property int space5: 24
  readonly property int radiusS: 6
  readonly property int radiusM: 8
  // Hover and pressed are fixed fractions of the foreground; selection is `selectedFill` (the shell's
  // `style.selected-fill-alpha`).
  readonly property real hoverAlpha: 0.06
  readonly property real pressedAlpha: 0.12
  readonly property color hoverFill: Qt.rgba(foreground.r, foreground.g, foreground.b, hoverAlpha)
  readonly property color shadowColor: Qt.rgba(0, 0, 0, luminance(background) > 0.4 ? 0.18 : 0.40)

  // A semantic tone as text: ok, warn, danger (red) or muted (the default caption).
  function tone(name) {
    if (name === "accent")
      return accentText
    if (name === "blue")
      return legible(brandSky, foreground, background, 0, panelAlpha)
    if (name === "ok")
      return legible(brandLeaf, foreground, background, 0, panelAlpha)
    if (name === "warn")
      return legible(brandAmber, foreground, background, 0, panelAlpha)
    if (name === "danger")
      return urgentText
    return secondary
  }

  // A chip's fill for a tone: the tone's colour at 16 %, so the text on it keeps its contrast.
  function toneFill(name) {
    var c = name === "danger" ? urgent : (name === "ok" ? brandLeaf : (name === "warn" ? brandAmber : (name === "accent" ? accent : (name === "blue" ? brandSky : foreground))))
    return Qt.rgba(c.r, c.g, c.b, name === "" || name === "muted" ? 0.08 : 0.16)
  }

  readonly property color brandSky: "#6FA8DC"
  readonly property color brandAmber: "#F2A22A"
  readonly property color brandEmber: "#D97B1A"
  readonly property color brandMoss: "#356652"
  readonly property color brandLeaf: "#4F8058"
  readonly property color brandSprout: "#A2C78E"

  readonly property int querySize: Math.round(fontBase * 1.67)
  readonly property int queryCodeSize: Math.round(fontBase * 1.42)
  readonly property int rowTitleSize: Math.round(fontBase * 1.08)
  readonly property int captionSize: Math.round(fontBase * 0.92)
  readonly property int groupSize: Math.round(fontBase * 0.83)
  readonly property int emptyTitleSize: Math.round(fontBase * 1.25)
  readonly property int emptyIconSize: Math.round(fontBase * 2.3)

  function alpha(c, a) {
    return Qt.rgba(c.r, c.g, c.b, a)
  }

  function innerRadius(outer) {
    var r = Math.max(Number(outer), 0)
    return Math.round(r * 0.45)
  }

  // ---- WCAG contrast (black and white behind the panel bound what its text sits on) ----
  function channel(v) {
    return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)
  }

  function luminance(c) {
    return 0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
  }

  function contrast(a, b) {
    var la = luminance(a)
    var lb = luminance(b)
    return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05)
  }

  function over(top, alpha, below) {
    return Qt.rgba(top.r * alpha + below.r * (1 - alpha), top.g * alpha + below.g * (1 - alpha), top.b * alpha + below.b * (1 - alpha), 1)
  }

  function mix(a, b, t) {
    return Qt.rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, 1)
  }

  // The smallest alpha (0.05 steps) at which `fg` over the panel reaches AA on both backdrops.
  function captionAlpha(fg, bg, panel) {
    var panels = [over(bg, panel, Qt.rgba(0, 0, 0, 1)), over(bg, panel, Qt.rgba(1, 1, 1, 1))]
    for (var step = 30; step <= 100; step += 5) {
      var a = step / 100
      if (Math.min(contrast(over(fg, a, panels[0]), panels[0]), contrast(over(fg, a, panels[1]), panels[1])) >= 4.5)
        return a
    }
    return 1
  }

  // `color` as text on the panel (over a `fillAlpha` tint of itself when it sits on a selection),
  // mixed toward `fg` in 5 % steps until it reaches AA on both backdrops.
  function legible(color, fg, bg, fillAlpha, panel) {
    var panels = [over(bg, panel, Qt.rgba(0, 0, 0, 1)), over(bg, panel, Qt.rgba(1, 1, 1, 1))]
    for (var step = 0; step <= 20; step++) {
      var c = mix(color, fg, step / 20)
      var ok = true
      for (var i = 0; i < 2; i++) {
        var ground = fillAlpha > 0 ? over(color, fillAlpha, panels[i]) : panels[i]
        if (contrast(c, ground) < 4.5)
          ok = false
      }
      if (ok)
        return c
    }
    return fg
  }

  function panelRadius() {
    return Math.max(cornerRadius, 0)
  }

  function hairlineWidth() {
    var dpr = 1
    if (typeof Screen !== "undefined" && Screen.devicePixelRatio)
      dpr = Screen.devicePixelRatio
    return 1 / dpr
  }

  function loadColors(raw) {
    var lines = String(raw || "").split("\n")
    var foundAccent = false
    var foundMuted = false
    var loadedForeground = false
    var loadedBackground = false
    var color0Value = ""
    var color4Value = ""
    var color7Value = ""
    var color8Value = ""
    for (var i = 0; i < lines.length; i++) {
      var match = lines[i].match(/^\s*([A-Za-z0-9_-]+)\s*=\s*["']?(#[0-9A-Fa-f]{6})/)
      if (!match)
        continue
      if (match[1] === "foreground") {
        foreground = match[2]
        loadedForeground = true
      } else if (match[1] === "background") {
        background = match[2]
        loadedBackground = true
      } else if (match[1] === "accent") {
        accent = match[2]
        foundAccent = true
      } else if (match[1] === "muted") {
        muted = match[2]
        foundMuted = true
      } else if (match[1] === "color0")
        color0Value = match[2]
      else if (match[1] === "color4")
        color4Value = match[2]
      else if (match[1] === "color7")
        color7Value = match[2]
      else if (match[1] === "color8")
        color8Value = match[2]
      else if (match[1] === "red" || match[1] === "color1")
        urgent = match[2]
    }
    if (!loadedBackground && color0Value.length > 0)
      background = color0Value
    if (!loadedForeground && color7Value.length > 0)
      foreground = color7Value
    if (!foundAccent && color4Value.length > 0)
      accent = color4Value
    if (!foundMuted)
      muted = color8Value.length > 0 ? color8Value : foreground
  }

  function parseShell(raw) {
    var parsed = {}
    var text = String(raw || "")
    if (!text)
      return parsed
    var lines = text.split("\n")
    var section = ""
    for (var i = 0; i < lines.length; i++) {
      var line = lines[i].replace(/^\s+|\s+$/g, "")
      if (!line || line.charAt(0) === "#")
        continue
      var sectionMatch = line.match(/^\[([A-Za-z0-9_-]+)\]\s*(#.*)?$/)
      if (sectionMatch) {
        section = sectionMatch[1]
        continue
      }
      var stringKv = line.match(/^([A-Za-z0-9_-]+)\s*=\s*["']([^"']+)["']\s*(#.*)?$/)
      var numKv = line.match(/^([A-Za-z0-9_-]+)\s*=\s*(-?\d+(?:\.\d+)?)\s*(#.*)?$/)
      var kv = stringKv || numKv
      if (!kv || !section)
        continue
      parsed[section + "." + kv[1]] = kv[2]
    }
    return parsed
  }

  function applyShell(raw) {
    var v = parseShell(raw)
    shellValues = v
    var base = Number(v["font.base-size"])
    if (isFinite(base) && base > 0)
      fontBase = Math.round(base)
    if (typeof v["font.family"] === "string" && v["font.family"].length)
      fontFamily = v["font.family"]
    if (typeof v["font.mono"] === "string" && v["font.mono"].length)
      monoFamily = v["font.mono"]
    var alpha = Number(v["style.selected-fill-alpha"])
    if (isFinite(alpha) && alpha >= 0)
      selectedFillAlpha = alpha
  }

  property FileView colorsFile: FileView {
    path: root.currentThemePath + "/colors.toml"
    watchChanges: true
    printErrors: false
    onLoaded: root.loadColors(text())
    onFileChanged: reload()
  }

  property FileView shellFile: FileView {
    path: root.currentThemePath + "/shell.toml"
    watchChanges: true
    printErrors: false
    onLoaded: root.applyShell(text())
    onFileChanged: reload()
    onLoadFailed: root.applyShell("")
  }

  property FileView userShellFile: FileView {
    path: root.home + "/.config/omarchy/shell.toml"
    watchChanges: true
    printErrors: false
    onLoaded: root.applyShell((root.shellFile.text() || "") + "\n" + text())
    onFileChanged: reload()
    onLoadFailed: {}
  }
}
