.pragma library

// Phase 17 (the Katniss design system, a private Claude Design canvas, README → Color):
// every colour token derived from the Omarchy theme's background, foreground and accent. Pure (no
// QML types) so `scripts/thememodel-test.mjs` runs it under node against all 24 Omarchy themes.
//
// Colours are [r, g, b, a] with channels 0..1. Neutrals are foreground overlays (`a` < 1) drawn on
// the panel, which is the background at `panelAlpha` over the compositor's blur; so every contrast
// is checked on the worst ground: the overlay on the panel over a black and over a white backdrop.

// Overlay weights of the foreground, [dark, light] (design system README → Color → Neutrals).
var NEUTRALS = {
  surface1: [0.04, 0.035],
  surface2: [0.065, 0.055],
  selected: [0.10, 0.085],
  border: [0.10, 0.12],
  borderStrong: [0.20, 0.24]
}

// Status tones: fixed OKLCH hues (decision D3), L/C per mode; soft fills are the tone over the panel.
var TONE_HUES = { success: 150, warning: 70, danger: 25, info: 245 }
var TONE_LC = { dark: [0.80, 0.11], light: [0.47, 0.15] }
var SOFT_ALPHA = { dark: 0.15, light: 0.09 }

var AA = 4.5
var SOLVE = 4.6 // a margin over AA so rounding to 8-bit never lands under it

function hex(s) {
  var h = String(s || "").replace(/^#/, "")
  return [parseInt(h.slice(0, 2), 16) / 255, parseInt(h.slice(2, 4), 16) / 255, parseInt(h.slice(4, 6), 16) / 255, 1]
}

function toHex(c) {
  var out = "#"
  for (var i = 0; i < 3; i++) {
    var v = Math.max(0, Math.min(255, Math.round(c[i] * 255)))
    out += (v < 16 ? "0" : "") + v.toString(16)
  }
  return out
}

// `top` at `alpha` over the opaque `below`.
function over(top, alpha, below) {
  return [top[0] * alpha + below[0] * (1 - alpha), top[1] * alpha + below[1] * (1 - alpha), top[2] * alpha + below[2] * (1 - alpha), 1]
}

// `a` weighted `t` against `b` (t = 1 is all `a`).
function mix(a, b, t) {
  return over(a, t, b)
}

function channel(v) {
  return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)
}

function luminance(c) {
  return 0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2])
}

function contrast(a, b) {
  var la = luminance(a), lb = luminance(b)
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05)
}

function oklch(L, C, H) {
  var a = C * Math.cos(H * Math.PI / 180), b = C * Math.sin(H * Math.PI / 180)
  var l_ = L + 0.3963377774 * a + 0.2158037573 * b
  var m_ = L - 0.1055613458 * a - 0.0638541728 * b
  var s_ = L - 0.0894841775 * a - 1.2914855480 * b
  var l = l_ * l_ * l_, m = m_ * m_ * m_, s = s_ * s_ * s_
  var lin = [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
             -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
             -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s]
  var out = []
  for (var i = 0; i < 3; i++) {
    var x = lin[i]
    var v = x <= 0.0031308 ? 12.92 * x : 1.055 * Math.pow(x, 1 / 2.4) - 0.055
    out.push(Math.max(0, Math.min(1, v)))
  }
  out.push(1)
  return out
}

// The panel itself, opaque, over each backdrop the blur can show (one ground when it is solid).
function panels(bg, panelAlpha) {
  if (panelAlpha >= 1)
    return [[bg[0], bg[1], bg[2], 1]]
  return [over(bg, panelAlpha, [0, 0, 0, 1]), over(bg, panelAlpha, [1, 1, 1, 1])]
}

// The grounds an overlay of `fg` at `alpha` makes on the panel.
function grounds(fg, alpha, bg, panelAlpha) {
  return panels(bg, panelAlpha).map(function (p) { return alpha > 0 ? over(fg, alpha, p) : p })
}

function worst(color, gs) {
  var r = Infinity
  for (var i = 0; i < gs.length; i++)
    r = Math.min(r, contrast(color, gs[i]))
  return r
}

// The lightest-weight mix of `fg` toward `bg`, from `start` up, that reaches `need` on every ground.
function solveText(fg, bg, gs, need, start) {
  for (var t = start; t < 1; t += 0.01) {
    var c = mix(fg, bg, t)
    if (worst(c, gs) >= need)
      return { color: c, weight: Math.round(t * 100) / 100 }
  }
  return { color: [fg[0], fg[1], fg[2], 1], weight: 1 }
}

// The theme's mode: light when the background is bright (catppuccin-latte, flexoki-light, white…).
function isLight(bg) {
  return luminance(bg) > 0.4
}

