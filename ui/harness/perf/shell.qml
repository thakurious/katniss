import QtQuick
import Quickshell
// Phase 17.Q acceptance: a 64 KiB note swapped into the reading pane. Logs, over 20 swaps after a warm-up: f1 = blocks
// assigned → the start of the frame that draws them (the budget, ≤ 50 ms), swap = one frame later, full = every block
// drawn, sync = the assignment itself. Run by run.sh.
import "Katniss"
import "Katniss/ProseModel.js" as PM
ShellRoot {
  FloatingWindow {
    id: win
    implicitWidth: 820; implicitHeight: 520
    color: Tokens.window
    property var mds: []
    property var parsed: []
    property int n: 0
    property real t0: 0
    property var times: []
    property var parseMs: []
    property var syncs: []
    property var full: []
    property var f1: []
    property int frames: 0
    Flickable { id: fl; anchors.fill: parent; contentHeight: prose.height; clip: true
      Prose { id: prose; width: 470 } }
    function load(p) { var x = new XMLHttpRequest(); x.open("GET", "file://" + p, false); x.send(); return x.responseText }
    Component.onCompleted: {
      mds = [load(Quickshell.env("PERF_DIR") + "/a.md"), load(Quickshell.env("PERF_DIR") + "/b.md")]
      for (var i = 0; i < 2; i++) { var s = Date.now(); parsed.push(PM.parse(mds[i])); parseMs.push(Date.now() - s) }
      tick.start()
    }
    Timer { id: tick; interval: 400; onTriggered: { win.t0 = Date.now(); prose.blocks = win.parsed[win.n % 2]; win.syncs.push(Date.now() - win.t0); win.n++; win.frames = 0; win.waiting = true } }
    property bool waiting: false
    FrameAnimation { running: win.waiting; onTriggered: { if (!win.waiting) return; ++win.frames; if (win.frames === 1) win.f1.push(Date.now() - win.t0); if (win.frames === 2) win.times.push(Date.now() - win.t0); if (win.frames < 2 || (prose.shown !== undefined && prose.shown < prose.count)) return; win.waiting = false; win.full.push(Date.now() - win.t0);
        if (win.times.length < 21) tick.start(); else { var t = win.times.slice(1).sort(function(a,b){return a-b});
          var f = win.f1.slice(1).sort(function(a,b){return a-b}); console.log("PERF f1 median=" + f[9] + " p95=" + f[18] + " blocks=" + win.parsed[0].length + " parse_ms=" + win.parseMs + " swap_ms median=" + t[10] + " p95=" + t[18] + " max=" + t[19] + " full=" + win.full.slice(1).sort(function(a,b){return a-b}) + " sync=" + win.syncs.slice(1).sort(function(a,b){return a-b})); Qt.quit() } } }
  }
}
