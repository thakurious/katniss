pragma Singleton
import QtQuick
import Quickshell.Io

// UI-DESIGN §4, reviewed in Phase 13 (open 120, highlight 80, preview cross-fade 90). Every duration becomes 0 when reduce_motion is on.
QtObject {
  id: root

  property bool reduceMotion: false
  readonly property int openMs: ms(120)
  readonly property int closeMs: ms(90)
  readonly property int heightMs: ms(160)
  readonly property int highlightMs: ms(80)
  readonly property int swapMs: ms(80)
  readonly property int previewMs: ms(90)
  readonly property int thumbMs: ms(100)
  readonly property int foldMs: ms(160)
  readonly property int hairlineLoopMs: ms(900)
  readonly property int progressMs: ms(250)
  readonly property int hoverMs: ms(80)

  readonly property int openEasing: Easing.OutCubic
  readonly property int closeEasing: Easing.InCubic
  readonly property int heightEasing: Easing.OutQuint
  readonly property int highlightEasing: Easing.OutCubic
  readonly property int foldEasing: Easing.OutQuint

  // ---- Phase 17: the design system's motion (README → Motion, section Motion) ----
  // instant 60 (selection, hover), fast 120 (detail swap, popovers, tabs), base 160 (window, push/pop,
  // toast), slow 240 (sheets). Reduce Motion zeroes them; crossfades keep 60 so content never pops.
  readonly property int instant: ms(60)
  readonly property int fast: ms(120)
  readonly property int base: ms(160)
  readonly property int slow: ms(240)
  readonly property int crossfade: root.reduceMotion ? 60 : 120
  // For `easing.type: Easing.Bezier; easing.bezierCurve: Motion.easeOut`.
  readonly property var easeOut: [0.16, 1, 0.3, 1, 1, 1]
  readonly property var easeIn: [0.4, 0, 1, 1, 1, 1]
  readonly property var easeStandard: [0.2, 0, 0, 1, 1, 1]
  // Loops (design system 03-motion: only progress loops). Not scaled by Reduce Motion: a loop stops instead.
  readonly property int loopLoadingBar: 1100
  readonly property int loopShimmer: 1200
  readonly property int loopThinking: 1600
  readonly property int loopRecording: 1400
  readonly property int loopSpinner: 800

  // ---- her face on the Island (A17.12, design system 03-motion → VoiceIsland) ----
  readonly property int voiceSummonMs: ms(620)
  readonly property int voiceStepMs: ms(260)
  readonly property int voiceWordMs: ms(140)
  readonly property int voiceChoiceMs: ms(1100)
  readonly property int voiceChoiceStaggerMs: ms(140)
  readonly property int voiceDrainMs: ms(700)
  readonly property int voiceTickDelayMs: ms(380)
  readonly property int voiceShakeMs: ms(380)
  // Loops: the comet around the edge, the iris while she works. They stop under Reduce Motion.
  readonly property int loopEdgeSweep: 3200
  readonly property int loopIris: 2400
  // The ribbon's drift (shader time units a second) and the level's envelope.
  readonly property real ribbonYouSpeed: 2.4
  readonly property real ribbonHerSpeed: 3.6
  readonly property real levelAttackMs: 40
  readonly property real levelReleaseMs: 160
  // Her words light at about the pace she speaks (the voice's measured 13-15 characters a second).
  readonly property real voiceCharsPerSec: 14

  function ms(n) {
    return root.reduceMotion ? 0 : n
  }

  property Process gsettings: Process {
    command: ["gsettings", "get", "org.gnome.desktop.interface", "enable-animations"]
    running: true
    stdout: SplitParser {
      onRead: function (line) {
        var s = String(line).replace(/^\s+|\s+$/g, "")
        if (s === "false" || s === "'false'")
          root.reduceMotion = true
      }
    }
  }
}