// Every colour token for a theme. `theme` = {background, foreground, accent} hex strings.
function derive(theme, panelAlpha) {
  var pa = panelAlpha === undefined ? 0.94 : panelAlpha
  var bg = hex(theme.background), fg = hex(theme.foreground), acc = hex(theme.accent || theme.foreground)
  var light = isLight(bg)
  var m = light ? 1 : 0
  var t = { mode: light ? "light" : "dark", panelAlpha: pa }
  t.window = [bg[0], bg[1], bg[2], pa]
  for (var k in NEUTRALS)
    t[k] = [fg[0], fg[1], fg[2], NEUTRALS[k][m]]
  t.surfaceAlpha = {}
  for (var k2 in NEUTRALS)
    t.surfaceAlpha[k2] = NEUTRALS[k2][m]
  // Popovers are opaque: they float over content, not over the blur.
  t.raised = light ? [1, 1, 1, 1] : mix(fg, bg, 0.075)
  t.text = [fg[0], fg[1], fg[2], 1]
  var selectedGrounds = grounds(fg, NEUTRALS.selected[m], bg, pa)
  var surfaceGrounds = grounds(fg, NEUTRALS.surface1[m], bg, pa)
  var sec = solveText(fg, bg, selectedGrounds.concat([t.raised]), SOLVE, light ? 0.72 : 0.55)
  t.textSecondary = sec.color
  t.secondaryWeight = sec.weight
  var ter = solveText(fg, bg, surfaceGrounds, 3.0, light ? 0.52 : 0.35)
  t.textTertiary = ter.color
  t.tertiaryWeight = ter.weight
  t.accent = acc
  // Accent as text: toward the foreground (dark) or black (light) until it reads on the selection.
  var toward = light ? [0, 0, 0, 1] : fg
  var a = acc
  for (var s = 0; s <= 50 && worst(a, selectedGrounds.concat([t.raised])) < SOLVE; s++)
    a = mix(toward, acc, s / 50)
  t.accentText = a
  t.focus = a
  t.accentSoft = [acc[0], acc[1], acc[2], light ? 0.10 : 0.16]
  var cands = [bg, fg, [1, 1, 1, 1], [0, 0, 0, 1]]
  var best = cands[0]
  for (var i = 1; i < cands.length; i++)
    if (contrast(cands[i], acc) > contrast(best, acc))
      best = cands[i]
  t.onAccent = [best[0], best[1], best[2], 1]
  // The hue never moves; the lightness steps away from the ground (0.01 in OKLCH L) until the tone reads
  // on its own soft fill and on surface-1 (mid-dark themes like nord and everforest need a lighter tone).
  var lc = TONE_LC[t.mode], sa = SOFT_ALPHA[t.mode]
  var step = light ? -0.01 : 0.01
  for (var name in TONE_HUES) {
    var L = lc[0], c = oklch(L, lc[1], TONE_HUES[name])
    for (var tries = 0; tries < 30; tries++) {
      var softGrounds = panels(bg, pa).map(function (p) { return over(c, sa, p) })
      if (worst(c, softGrounds.concat(surfaceGrounds)) >= SOLVE)
        break
      L += step
      c = oklch(L, lc[1], TONE_HUES[name])
    }
    t[name] = c
    t[name + "Soft"] = [c[0], c[1], c[2], sa]
  }
  t.scrim = light ? [0x1b / 255, 0x1d / 255, 0x2b / 255, 0.6] : [0, 0, 0, 0.6]
  t.shadowRaised = light ? [20 / 255, 24 / 255, 40 / 255, 0.16] : [0, 0, 0, 0.6]
  t.shadowWindow = light ? [20 / 255, 24 / 255, 40 / 255, 0.18] : [0, 0, 0, 0.55]
  return t
}

// The ratios the design system promises (README → Color), each on its worst ground. The test asserts these.
function pairs(theme, panelAlpha) {
  var pa = panelAlpha === undefined ? 0.94 : panelAlpha
  var t = derive(theme, pa)
  var bg = hex(theme.background), fg = t.text
  var g = function (name) { return name === "raised" ? [t.raised] : grounds(fg, name === "window" ? 0 : t.surfaceAlpha[name], bg, pa) }
  var soft = function (tone) { return panels(bg, pa).map(function (p) { return over(t[tone], t[tone + "Soft"][3], p) }) }
  return {
    "text on selected": worst(t.text, g("selected")),
    "text on raised": worst(t.text, g("raised")),
    "text-secondary on selected": worst(t.textSecondary, g("selected")),
    "text-secondary on raised": worst(t.textSecondary, g("raised")),
    "text-tertiary on surface-1": worst(t.textTertiary, g("surface1")),
    "accent-text on selected": worst(t.accentText, g("selected")),
    "on-accent on accent": contrast(t.onAccent, t.accent),
    "focus on surface-1": worst(t.focus, g("surface1")),
    "success on success-soft": worst(t.success, soft("success")),
    "warning on warning-soft": worst(t.warning, soft("warning")),
    "danger on danger-soft": worst(t.danger, soft("danger")),
    "info on info-soft": worst(t.info, soft("info")),
    "success on surface-1": worst(t.success, g("surface1")),
    "danger on surface-1": worst(t.danger, g("surface1"))
  }
}

// The floor for each pair: 4.5 for text, 3 for marks (tertiary is for placeholders only; focus is a ring).
function floor(pair) {
  return /^text-tertiary|^focus/.test(pair) ? 3.0 : AA
}
