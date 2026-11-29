import QtQuick

// Her filament in the panel (PLAN A17.5, design system 06-views-katniss → Assistant): the hairline under the search bar
// carries the same light as the Island while a view that declares `presence: "voice"` is open. The person's voice
// moves in it while they talk (textSecondary), a comet runs along it while she works, her accent pulses in it while she
// speaks, and it holds a still accent line while she waits for an answer or a yes. Otherwise it is the plain hairline.
// Quiet and Reduce Motion: a still line. Drawn by the same ribbon shader as the Island; nothing runs at rest.
Item {
  id: root
  // The `voice` block of the Island's katniss.voice activity (null: no conversation), and the levels.
  property var voice: null
  property real micLevel: 0
  property real speechLevel: 0
  property real micAt: 0
  property real speechAt: 0
  property bool reduceMotion: Motion.reduceMotion

  readonly property string state0: root.voice && root.voice.state ? String(root.voice.state) : ""
  readonly property bool quiet: !!(root.voice && root.voice.quiet)
  property real now: Date.now()
  readonly property bool speaking: root.now - root.speechAt < 350
  readonly property string look: {
    if (!root.voice || root.voice.folded)
      return ""
    if (root.speaking && !root.quiet)
      return "her"
    if (root.state0 === "listening")
      return "you"
    if (root.state0 === "working" || root.state0 === "heard")
      return "comet"
    if (root.state0 === "asking" || root.state0 === "confirm")
      return "line"
    return ""
  }
  readonly property bool moving: root.visible && !root.quiet && !root.reduceMotion && (root.look === "you" || root.look === "her" || root.look === "comet")
  property real time: 0
  property real level: 0

  implicitHeight: Tokens.px(14)
  visible: root.look.length > 0

  FrameAnimation {
    running: root.moving
    onTriggered: {
      var dt = frameTime * 1000
      root.now = Date.now()
      root.time += frameTime
      var target = root.look === "you" ? (root.now - root.micAt < 250 ? root.micLevel : 0) : (root.now - root.speechAt < 250 ? root.speechLevel : 0)
      root.level += (target - root.level) * (1 - Math.exp(-dt / (target > root.level ? Motion.levelAttackMs : Motion.levelReleaseMs)))
    }
  }
  Timer {
    interval: 200
    repeat: true
    running: root.voice !== null && !root.moving
    onTriggered: root.now = Date.now()
  }

  ShaderEffect {
    anchors.fill: parent
    visible: root.look === "you" || root.look === "her"
    property real level: root.reduceMotion || root.quiet ? 0 : root.level
    property real speed: root.look === "her" ? Motion.ribbonHerSpeed : Motion.ribbonYouSpeed
    property real calm: root.reduceMotion || root.quiet ? 1 : 0
    property color tint: root.look === "her" ? Tokens.accent : Tokens.textSecondary
    property real time: root.time
    property real w: width
    property real h: height
    fragmentShader: Qt.resolvedUrl("shaders/ribbon.frag.qsb")
  }

  // Working: a comet of her accent runs along the hairline.
  Item {
    anchors.fill: parent
    visible: root.look === "comet"
    clip: true
    Rectangle {
      id: comet
      width: parent.width * 0.22
      height: 2
      radius: height / 2
      anchors.verticalCenter: parent.verticalCenter
      x: root.moving ? -width : (parent.width - width) / 2
      gradient: Gradient {
        orientation: Gradient.Horizontal
        GradientStop {
          position: 0
          color: "transparent"
        }
        GradientStop {
          position: 1
          color: Tokens.accent
        }
      }
      NumberAnimation on x {
        from: -comet.width
        to: root.width
        duration: Motion.loopEdgeSweep * 0.75
        loops: Animation.Infinite
        running: root.look === "comet" && root.moving
      }
    }
  }

  // Waiting for the person: a still line of her accent, fading at both ends.
  Rectangle {
    visible: root.look === "line" || (root.look !== "" && (root.reduceMotion || root.quiet) && root.look !== "you" && root.look !== "her")
    anchors.verticalCenter: parent.verticalCenter
    width: parent.width
    height: 1
    gradient: Gradient {
      orientation: Gradient.Horizontal
      GradientStop {
        position: 0
        color: "transparent"
      }
      GradientStop {
        position: 0.2
        color: Tokens.accent
      }
      GradientStop {
        position: 0.8
        color: Tokens.accent
      }
      GradientStop {
        position: 1
        color: "transparent"
      }
    }
  }
}
