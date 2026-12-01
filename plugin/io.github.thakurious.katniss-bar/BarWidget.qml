import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import qs.Commons
// The palette as Omarchy's own widgets reach it (`Commons.Color`); a bare `Color` is undefined outside the shell's own
// config root (an offscreen test of this widget).
import qs.Commons as Commons
import qs.Ui

// Katniss in the bar (PLAN A6.2, A30): her mark (the three arcs and the dot of her face; the canvas "Katniss console:
// deck and minimized", 5A/5B) beside the clock. It talks to katnissd over its socket and follows the `meeting`
// subscription: at rest (the mark), a routine live (the dot in the accent), a routine working (the mark in the accent,
// its arcs turning), something waiting for you (the dot urgent and how many), recording (red, elapsed time and two level
// meters, me / them), processing (the step), unreachable (dimmed). Left click starts or stops; right click opens Katniss's Meetings view; middle
// click discards the recording (press it twice within 4 s: the first press only asks). After a stop for silence,
// a left click within the undo window carries on in the same meeting.
BarWidget {
  id: root
  moduleName: "io.github.thakurious.katniss-bar"

  readonly property string socketPath: (Quickshell.env("XDG_RUNTIME_DIR") || "/tmp") + "/katniss/katnissd.sock"

  property bool connected: false
  property var rec: null          // {name, started_at, me, them, paused, warning, auto}
  property var undo: null         // {id, until}
  property var processing: null   // {title, state, progress}
  property string notice: ""
  property string errorText: ""
  property bool armed: false      // a first middle click, waiting for the second
  property int elapsed: 0
  property int nextId: 1
  // Routines (A26, A30): from the meeting events (several a second when they change): how many are live, which are
  // working now, how many items wait for the person.
  property int routinesLive: 0
  property int routinesWaiting: 0
  property var routinesRunning: []
  readonly property bool routineWorking: root.routinesRunning.length > 0

  readonly property bool recording: rec !== null
  readonly property string mode: !connected ? "offline" : recording ? "recording" : undo !== null ? "undo" : processing !== null ? "processing" : "idle"

  function glyph(code) { return String.fromCodePoint(code) }

  function routinesWords() {
    if (root.routineWorking)
      return " · " + root.routinesRunning.join(", ") + (root.routinesRunning.length === 1 ? " is" : " are") + " working"
    if (root.routinesLive === 0)
      return ""
    return " · " + root.routinesLive + (root.routinesLive === 1 ? " routine" : " routines") + " live"
           + (root.routinesWaiting > 0 ? ", " + root.routinesWaiting + " waiting for you" : "")
  }

  function clock(secs) {
    var h = Math.floor(secs / 3600), m = Math.floor(secs / 60) % 60, s = secs % 60
    var mm = (m < 10 ? "0" : "") + m, ss = (s < 10 ? "0" : "") + s
    return h > 0 ? h + ":" + mm + ":" + ss : mm + ":" + ss
  }

  function tick() {
    root.elapsed = recording ? Math.max(0, Math.floor(Date.now() / 1000 - Number(rec.started_at))) : 0
  }

  function send(op, params) {
    if (!sock.connected) return
    var obj = params || ({})
    obj.id = root.nextId++
    obj.op = op
    sock.write(JSON.stringify(obj) + "\n")
    sock.flush()
  }

  function onLine(text) {
    var m
    try { m = JSON.parse(text) } catch (e) { return }
    if (m.event === "meeting") {
      root.rec = m.recording || null
      root.undo = m.undo || null
      root.processing = m.processing || null
      root.notice = m.notice && m.notice.text ? String(m.notice.text) : ""
      if (m.routines) {
        root.routinesLive = Number(m.routines.live || 0)
        root.routinesWaiting = Number(m.routines.waiting || 0)
        const run = Array.isArray(m.routines.running) ? m.routines.running.map(n => String(n).slice(0, 60)) : []
        if (JSON.stringify(run) !== JSON.stringify(root.routinesRunning))
          root.routinesRunning = run
      }
      tick()
    } else if (m.ok === false && m.error) {
      root.errorText = String(m.error.message || m.error.code || "failed").slice(0, 200)
      errorClear.restart()
    }
  }

  function leftClick() {
    root.errorText = ""
    if (!connected) { startDaemon.running = true; return }
    if (recording) send("meeting_stop", {})
    else if (undo !== null) send("meeting_resume", {})
    else send("meeting_start", {})
  }

  function middleClick() {
    if (!recording) return
    if (armed) { armed = false; send("meeting_stop", {discard: true}) }
    else { armed = true; armTimer.restart() }
  }

  function bars(level) {
    // four bars: how many are lit
    return Math.round(Math.max(0, Math.min(1, level)) * 4)
  }

  readonly property string label: recording ? clock(elapsed) : (mode === "processing" ? stepName()
                                 : (mode === "idle" && routinesWaiting > 0 ? String(routinesWaiting) : ""))
  function stepName() {
    var p = processing
    if (!p) return ""
    var pct = p.progress !== null && p.progress !== undefined ? " " + Math.round(p.progress * 100) + "%" : ""
    return p.state === "transcribing" ? "Transcribing" + pct : p.state === "summarizing" ? "Notes" : p.state === "queued" ? "Queued" : "Cleaning"
  }

  readonly property real meterWidth: recording ? Style.space(4) + 2 * 12 + 4 : 0
  readonly property bool labelled: label !== "" && !vertical
  readonly property real slotWidth: labelled
    ? Style.bar.iconSlot + Math.ceil(labelMetrics.advanceWidth) + Style.space(4) + meterWidth
    : Style.bar.iconSlot

  TextMetrics {
    id: labelMetrics
    font.family: root.bar ? root.bar.fontFamily : Style.font.family
    font.pixelSize: Style.font.body
    text: root.label
  }

  // The meters take their own room right of the button (they sat on the mark while recording).
  readonly property real metersShown: root.recording && !root.vertical ? root.meterWidth : 0
  implicitWidth: button.implicitWidth + root.metersShown
  implicitHeight: button.implicitHeight

  Socket {
    id: sock
    path: root.socketPath
    connected: true
    parser: SplitParser {
      splitMarker: "\n"
      onRead: function (data) { root.onLine(data) }
    }
    onConnectionStateChanged: {
      if (connected) {
        root.connected = true
        root.send("hello", {protocol: 1})
        root.send("subscribe", {topics: ["meeting"]})
      } else {
        root.connected = false
        root.rec = null
        root.undo = null
        reconnect.restart()
      }
    }
    onError: function () {
      root.connected = false
      reconnect.restart()
    }
  }

  // Quickshell's Socket doesn't retry by itself.
  Timer {
    id: reconnect
    interval: 1500
    onTriggered: { if (!sock.connected) sock.connected = true }
  }

  Timer { id: armTimer; interval: 4000; onTriggered: root.armed = false }
  Timer { id: errorClear; interval: 8000; onTriggered: root.errorText = "" }
  Timer { interval: 1000; running: root.recording; repeat: true; onTriggered: root.tick() }

  Process { id: startDaemon; command: ["systemctl", "--user", "start", "katnissd"] }
  Process { id: openMeetings; command: ["omarchy-shell", "katniss-panel", "ext", "katniss", "meetings"] }

  ShellIpc {
    target: root.moduleName
    function toggle(): void { root.leftClick() }
    function mark(): void { root.send("meeting_mark", {}) }
    function status(): string { return root.mode }
  }

  // Her mark's colours: the arcs and the dot (the bar's text colour at rest).
  readonly property color ink: root.bar ? root.bar.barForeground : Commons.Color.foreground
  readonly property color markArc: root.recording ? Commons.Color.urgent
                                 : (root.mode === "processing" || root.mode === "undo" || root.routineWorking) ? Commons.Color.accent
                                 : root.ink
  readonly property color markDot: root.recording ? Commons.Color.urgent
                                 : root.mode === "idle" && root.routinesWaiting > 0 ? Commons.Color.urgent
                                 : (root.mode !== "idle" || root.routineWorking || root.routinesLive > 0) ? Commons.Color.accent
                                 : root.ink
  readonly property bool markTurns: root.mode === "processing" || (root.mode === "idle" && root.routineWorking)

  // Her mark (A30, 5A): three arcs of 88° with 32° gaps and a dot, as her face's iris; a transparent 21 box that clips,
  // so the bar measures the same bounds while the arcs turn (on the render thread, nothing redrawn per frame).
  Component {
    id: markComponent
    Rectangle {
      width: 21
      height: 21
      color: "transparent"
      clip: true
      Item {
        id: arcs
        anchors.fill: parent
        Shape {
          anchors.fill: parent
          preferredRendererType: Shape.CurveRenderer
          ShapePath {
            strokeColor: root.markArc
            strokeWidth: 2.2
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
              centerX: 10.5
              centerY: 10.5
              radiusX: 9
              radiusY: 9
              startAngle: -82
              sweepAngle: 88
            }
          }
          ShapePath {
            strokeColor: root.markArc
            strokeWidth: 2.2
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
              centerX: 10.5
              centerY: 10.5
              radiusX: 9
              radiusY: 9
              startAngle: 38
              sweepAngle: 88
            }
          }
          ShapePath {
            strokeColor: root.markArc
            strokeWidth: 2.2
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
              centerX: 10.5
              centerY: 10.5
              radiusX: 9
              radiusY: 9
              startAngle: 158
              sweepAngle: 88
            }
          }
        }
        RotationAnimator on rotation {
          running: root.markTurns
          from: 0
          to: 360
          duration: Style.duration(1600)
          loops: Animation.Infinite
          onRunningChanged: if (!running) arcs.rotation = 0
        }
      }
      Rectangle {
        x: 10.5 - width / 2
        y: 10.5 - height / 2
        width: 5.2
        height: 5.2
        radius: width / 2
        color: root.markDot
      }
    }
  }

  BarIconButton {
    id: button
    anchors.left: parent.left
    anchors.top: parent.top
    anchors.bottom: parent.bottom
    bar: root.bar
    // her mark; an alert glyph while something needs attention
    readonly property bool alert: root.errorText !== "" || (root.recording && !!root.rec.warning)
    text: alert ? root.glyph(0xF0026) : ""
    iconComponent: alert ? null : markComponent
    labelText: root.label
    slotSize: root.slotWidth - root.metersShown
    active: root.recording || root.errorText !== "" || root.mode === "processing" || root.mode === "undo"
    useActiveColor: active
    activeColor: root.errorText !== "" ? Commons.Color.urgent : (root.recording ? Commons.Color.urgent : Commons.Color.accent)
    dimmed: root.mode === "offline"
    tooltipText: root.errorText !== "" ? "Katniss · " + root.errorText
               : root.mode === "offline" ? "Katniss isn't running · click to start it"
               : root.armed ? "Press the middle button again to discard this recording"
               : root.recording ? "Katniss · recording " + root.clock(root.elapsed) + (root.rec.paused ? " (paused: the laptop is asleep)" : "") + (root.rec.warning ? " · " + root.rec.warning : "") + " · click to stop"
               : root.mode === "undo" ? "Katniss · stopped for silence · click to carry on in the same meeting"
               : root.mode === "processing" ? "Katniss · " + root.stepName() + " · " + (root.processing.title || "a meeting")
               : root.routinesWaiting > 0 ? "Katniss · " + root.routinesWaiting + (root.routinesWaiting === 1 ? " thing waits" : " things wait") + " for you" + root.routinesWords()
               : root.notice !== "" ? "Katniss · " + root.notice
               : "Katniss · click to record a call" + root.routinesWords()
    onPressed: function (buttonCode) {
      if (buttonCode === Qt.RightButton) openMeetings.running = true
      else if (buttonCode === Qt.MiddleButton) root.middleClick()
      else if (buttonCode === Qt.LeftButton) root.leftClick()
    }
  }

  // The level meters: me, then them, four bars each (10 Hz from the subscription).
  Row {
    visible: root.recording && !root.vertical
    anchors.right: parent.right
    anchors.rightMargin: Style.space(1)
    anchors.verticalCenter: parent.verticalCenter
    spacing: 4
    Repeater {
      model: [root.recording ? root.rec.me : 0, root.recording ? root.rec.them : 0]
      delegate: Row {
        id: meter
        required property var modelData
        spacing: 2
        Repeater {
          model: 4
          delegate: Rectangle {
            required property int index
            width: 2
            height: 4 + index * 3
            anchors.bottom: parent.bottom
            radius: 1
            color: index < root.bars(meter.modelData) ? Commons.Color.accent : Qt.rgba(1, 1, 1, 0.18)
          }
        }
      }
    }
  }
}
