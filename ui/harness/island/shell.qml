import QtQuick
import QtTest
import Quickshell
import "Katniss"

// Offscreen Island harness: IslandView in a plain window (no layer shell offscreen), driven
// through its states; each step logs the shape's geometry and saves a picture.
ShellRoot {
  id: shell
  property int step: 0
  // The state walk is over: the click test (QtTest, real pointer events) runs, then the app ends.
  property bool walked: false
  readonly property string out: Quickshell.env("HARNESS_OUT")
  readonly property real t0: Date.now() / 1000
  property var steps: [
    {"name": "hidden", "acts": []},
    {"name": "compact", "acts": [shell.keylock()]},
    {"name": "split", "acts": [shell.keylock(), shell.timer(false)]},
    {"name": "expanded", "acts": [shell.keylock(), shell.timer(false)], "expand": true},
    {"name": "alert", "acts": [shell.timer(true)]},
    {"name": "alert-settled", "acts": [shell.timer(true)], "wait": 4600},
    {"name": "progress", "acts": [{"id": "backup", "icon": "progress", "title": "Backing up", "progress": 0.4, "value": "40%", "priority": 10, "actions": []}]},
    {"name": "more", "acts": [shell.keylock(), shell.timer(false), {"id": "a", "title": "A", "priority": 5, "actions": []}, {"id": "b", "title": "B", "priority": 4, "actions": []}]},
    {"name": "gone", "acts": []},
    {"name": "reduced", "acts": [shell.keylock()], "reduce": true, "wait": 60},
    // Her face (A17.12): one activity, katniss.voice, through every state.
    {"name": "voice-summoned", "acts": [shell.voice({"state": "listening", "text": "Listening…", "buttons": ["stop"]})], "wait": 140, "mic": true},
    {"name": "voice-listening", "acts": [shell.voice({"state": "listening", "text": "Listening…", "buttons": ["stop"]})], "wait": 900, "mic": true},
    {"name": "voice-heard", "acts": [shell.voice({"state": "heard", "text": "Send Jazer a message on Slack with today's Daybook", "heard": "send Jazair a message on Slack with today's Daybook", "fixes": [{"heard": "Jazair", "meant": "Jazer"}], "buttons": ["stop"]})]},
    {"name": "voice-working", "acts": [shell.voice({"state": "working", "text": "Reading today's Daybook.", "steps": ["Reading today's Daybook."], "tools": [{"name": "Daybook", "icon": "calendar", "done": true}, {"name": "Names", "icon": "user", "done": true}, {"name": "Slack", "icon": "message-square", "done": false}], "buttons": ["stop"]})], "wait": 1100},
    {"name": "voice-speaking", "acts": [shell.voice({"state": "done", "text": "You have two meetings left today, and Robin is waiting on your review of the pricing page.", "spoken": "You have two meetings left today, and Robin", "buttons": []})], "wait": 1500, "speech": true},
    // Her words stream as they are heard: nothing of the answer before her voice, then exactly what was said.
    {"name": "voice-before", "acts": [shell.voice({"state": "done", "text": "Three are in progress: meetings and discussions, the pacing report, and the export timeout.", "spoken": "", "buttons": []})], "wait": 600},
    {"name": "voice-stream-a", "acts": [shell.voice({"state": "done", "text": "Three are in progress: meetings and discussions, the pacing report, and the export timeout.", "spoken": "Three are in progress:", "buttons": []})], "wait": 600, "speech": true},
    {"name": "voice-stream-b", "acts": [shell.voice({"state": "done", "text": "Three are in progress: meetings and discussions, the pacing report, and the export timeout.", "spoken": "Three are in progress: meetings and discussions, the pacing", "buttons": []})], "wait": 900},
    {"name": "voice-stream-long", "acts": [shell.voice({"state": "done", "text": "x", "spoken": "…the app search again. I couldn't open DataGrip at first. My app search kept failing on my side, so I couldn't see whether it was installed. It works now: DataGrip is open on your second workspace, with the analytics database connected.", "buttons": []})], "wait": 700, "speech": true},
    {"name": "voice-asking", "acts": [shell.voice({"state": "asking", "text": "Today's Daybook is still a draft. Send the draft, or yesterday's?", "spoken": "Today's Daybook is still a draft. Send the draft, or yesterday's?", "choices": ["The draft", "Yesterday's", "Write today's now"], "buttons": []})], "wait": 1300},
    {"name": "voice-confirm", "acts": [shell.voice({"state": "confirm", "text": "Today: priced the SSO vendors, fixed AD-2320, reviewed Robin's pull request.", "spoken": "Today: priced the SSO vendors, fixed AD-2320, reviewed Robin's pull request.", "proposal": "Send this to Jazer on Slack?", "buttons": ["send", "show", "cancel"], "tone": "accent"}, [{"id": "send", "label": "Send"}, {"id": "show", "label": "Show"}, {"id": "cancel", "label": "Cancel"}])]},
    {"name": "voice-done", "acts": [shell.voice({"state": "done", "text": "Timer 25:00 tea", "buttons": ["undo"], "folded": true, "tone": "success"}, [{"id": "undo", "label": "Undo"}], "Timer 25:00 tea")], "wait": 1300},
    {"name": "voice-error", "acts": [shell.voice({"state": "error", "text": "Jira didn't answer in time. Nothing was changed.", "buttons": [], "tone": "warning"})], "wait": 900},
    {"name": "voice-quiet", "acts": [shell.voice({"state": "working", "text": "Checking your todos.", "tools": [{"name": "Todos", "icon": "list-checks", "done": false}], "buttons": ["stop"], "quiet": true})], "wait": 900},
    {"name": "voice-split", "acts": [shell.voice({"state": "listening", "text": "Listening…", "buttons": ["stop"]}), shell.timer(false)], "wait": 900, "mic": true},
    {"name": "voice-reduced", "acts": [shell.voice({"state": "working", "text": "Checking your todos and Jira.", "tools": [{"name": "Todos", "icon": "list-checks", "done": true}, {"name": "Jira", "icon": "ticket", "done": false}], "buttons": ["stop"]})], "reduce": true, "wait": 300}
  ]

  function voice(block, actions, title) {
    var b = block
    b.conversation = 7
    return {"id": "katniss.voice", "icon": "audio-lines", "title": title || block.text, "priority": 95, "actions": actions || [{"id": "stop", "label": "Stop"}], "voice": b}
  }

  // Fake levels: a voice-like envelope at 30 Hz for the mic or her speech while a step asks for it.
  property string levels: ""
  Timer {
    interval: 33
    repeat: true
    running: shell.levels.length > 0
    property real t: 0
    onTriggered: {
      t += 0.033
      var l = Math.max(0, Math.min(1, 0.45 + 0.35 * Math.sin(t * 7.3) * Math.sin(t * 2.1) + 0.15 * Math.sin(t * 17)))
      if (shell.levels === "mic") {
        view.micLevel = l
        view.micAt = Date.now()
      } else {
        view.speechLevel = l
        view.speechAt = Date.now()
      }
    }
  }

  function keylock() {
    return {"id": "keylock", "icon": "lock", "title": "Keyboard locked", "subtitle": "The mouse still works", "ends_at": shell.t0 + 42, "total": 60, "priority": 100, "actions": [{"id": "unlock", "label": "Unlock"}]}
  }
  function timer(done) {
    return done ? {"id": "timer:7", "icon": "timer", "title": "Tea", "subtitle": "Time's up", "value": "Done", "priority": 90, "alert": true, "actions": [{"id": "add300", "label": "+5 min"}, {"id": "dismiss", "label": "Dismiss"}]}
      : {"id": "timer:7", "icon": "timer", "title": "Tea", "subtitle": "25:00 timer", "ends_at": shell.t0 + 1500, "total": 1500, "priority": 50, "actions": [{"id": "pause", "label": "Pause"}, {"id": "add60", "label": "+1 min"}, {"id": "cancel", "label": "Cancel", "danger": true}]}
  }

  // Each expanded button, pressed with a real pointer click: the action must reach `onAction`.
  TestCase {
    id: tc
    name: "island"
    when: shell.walked && win.visible
    function press(name, acts, chip) {
      view.reduceMotion = true
      view.expandedByUser = true
      view.activities = acts
      tc.wait(500)
      var item = view.actionChips.itemAt(chip)
      console.log("HARNESS " + name + "-chip " + JSON.stringify({"found": !!item, "w": item ? Math.round(item.width) : 0, "h": item ? Math.round(item.height) : 0}))
      if (item)
        tc.mouseClick(item)
      tc.wait(200)
    }
    function test_clicks() {
      tc.press("unlock", [shell.keylock()], 0)
      tc.press("pause", [shell.timer(false)], 0)
      tc.press("add", [shell.timer(false)], 1)
      tc.press("cancel", [shell.timer(false)], 2)
    }
  }

  // The face's shape as drawn (its child of the pill).
  function faceShape() {
    return shell.faceProp("shape", "")
  }
  function faceProp(name, none) {
    var p = view.pillItem
    for (var i = 0; i < p.children.length; i++)
      if (p.children[i].shape !== undefined)
        return p.children[i][name]
    return none
  }

  FloatingWindow {
    id: win
    visible: true
    color: "#c9ccd1"
    implicitWidth: 760
    implicitHeight: 280
    Item {
      id: stage
      anchors.fill: parent
    // The bar the island hangs from.
    Rectangle {
      width: parent.width
      height: 26
      color: "#1e2127"
    }
    IslandView {
      id: view
      y: 32
      anchors.horizontalCenter: parent.horizontalCenter
      onAction: function (a, b) {
        console.log("HARNESS action " + JSON.stringify({"activity": a, "action": b}))
      }
    }
    }
  }

  Timer {
    id: timer
    interval: 300
    running: true
    property bool settle: false
    onTriggered: {
      if (settle) {
        var s = shell.steps[shell.step - 1]
        var pill = view.pillItem
        var bubble = view.bubbleItem
        console.log("HARNESS " + s.name + " " + JSON.stringify({
          "mode": view.mode,
          "mapped": view.mapped,
          "w": Math.round(pill.width),
          "h": Math.round(pill.height),
          "x": Math.round(pill.x),
          "y": Math.round(pill.y),
          "bubble": bubble.shown ? Math.round(bubble.width) : 0,
          "viewWidth": Math.round(view.width),
          "alert": view.alertId,
          "counting": view.counting,
          "voice": view.voiced ? view.voice.state : "",
          "face": view.voiced ? faceShape() : "",
          "shown": view.voiced ? String(shell.faceProp("shownText", "")).length : 0,
          "words": view.voiced ? String(shell.faceProp("shownText", "")) : "",
          "newest": view.voiced ? shell.faceProp("newestInView", false) : false,
          "scrolled": view.voiced ? shell.faceProp("olderScrolled", false) : false
        }))
        stage.grabToImage(function (r) {
          r.saveToFile(shell.out + "/island-" + s.name + ".png")
        })
        settle = false
        interval = 300
        start()
        return
      }
      if (shell.step >= shell.steps.length) {
        shell.walked = true
        return
      }
      var st = shell.steps[shell.step++]
      shell.levels = st.mic ? "mic" : (st.speech ? "speech" : "")
      view.reduceMotion = st.reduce === true
      view.expandedByUser = false
      view.hoverExpanded = false
      view.activities = st.acts
      if (st.expand)
        view.expandedByUser = true
      settle = true
      interval = st.wait || 1400
      start()
    }
  }
}
