import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Ui

// Call recorder button. Left click starts/stops `almanac-rec`; right click opens the recordings folder.
// All state comes from `almanac-rec status --json`, polled every 3 s, so a crashed recorder never
// leaves the button claiming to record.
BarWidget {
  id: root
  moduleName: "io.github.thakurious.almanac"

  readonly property string recPath: Quickshell.env("HOME") + "/.local/bin/almanac-rec"
  readonly property string meetingsDir: Quickshell.env("HOME") + "/.local/share/almanac/meetings"

  property string recState: "idle"   // idle | recording | busy
  property real startedAt: 0
  property string warning: ""
  property string errorText: ""
  property int elapsed: 0

  readonly property bool recording: recState === "recording"
  readonly property bool needsAttention: errorText !== "" || warning !== ""

  function glyph(code) { return String.fromCodePoint(code) }

  function clock(secs) {
    var h = Math.floor(secs / 3600), m = Math.floor(secs / 60) % 60, s = secs % 60
    var mm = (m < 10 ? "0" : "") + m, ss = (s < 10 ? "0" : "") + s
    return h > 0 ? h + ":" + mm + ":" + ss : mm + ":" + ss
  }

  function tick() {
    root.elapsed = recording ? Math.max(0, Math.floor(Date.now() / 1000 - startedAt)) : 0
  }

  function applyStatus(text) {
    var data
    try { data = JSON.parse(text) } catch (e) { return }
    if (!data || typeof data.state !== "string") return
    if (root.recState === "busy") return
    root.recState = data.state === "recording" ? "recording" : "idle"
    root.startedAt = Number(data.started_at) || 0
    root.warning = typeof data.warning === "string" ? data.warning.slice(0, 200) : ""
    tick()
  }

  function poll() {
    if (!statusProcess.running) statusProcess.running = true
  }

  function toggle() {
    if (actionProcess.running) return
    root.errorText = ""
    root.recState = "busy"
    actionProcess.command = [root.recPath, "toggle"]
    actionProcess.running = true
  }

  // Slot = icon slot + the elapsed label's real width + gap, so the host widens the slot and the
  // label never overlaps its neighbours (same sizing as alex.sysmon).
  readonly property string label: recording ? clock(elapsed) : ""
  readonly property bool labelled: label !== "" && !vertical
  readonly property real slotWidth: labelled
    ? Style.bar.iconSlot + Math.ceil(labelMetrics.advanceWidth) + Style.space(4)
    : Style.bar.iconSlot

  TextMetrics {
    id: labelMetrics
    font.family: root.bar ? root.bar.fontFamily : Style.font.family
    font.pixelSize: Style.font.body
    text: root.label
  }

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  Process {
    id: statusProcess
    command: [root.recPath, "status", "--json"]
    stdout: StdioCollector {
      id: statusOut
      onStreamFinished: root.applyStatus(statusOut.text)
    }
  }

  Process {
    id: actionProcess
    stderr: StdioCollector { id: actionErr }
    onExited: function(code) {
      var msg = actionErr.text.trim()
      root.recState = "idle"
      if (code !== 0)
        root.errorText = msg !== "" ? msg.slice(0, 300) : "almanac-rec failed (exit " + code + ")"
      root.poll()
    }
  }

  Process {
    id: openProcess
    command: ["xdg-open", root.meetingsDir]
  }

  Timer {
    interval: 3000
    running: true
    repeat: true
    triggeredOnStart: true
    onTriggered: root.poll()
  }

  Timer {
    interval: 1000
    running: root.recording
    repeat: true
    onTriggered: root.tick()
  }

  ShellIpc {
    target: root.moduleName
    function toggle(): void { root.toggle() }
    function status(): string { return root.recState }
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    // microphone while idle/recording, alert when something needs attention
    text: root.needsAttention ? root.glyph(0xF0026) : root.glyph(0xF036C)
    labelText: root.label
    slotSize: root.slotWidth
    active: root.recording || root.needsAttention
    useActiveColor: root.recording || root.needsAttention
    activeColor: root.errorText !== "" ? Color.urgent : (root.warning !== "" ? Color.accent : Color.urgent)
    dimmed: root.recState === "busy"
    tooltipText: root.errorText !== "" ? "Almanac · " + root.errorText
               : root.warning !== "" ? "Almanac · recording, but: " + root.warning
               : root.recording ? "Almanac · recording " + root.clock(root.elapsed) + " · click to stop"
               : root.recState === "busy" ? "Almanac · working…"
               : "Almanac · click to record a call"
    onPressed: function(buttonCode) {
      if (buttonCode === Qt.RightButton) openProcess.running = true
      else if (buttonCode === Qt.LeftButton) root.toggle()
    }
  }
}
