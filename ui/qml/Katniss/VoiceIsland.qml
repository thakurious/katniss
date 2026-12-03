pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Shapes

// Her face (PLAN A17.12, design system components/VoiceIsland): the Island while the person talks to Katniss. One
// thread of light lives in the pill. The person's voice is drawn in cold white (Tokens.islandYou), hers in the theme
// accent lifted into a glow (Tokens.islandGlow). Listening, the thread is a ribbon that follows the mic; working, it
// leaves the centre and runs the edge like a comet; speaking, it pulses with her voice as it is heard while her words
// light up; asking, it splits into the choices; done, it drains into a tick and the pill folds by itself.
// Everything is drawn by the GPU (two ShaderEffects), animates only while something moves, and is still and silent
// when `voice.quiet` (Do Not Disturb, a recorded call) or under Reduce Motion (a still glow that steps with the level).
//
// The daemon's `voice` block (`island-voice`): {state, text, heard, fixes[{heard, meant}], steps[], tools[{name, icon,
// done}], choices[], buttons[], tone, quiet, folded, conversation, proposal}. Buttons are ops (D40); the IslandView
// sends them as island actions (`stop`, `send`, `cancel`, `undo`, `choice:N`; Show opens the Assistant view).
Item {
  id: root
  property var voice: ({})
  property string title: ""
  property var actions: []
  // 0…1 levels, each with when it last arrived (ms): the light goes out by itself when they stop coming.
  property real micLevel: 0
  property real speechLevel: 0
  property real micAt: 0
  property real speechAt: 0
  property bool reduceMotion: Motion.reduceMotion
  signal action(string id)

  readonly property string state0: root.voice && root.voice.state ? String(root.voice.state) : "listening"
  readonly property bool quiet: !!(root.voice && root.voice.quiet)
  readonly property bool folded: !!(root.voice && root.voice.folded)
  // Minimized (A28.3; canvas "Katniss console: deck and minimized", 3A): everything she does is one line in her pill;
  // at rest, a sliver of her light. Pointing at it opens the console (the Island's hover, `peek`).
  // Her face gives way to one line while something else waits for the person (IslandView sets `shrunk`); the line says
  // what she is doing, and nothing else changes: she still listens and works.
  property bool shrunk: false
  readonly property bool mini: !!(root.voice && root.voice.mini) || root.shrunk
  readonly property bool resting: root.mini && root.folded && root.state0 === "done" && root.working === 0
  // What the pill says now: your words while you talk, her step while she works, her sentence while she speaks, her
  // question when she needs your yes, what came of it once done.
  readonly property string miniText: {
    if (root.state0 === "listening")
      return "Listening"
    if (root.state0 === "heard")
      return root.voice && root.voice.heard ? String(root.voice.heard) : "Hearing you…"
    if (root.state0 === "confirm" || root.state0 === "asking")
      return root.voice && root.voice.proposal ? String(root.voice.proposal) : root.text
    if (root.state0 === "working") {
      const st = root.voice && root.voice.steps && root.voice.steps.length ? root.voice.steps[root.voice.steps.length - 1] : ""
      return st ? String(st) : (root.text || "Working on it")
    }
    if (root.folded)
      return root.working > 0 ? root.workLine : (root.title || root.text)
    // Never the whole answer before she says it: until her voice starts streaming the words, the pill holds a dot
    // (the human, 2026-12-03: for a split second the minimized Island showed the full response before it streamed).
    return root.shownText || "…"
  }
  readonly property bool miniAsks: root.state0 === "confirm" || root.state0 === "asking"
  // For the harness: everything in the minimized line is inside the pill.
  readonly property bool miniFits: !root.mini || root.resting || miniRow.x + miniRow.implicitWidth <= root.targetWidth + 1
  readonly property string text: root.voice && root.voice.text ? String(root.voice.text) : ""
  readonly property var tools: root.voice && root.voice.tools ? root.voice.tools : []
  readonly property var choices: root.voice && root.voice.choices ? root.voice.choices : []
  readonly property var fixes: root.voice && root.voice.fixes ? root.voice.fixes : []
  readonly property var buttons: root.actions || []
  // In flight while it is folded (the Console spec's Pill, A24 follow-up): her requests still working and the coding
  // threads she follows, each {kind, title, state: working|running|needs you, minutes}; the pill stays until done.
  readonly property var work: root.voice && root.voice.work ? root.voice.work : []
  readonly property int working: root.voice && root.voice.working ? root.voice.working : 0
  readonly property bool workWaits: root.work.some(function (w) {
    return w.state === "needs you"
  })
  readonly property string workLine: {
    var w = root.work.length ? root.work[0] : null
    if (root.working === 0 || !w)
      return ""
    if (root.working === 1) {
      var how = w.state === "needs you" ? "needs you" : (w.minutes > 0 ? w.minutes + " min" : (w.state === "working" ? "working" : "running"))
      return w.title + " · " + how
    }
    var waits = root.work.filter(function (x) {
      return x.state === "needs you"
    }).length
    if (waits === 0)
      return root.working + " running · " + w.title
    var running = root.working - waits
    return (running > 0 ? running + " running · " : "") + waits + " need" + (waits === 1 ? "s" : "") + " you"
  }

  // Clock for the shader and the levels' envelope; runs only while something moves.
  property real now: Date.now()
  property real time: 0
  property real mic: 0
  property real speech: 0
  property real enteredAt: Date.now()
  // Her words as they are heard: the daemon follows her audio and sends the words heard so far (`voice.spoken`); the
  // Island never shows a word before she says it (the human, 2026-11-29: "the text should stream as she says").
  readonly property string spoken: root.voice && root.voice.spoken ? String(root.voice.spoken) : ""
  // Her voice is being heard right now (levels arrive 30 a second while it plays).
  readonly property bool audible: root.now - root.speechAt < 300 && !root.quiet
  property real textAt: Date.now()
  // Text she won't say shows whole: at once when quiet or the turn is answered on screen only (`voice.silent`: her
  // voice off, A25), after a while when her voice is failing, instead of never.
  readonly property bool silentText: root.quiet || !!(root.voice && root.voice.silent)
                                     || (root.now - root.textAt > 8000 && root.now - root.speechAt > 3000)
  // What the words area shows: what she has said, or the text when she isn't going to say it.
  readonly property string shownText: root.silentText ? root.text : root.spoken
  // For the harness: the end of her words is in view, and older lines have scrolled up.
  readonly property bool newestInView: words.y + words.height <= words.parent.height + 1
  readonly property bool olderScrolled: words.y < 0
  readonly property bool speaking: !root.quiet && !root.folded && root.spoken.length > 0
                                   && (root.state0 === "done" || root.now - root.speechAt < 1500)
  // The first moments after the key went down: the pill widens and two motes meet.
  readonly property bool summoned: root.state0 === "listening" && root.now - root.enteredAt < 360
  readonly property string shape: {
    if (root.mini)
      return "mini"
    if (root.folded && (root.state0 === "done" || root.state0 === "error"))
      return root.state0 === "done" ? "folded" : "error"
    if (root.summoned)
      return "summoned"
    if (root.speaking && (root.state0 === "done" || root.state0 === "working" || root.state0 === "heard"))
      return "speaking"
    return root.state0
  }
  readonly property bool animating: root.visible && !root.quiet && !root.reduceMotion
                                    && ["summoned", "listening", "working", "speaking", "heard"].indexOf(root.shape) >= 0

  onVisibleChanged: if (root.visible) {
    root.enteredAt = Date.now()
    root.now = root.enteredAt
  }
  onState0Changed: {
    root.enteredAt = Date.now()
    root.now = root.enteredAt
    if (root.state0 === "error" && !root.quiet && !root.reduceMotion)
      shake.restart()
  }
  onTextChanged: root.textAt = Date.now()
  onAudibleChanged: root.trace(root.audible ? "audible" : "gap", {"shown": root.spoken.length})
  onShapeChanged: root.trace("shape", {"shape": root.shape, "state": root.state0})
  onSpokenChanged: root.trace("words", {"shown": root.spoken.length})

  // The face's own trace: `katniss voice trace` merges these journal lines with the daemon's timeline.
  function trace(kind, extra) {
    if (!root.visible)
      return
    var v = {"wall": Date.now(), "kind": kind, "shape": root.shape}
    for (var k in extra)
      v[k] = extra[k]
    console.log("katniss-face " + JSON.stringify(v))
  }
  onFoldedChanged: if (root.folded && root.state0 === "done" && !root.reduceMotion)
    drain.restart()

  // ---- size (logical px; the IslandView's spring takes it there) ----
  readonly property var widths: ({
      "summoned": 300,
      "listening": 540,
      "heard": 540,
      "working": 560,
      "speaking": 560,
      "done": 560,
      "asking": 580,
      "confirm": 600,
      "error": 520
    })
  readonly property int foldedWidth: Math.max(200, Math.min(380, foldedRow.implicitWidth + Tokens.px(60)))
  readonly property int miniWidth: root.resting ? Tokens.px(64) : Math.max(Tokens.px(120), Math.min(Tokens.px(460), Math.round(miniRow.implicitWidth) + Tokens.px(32)))
  readonly property int targetWidth: root.shape === "mini" ? root.miniWidth : Tokens.px(root.shape === "folded" ? root.foldedWidth / Tokens.scale : (root.widths[root.shape] || 540))
  readonly property int targetHeight: {
    if (root.shape === "mini")
      return Tokens.px(root.resting ? 22 : 34)
    if (root.shape === "folded")
      return Tokens.px(34)
    if (root.shape === "summoned")
      return Tokens.px(40)
    return Math.max(Tokens.px(58), Math.round(body.implicitHeight) + Tokens.px(28))
  }

  FrameAnimation {
    running: root.animating
    onTriggered: {
      // Only the light moves per frame; everything that reads the clock follows the 10 Hz tick below (it used to
      // re-evaluate the whole face every frame: 15-25 % of a core in the shell, competing with her voice).
      var dt = frameTime * 1000
      var t = Date.now()
      root.time += frameTime
      var mt = t - root.micAt < 250 ? root.micLevel : 0
      var st = t - root.speechAt < 250 ? root.speechLevel : 0
      root.mic += (mt - root.mic) * (1 - Math.exp(-dt / (mt > root.mic ? Motion.levelAttackMs : Motion.levelReleaseMs)))
      root.speech += (st - root.speech) * (1 - Math.exp(-dt / (st > root.speech ? Motion.levelAttackMs : Motion.levelReleaseMs)))
    }
  }
  // The face's clock: 10 a second while she is on the Island and something may change (none at rest).
  Timer {
    interval: 100
    repeat: true
    running: root.visible && (root.animating || root.speaking || root.summoned || root.now - root.speechAt < 3000
                              || root.now - root.textAt < 9000)
    onTriggered: root.now = Date.now()
  }

  // ---- the edge: the comet while working, a still accent (confirm) or warning (can't) edge ----
  ShaderEffect {
    id: edge
    anchors.fill: parent
    visible: !root.quiet && (root.shape === "working" || root.shape === "confirm" || root.shape === "error")
    property real phase: 0
    property real w: width
    property real h: height
    property real radius: Math.min(height / 2, Tokens.px(22))
    property real line: 1.5
    property real still: root.shape === "working" && !root.reduceMotion ? 0 : 1
    property color tint: root.shape === "error" ? Tokens.islandWarning : Tokens.islandGlow
    fragmentShader: Qt.resolvedUrl("shaders/edge.frag.qsb")
    NumberAnimation on phase {
      from: 0
      to: 1
      duration: Motion.loopEdgeSweep
      loops: Animation.Infinite
      running: edge.visible && root.shape === "working" && root.animating
    }
  }

  // ---- summoned: two motes of her light enter from the ends and meet ----
  Repeater {
    model: root.shape === "summoned" && !root.quiet && !root.reduceMotion ? 2 : 0
    delegate: Rectangle {
      id: mote
      required property int index
      width: Tokens.px(46)
      height: 2
      radius: height / 2
      color: Tokens.islandGlow
      y: root.height / 2 - 1
      opacity: 0
      Component.onCompleted: meet.start()
      ParallelAnimation {
        id: meet
        NumberAnimation {
          target: mote
          property: "x"
          from: mote.index === 0 ? -mote.width : root.width
          to: (root.width - mote.width) / 2
          duration: Motion.voiceSummonMs
          easing.type: Easing.OutCubic
        }
        SequentialAnimation {
          NumberAnimation {
            target: mote
            property: "opacity"
            to: 1
            duration: Motion.voiceSummonMs * 0.6
          }
          NumberAnimation {
            target: mote
            property: "opacity"
            to: 0
            duration: Motion.voiceSummonMs * 0.4
          }
        }
      }
    }
  }

  // ---- the content ----
  Item {
    id: content
    anchors.fill: parent
    // The one gentle shake of "can't".
    transform: Translate {
      id: shift
    }
    SequentialAnimation {
      id: shake
      NumberAnimation {
        target: shift
        property: "x"
        to: -7
        duration: Motion.voiceShakeMs * 0.18
      }
      NumberAnimation {
        target: shift
        property: "x"
        to: 6
        duration: Motion.voiceShakeMs * 0.18
      }
      NumberAnimation {
        target: shift
        property: "x"
        to: -3
        duration: Motion.voiceShakeMs * 0.18
      }
      NumberAnimation {
        target: shift
        property: "x"
        to: 0
        duration: Motion.voiceShakeMs * 0.46
        easing.type: Easing.OutCubic
      }
    }

    // Her iris: three arcs and a dot. It turns while she works and breathes with the voice.
    Item {
      id: iris
      visible: root.shape !== "folded" && root.shape !== "mini"
      x: Tokens.px(14)
      y: root.shape === "summoned" ? (root.height - height) / 2 : Tokens.px(14)
      width: Tokens.px(24)
      height: width
      readonly property color ink: root.quiet ? Tokens.islandDim : (root.state0 === "listening" || root.state0 === "heard") && !root.speaking ? Tokens.islandYou : root.state0 === "error" ? Tokens.islandWarning : Tokens.islandGlow
      Item {
        id: arcs
        anchors.fill: parent
        RotationAnimator on rotation {
          from: 0
          to: 360
          duration: Motion.loopIris
          loops: Animation.Infinite
          running: root.shape === "working" && root.animating
          onRunningChanged: if (!running)
            arcs.rotation = 0
        }
        Shape {
          anchors.fill: parent
          preferredRendererType: Shape.CurveRenderer
          ShapePath {
            strokeColor: iris.ink
            strokeWidth: 1.8
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
              centerX: iris.width / 2
              centerY: iris.height / 2
              radiusX: iris.width * 0.375
              radiusY: iris.height * 0.375
              startAngle: -82
              sweepAngle: 88
            }
          }
          ShapePath {
            strokeColor: iris.ink
            strokeWidth: 1.8
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
              centerX: iris.width / 2
              centerY: iris.height / 2
              radiusX: iris.width * 0.375
              radiusY: iris.height * 0.375
              startAngle: 38
              sweepAngle: 88
            }
          }
          ShapePath {
            strokeColor: iris.ink
            strokeWidth: 1.8
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
              centerX: iris.width / 2
              centerY: iris.height / 2
              radiusX: iris.width * 0.375
              radiusY: iris.height * 0.375
              startAngle: 158
              sweepAngle: 88
            }
          }
        }
      }
      Rectangle {
        anchors.centerIn: parent
        width: parent.width * 0.27
        height: width
        radius: width / 2
        color: iris.ink
        scale: root.animating && (root.shape === "listening" || root.shape === "speaking") ? 0.85 + 0.45 * Math.max(root.mic, root.speech) : 1
      }
    }

    Text {
      visible: root.shape === "summoned"
      x: Tokens.px(50)
      anchors.verticalCenter: parent.verticalCenter
      text: "Katniss"
      color: Tokens.islandDim
      font.family: Type.sans
      font.features: Type.features
      font.pixelSize: Type.body.size
      font.weight: Font.Medium
    }

    Column {
      id: body
      visible: root.shape !== "folded" && root.shape !== "summoned" && root.shape !== "mini"
      x: Tokens.px(50)
      y: Tokens.px(14)
      width: root.width - x - Tokens.px(18)
      spacing: Tokens.px(8)

      // Listening: "Listening…" with the ribbon beside it, filling the rest of the bar.
      Row {
        visible: root.shape === "listening"
        width: parent.width
        height: Tokens.px(30)
        spacing: Tokens.px(14)
        Text {
          id: listenText
          anchors.verticalCenter: parent.verticalCenter
          text: root.text && root.text !== "Listening…" ? root.text : "Listening…"
          color: Tokens.islandDim
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.body.size
        }
        Ribbon {
          anchors.verticalCenter: parent.verticalCenter
          width: parent.width - listenText.width - parent.spacing
          height: parent.height
          tint: Tokens.islandYou
          level: root.mic
          speed: Motion.ribbonYouSpeed
          calm: root.reduceMotion ? 1 : 0
          opacity: root.reduceMotion ? 0.4 + 0.6 * Math.round(root.micLevel * 3) / 3 : 1
        }
      }

      // Heard, working, speaking, asking, confirm, done (still talking), can't: the words.
      Text {
        id: mainText
        visible: ["heard", "working", "asking", "confirm", "error", "done"].indexOf(root.shape) >= 0
        width: parent.width
        // What she says appears as she says it; your own words (heard), her step and a can't show at once.
        text: root.shape === "confirm" && root.voice.proposal ? root.voice.proposal
                                                              : (root.shape === "done" || root.shape === "asking" ? root.shownText : root.text)
        color: Tokens.islandInk
        wrapMode: Text.Wrap
        maximumLineCount: root.shape === "heard" ? 2 : 3
        elide: Text.ElideRight
        font.family: Type.sans
        font.features: Type.features
        font.pixelSize: Type.body.size
        font.weight: root.shape === "confirm" ? Font.Medium : Font.Normal
        lineHeight: Type.body.lineHeight
        lineHeightMode: Text.FixedHeight
      }

      // Heard: what the cleanup changed, so a mishearing is visible.
      Row {
        visible: root.shape === "heard" && root.fixes.length > 0
        spacing: Tokens.px(8)
        Repeater {
          model: root.fixes
          delegate: Row {
            id: fix
            required property var modelData
            spacing: Tokens.px(6)
            Text {
              text: fix.modelData.heard
              color: Tokens.islandDim
              font.family: Type.mono
              font.pixelSize: Type.caption.size
              font.strikeout: true
            }
            Text {
              text: "→ " + fix.modelData.meant
              color: Tokens.islandGlowText
              font.family: Type.mono
              font.pixelSize: Type.caption.size
            }
          }
        }
      }

      // Speaking: her words as they are heard, streaming in (never before she says them).
      // The newest words stay in view at the bottom; older lines scroll up out of the window (a 3-line text cut at
      // its end hid the words she was saying, 2026-11-29).
      Item {
        visible: root.shape === "speaking"
        width: parent.width
        height: Math.min(words.implicitHeight, (Type.body.lineHeight + 1) * 3)
        clip: true
        Text {
          id: words
          width: parent.width
          anchors.bottom: parent.bottom
          text: root.shownText
          color: Tokens.islandInk
          wrapMode: Text.Wrap
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.body.size + 1
          lineHeight: Type.body.lineHeight + 1
          lineHeightMode: Text.FixedHeight
        }
      }
      Ribbon {
        visible: root.shape === "speaking" || root.shape === "heard"
        width: parent.width
        height: Tokens.px(root.shape === "heard" ? 10 : 16)
        tint: root.shape === "heard" ? Tokens.islandYou : Tokens.islandGlow
        level: root.shape === "heard" ? 0 : root.speech
        speed: Motion.ribbonHerSpeed
        calm: root.shape === "heard" || root.reduceMotion ? 1 : 0
        opacity: root.shape === "heard" ? 0.45 : (root.reduceMotion ? 0.4 + 0.6 * Math.round(root.speechLevel * 3) / 3 : 1)
      }

      // Working: each tool a chip, done (a tick) or running (a bar of light under it).
      Row {
        visible: root.shape === "working" && root.tools.length > 0
        spacing: Tokens.px(6)
        Repeater {
          model: root.tools
          delegate: Rectangle {
            id: chip
            required property var modelData
            height: Tokens.px(24)
            width: chipRow.implicitWidth + Tokens.px(18)
            radius: height / 2
            color: chip.modelData.done ? Qt.rgba(Tokens.islandInk.r, Tokens.islandInk.g, Tokens.islandInk.b, 0.055) : Tokens.islandTrack
            clip: true
            opacity: 0
            Component.onCompleted: rise.start()
            NumberAnimation {
              id: rise
              target: chip
              property: "opacity"
              from: 0
              to: 1
              duration: Motion.voiceStepMs
              easing.type: Easing.OutCubic
            }
            Row {
              id: chipRow
              anchors.centerIn: parent
              spacing: Tokens.px(6)
              Icon {
                anchors.verticalCenter: parent.verticalCenter
                name: chip.modelData.done ? "check" : (chip.modelData.icon || "sparkles")
                size: Tokens.px(13)
                color: chip.modelData.done ? Tokens.islandSuccess : Tokens.islandInk
              }
              Text {
                anchors.verticalCenter: parent.verticalCenter
                text: chip.modelData.name
                color: chip.modelData.done ? Tokens.islandDim : Tokens.islandInk
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: Type.caption.size - 1
                font.weight: Font.Medium
              }
            }
            Rectangle {
              id: run
              visible: !chip.modelData.done && !root.quiet
              y: parent.height - 2
              height: 1.5
              width: parent.width * 0.4
              color: Tokens.islandGlow
              NumberAnimation on x {
                from: -run.width
                to: chip.width
                duration: Motion.loopLoadingBar
                loops: Animation.Infinite
                running: run.visible && root.animating
              }
            }
          }
        }
      }

      // Asking: up to three choices; the light passes over them once. 1-3, ↵, a click, or say it.
      Row {
        visible: root.shape === "asking" && root.choices.length > 0
        spacing: Tokens.px(6)
        Repeater {
          model: root.choices
          delegate: Rectangle {
            id: choice
            required property string modelData
            required property int index
            height: Tokens.px(28)
            width: choiceRow.implicitWidth + Tokens.px(24)
            radius: height / 2
            color: pick.containsMouse ? Tokens.islandGlowSoft : Tokens.islandTrack
            border.width: 1
            border.color: pick.containsMouse ? Tokens.islandGlow : Tokens.islandTrack
            clip: true
            Rectangle {
              id: sweep
              width: parent.width * 0.5
              height: parent.height
              x: -width
              visible: !root.reduceMotion && !root.quiet
              gradient: Gradient {
                orientation: Gradient.Horizontal
                GradientStop {
                  position: 0
                  color: "transparent"
                }
                GradientStop {
                  position: 0.5
                  color: Tokens.islandGlowSoft
                }
                GradientStop {
                  position: 1
                  color: "transparent"
                }
              }
              Component.onCompleted: glowOnce.start()
              SequentialAnimation {
                id: glowOnce
                PauseAnimation {
                  duration: choice.index * Motion.voiceChoiceStaggerMs
                }
                NumberAnimation {
                  target: sweep
                  property: "x"
                  from: -sweep.width
                  to: choice.width
                  duration: Motion.voiceChoiceMs
                  easing.type: Easing.OutCubic
                }
              }
            }
            Row {
              id: choiceRow
              anchors.centerIn: parent
              spacing: Tokens.px(7)
              Text {
                anchors.verticalCenter: parent.verticalCenter
                text: String(choice.index + 1)
                color: Tokens.islandDim
                font.family: Type.mono
                font.pixelSize: Type.caption.size - 2
              }
              Text {
                anchors.verticalCenter: parent.verticalCenter
                text: choice.modelData
                color: Tokens.islandInk
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: Type.caption.size
                font.weight: Font.Medium
              }
            }
            MouseArea {
              id: pick
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: root.action("choice:" + (choice.index + 1))
            }
          }
        }
      }
      Text {
        visible: root.shape === "asking"
        text: "↵ · 1–3 · or say it"
        color: Tokens.islandDim
        font.family: Type.sans
        font.pixelSize: Type.caption.size - 1
      }

      // Confirm: what will be sent, said in full (her words), with a line of her light beside it.
      Row {
        visible: root.shape === "confirm" && root.shownText.length > 0 && !!root.voice.proposal
        width: parent.width
        spacing: Tokens.px(10)
        Rectangle {
          width: 2
          height: quote.height
          radius: width / 2
          color: Tokens.islandGlow
        }
        Text {
          id: quote
          width: parent.width - Tokens.px(12)
          text: root.shownText
          color: Tokens.islandDim
          wrapMode: Text.Wrap
          maximumLineCount: 3
          elide: Text.ElideRight
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.caption.size
        }
      }

      // Buttons (each an op): Send in her light, the others plain. Stop is the key or Esc while she works.
      Row {
        visible: (root.shape === "confirm" || root.shape === "done" || root.shape === "error") && root.buttons.length > 0
        spacing: Tokens.px(6)
        Repeater {
          id: buttonRepeater
          model: root.buttons
          delegate: Rectangle {
            id: btn
            required property var modelData
            readonly property bool primary: btn.modelData.id === "send"
            height: Tokens.px(26)
            width: btnLabel.implicitWidth + Tokens.px(24)
            radius: height / 2
            color: btn.primary ? Tokens.islandGlow : (press.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack)
            Text {
              id: btnLabel
              anchors.centerIn: parent
              text: btn.modelData.label
              color: btn.primary ? Tokens.islandFill : Tokens.islandInk
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: Type.caption.size
              font.weight: Font.Medium
            }
            MouseArea {
              id: press
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: root.action(btn.modelData.id)
            }
          }
        }
      }
    }
  }

  // ---- minimized (A28.3, 3A): one line, as wide as its words ----
  Rectangle {
    // At rest: a sliver of her light.
    visible: root.shape === "mini" && root.resting
    anchors.centerIn: parent
    width: Tokens.px(26)
    height: 2
    radius: height / 2
    color: Tokens.islandGlow
    opacity: 0.6
  }
  Row {
    id: miniRow
    visible: root.shape === "mini" && !root.resting
    x: Tokens.px(16)
    anchors.verticalCenter: parent.verticalCenter
    spacing: Tokens.px(10)
    // What her words may take: the pill's widest (460) less its padding and everything else in the line (live,
    // 2026-12-01: a long question pushed "1 thread" out of the pill).
    readonly property real textRoom: {
      let used = Tokens.px(32)
      for (const it of [miniBars, miniDot, miniTick, miniAsk, miniSep, miniWork])
        if (it.visible)
          used += it.implicitWidth + miniRow.spacing
      return Math.max(Tokens.px(60), Tokens.px(460) - used)
    }
    // Listening: your voice's level in her light.
    Row {
      id: miniBars
      visible: root.state0 === "listening"
      anchors.verticalCenter: parent.verticalCenter
      height: Tokens.px(16)
      spacing: Tokens.px(2)
      Repeater {
        model: [0.4, 0.85, 0.6, 1, 0.5]
        delegate: Rectangle {
          required property real modelData
          y: (Tokens.px(16) - height) / 2
          width: Tokens.px(3)
          height: Tokens.px(4) + Math.min(1, root.micLevel) * Tokens.px(12) * modelData
          radius: width / 2
          color: Tokens.islandGlow
        }
      }
    }
    // Otherwise a dot: her light while she works or speaks, the warning colour when she needs your yes, a tick done.
    Rectangle {
      id: miniDot
      implicitWidth: Tokens.px(8)
      visible: root.state0 !== "listening" && !(root.folded && root.working === 0)
      anchors.verticalCenter: parent.verticalCenter
      width: Tokens.px(8)
      height: width
      radius: width / 2
      color: root.miniAsks || root.state0 === "error" ? Tokens.islandWarning : Tokens.islandGlow
    }
    Icon {
      id: miniTick
      implicitWidth: Tokens.px(13)
      visible: root.folded && root.working === 0
      anchors.verticalCenter: parent.verticalCenter
      name: "check"
      size: Tokens.px(13)
      color: Tokens.islandSuccess
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: root.miniText
      color: root.state0 === "heard" || root.state0 === "listening" ? Tokens.islandYou : Tokens.islandInk
      // While she speaks the newest words stay in view.
      elide: root.state0 === "done" && !root.folded ? Text.ElideLeft : Text.ElideRight
      width: Math.min(implicitWidth, miniRow.textRoom)
      font.family: Type.sans
      font.features: Type.features
      font.pixelSize: Type.body.size
      font.weight: Font.Medium
    }
    Text {
      id: miniAsk
      visible: root.miniAsks
      anchors.verticalCenter: parent.verticalCenter
      text: "say yes or no"
      color: Tokens.islandWarning
      font.family: Type.sans
      font.pixelSize: Type.caption.size
    }
    // Her threads at work, on the right while something else is said.
    Rectangle {
      id: miniSep
      implicitWidth: 1
      visible: root.working > 0 && !root.folded
      anchors.verticalCenter: parent.verticalCenter
      width: 1
      height: Tokens.px(14)
      color: Tokens.islandTrackHover
    }
    Text {
      id: miniWork
      visible: root.working > 0 && !root.folded
      anchors.verticalCenter: parent.verticalCenter
      text: root.working === 1 ? "1 thread" : root.working + " threads"
      color: root.workWaits ? Tokens.islandWarning : Tokens.islandDim
      font.family: Type.sans
      font.pixelSize: Type.caption.size
    }
  }

  // ---- done, folded: her light drains into a tick ----
  Row {
    id: foldedRow
    visible: root.shape === "folded"
    x: Tokens.px(12)
    anchors.verticalCenter: parent.verticalCenter
    spacing: Tokens.px(10)
    Item {
      width: Tokens.px(22)
      height: width
      anchors.verticalCenter: parent.verticalCenter
      Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        visible: !root.quiet
        ShapePath {
          strokeColor: Tokens.islandGlow
          strokeWidth: 1.8
          fillColor: "transparent"
          capStyle: ShapePath.RoundCap
          PathAngleArc {
            id: ring
            centerX: Tokens.px(11)
            centerY: Tokens.px(11)
            radiusX: Tokens.px(9)
            radiusY: Tokens.px(9)
            startAngle: -90
            sweepAngle: 0
          }
        }
      }
      Icon {
        id: tick
        visible: root.working === 0
        anchors.centerIn: parent
        name: "check"
        size: Tokens.px(13)
        color: Tokens.islandSuccess
      }
      // Work in flight: a quarter of her light turning (still under Reduce Motion); waiting for the person, the
      // warning colour.
      Shape {
        id: turning
        anchors.fill: parent
        visible: root.working > 0
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
          strokeColor: root.workWaits ? Tokens.islandWarning : Tokens.islandGlow
          strokeWidth: 1.8
          fillColor: "transparent"
          capStyle: ShapePath.RoundCap
          PathAngleArc {
            centerX: Tokens.px(11)
            centerY: Tokens.px(11)
            radiusX: Tokens.px(8)
            radiusY: Tokens.px(8)
            startAngle: -90
            sweepAngle: 100
          }
        }
        RotationAnimation on rotation {
          running: turning.visible && root.visible && !root.reduceMotion && !root.quiet
          from: 0
          to: 360
          duration: Motion.loopThinking
          loops: Animation.Infinite
        }
      }
      SequentialAnimation {
        id: drain
        ScriptAction {
          script: {
            ring.sweepAngle = 360
            tick.opacity = 0
            tick.scale = 0.6
          }
        }
        ParallelAnimation {
          NumberAnimation {
            target: ring
            property: "sweepAngle"
            from: 360
            to: 0
            duration: Motion.voiceDrainMs
            easing.type: Easing.InOutCubic
          }
          SequentialAnimation {
            PauseAnimation {
              duration: Motion.voiceTickDelayMs
            }
            ParallelAnimation {
              NumberAnimation {
                target: tick
                property: "opacity"
                to: 1
                duration: Motion.voiceStepMs
              }
              NumberAnimation {
                target: tick
                property: "scale"
                to: 1
                duration: Motion.voiceStepMs
                easing.type: Easing.OutBack
              }
            }
          }
        }
      }
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: root.working > 0 ? root.workLine : (root.title || root.text)
      color: Tokens.islandInk
      elide: Text.ElideRight
      width: Math.min(implicitWidth, Tokens.px(240))
      font.family: Type.sans
      font.features: Type.features
      font.pixelSize: Type.body.size
      font.weight: Font.Medium
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      visible: root.buttons.some(function (b) {
        return b.id === "undo"
      })
      text: "Undo"
      color: Tokens.islandGlowText
      font.family: Type.sans
      font.pixelSize: Type.caption.size
      font.weight: Font.Medium
      MouseArea {
        anchors.fill: parent
        anchors.margins: -6
        cursorShape: Qt.PointingHandCursor
        onClicked: root.action("undo")
      }
    }
  }

  // The ribbon of light: three sine threads whose height is the voice level (shaders/ribbon.frag).
  component Ribbon: ShaderEffect {
    property real level: 0
    property real speed: 1
    property real calm: 0
    property color tint: Tokens.islandYou
    property real time: root.time
    property real w: width
    property real h: height
    fragmentShader: Qt.resolvedUrl("shaders/ribbon.frag.qsb")
  }
}
