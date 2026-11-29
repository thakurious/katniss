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
  readonly property string text: root.voice && root.voice.text ? String(root.voice.text) : ""
  readonly property var tools: root.voice && root.voice.tools ? root.voice.tools : []
  readonly property var choices: root.voice && root.voice.choices ? root.voice.choices : []
  readonly property var fixes: root.voice && root.voice.fixes ? root.voice.fixes : []
  readonly property var buttons: root.actions || []

  // Clock for the shader and the levels' envelope; runs only while something moves.
  property real now: Date.now()
  property real time: 0
  property real mic: 0
  property real speech: 0
  property real enteredAt: Date.now()
  // Her voice is being heard right now (levels arrive 30 a second while it plays).
  readonly property bool audible: root.now - root.speechAt < 300 && !root.quiet
  // She has spoken this text: the speaking shape holds through the gaps between her sentences (it used to drop to
  // the plain text at every gap and start the reveal again, 2026-11-29).
  property bool spoke: false
  // How many characters of `text` have been heard: it advances only while she is audible, so a pause pauses it.
  property real litChars: 0
  property real textAt: Date.now()
  // A new answer waits dimmed for her voice (up to 4 s) instead of showing whole and then starting over.
  readonly property bool speaking: !root.quiet && (root.spoke || root.now - root.textAt < 4000 || root.now - root.speechAt < 1500)
  // The first moments after the key went down: the pill widens and two motes meet.
  readonly property bool summoned: root.state0 === "listening" && root.now - root.enteredAt < 360
  readonly property string shape: {
    if (root.folded && (root.state0 === "done" || root.state0 === "error"))
      return root.state0 === "done" ? "folded" : "error"
    if (root.summoned)
      return "summoned"
    if (root.speaking && !root.folded && root.state0 === "done")
      return "speaking"
    if (root.now - root.speechAt < 1500 && !root.quiet && (root.state0 === "working" || root.state0 === "heard"))
      return "speaking"
    return root.state0
  }
  readonly property bool animating: root.visible && !root.quiet && !root.reduceMotion
                                    && ["summoned", "listening", "working", "speaking", "heard"].indexOf(root.shape) >= 0
                                    || (root.visible && root.speaking && !root.reduceMotion)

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
  onTextChanged: {
    root.litChars = 0
    root.textAt = Date.now()
    root.spoke = false
    root.trace("text", {"chars": root.text.length})
  }
  onSpeechAtChanged: if (!root.spoke && root.text.length > 0 && root.visible) {
    root.spoke = true
    root.trace("voice_heard", {})
  }
  onAudibleChanged: root.trace(root.audible ? "audible" : "gap", {"lit": Math.round(root.litChars), "chars": root.text.length})
  onShapeChanged: root.trace("shape", {"shape": root.shape, "state": root.state0})

  // The face's own trace: `katniss voice trace` merges these journal lines with the daemon's timeline.
  function trace(kind, extra) {
    if (!root.visible)
      return
    var v = {"wall": Date.now(), "kind": kind, "shape": root.shape}
    for (var k in extra)
      v[k] = extra[k]
    console.log("katniss-face " + JSON.stringify(v))
  }
  function advance(dt) {
    if (root.audible)
      root.litChars += dt / 1000 * Motion.voiceCharsPerSec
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
  readonly property int targetWidth: Tokens.px(root.shape === "folded" ? root.foldedWidth / Tokens.scale : (root.widths[root.shape] || 540))
  readonly property int targetHeight: {
    if (root.shape === "folded")
      return Tokens.px(34)
    if (root.shape === "summoned")
      return Tokens.px(40)
    return Math.max(Tokens.px(58), Math.round(body.implicitHeight) + Tokens.px(28))
  }

  FrameAnimation {
    running: root.animating
    onTriggered: {
      var dt = frameTime * 1000
      root.now = Date.now()
      root.advance(dt)
      root.time += frameTime
      var mt = root.now - root.micAt < 250 ? root.micLevel : 0
      var st = root.now - root.speechAt < 250 ? root.speechLevel : 0
      root.mic += (mt - root.mic) * (1 - Math.exp(-dt / (mt > root.mic ? Motion.levelAttackMs : Motion.levelReleaseMs)))
      root.speech += (st - root.speech) * (1 - Math.exp(-dt / (st > root.speech ? Motion.levelAttackMs : Motion.levelReleaseMs)))
    }
  }
  // Still states only need the clock for the word reveal and the summon; a slow tick, and none at rest.
  Timer {
    interval: 100
    repeat: true
    running: root.visible && !root.animating && (root.speaking || root.summoned || root.now - root.speechAt < 1000)
    onTriggered: {
      root.advance(Date.now() - root.now)
      root.now = Date.now()
    }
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
      visible: root.shape !== "folded"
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
      visible: root.shape !== "folded" && root.shape !== "summoned"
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
        text: root.shape === "confirm" && root.voice.proposal ? root.voice.proposal : root.text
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

      // Speaking: her words light as they are heard, and her ribbon pulses with her voice.
      Flow {
        id: words
        visible: root.shape === "speaking"
        width: parent.width
        spacing: 0
        readonly property var list: root.text.length > 220 ? (root.text.slice(0, 219) + "…").split(" ") : root.text.split(" ")
        readonly property real lit: root.reduceMotion || root.quiet ? 1e9 : root.litChars
        Repeater {
          model: words.list
          delegate: Text {
            id: word
            required property string modelData
            required property int index
            readonly property int before: {
              var n = 0
              for (var i = 0; i < word.index; i++)
                n += words.list[i].length + 1
              return n
            }
            text: word.modelData + " "
            color: Tokens.islandInk
            opacity: word.before <= words.lit ? 1 : 0.22
            Behavior on opacity {
              NumberAnimation {
                duration: Motion.voiceWordMs
              }
            }
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: Type.body.size + 1
            lineHeight: Type.body.lineHeight + 1
            lineHeightMode: Text.FixedHeight
          }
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
        visible: root.shape === "confirm" && root.text.length > 0 && !!root.voice.proposal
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
          text: root.text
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
        anchors.centerIn: parent
        name: "check"
        size: Tokens.px(13)
        color: Tokens.islandSuccess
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
      text: root.title || root.text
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
