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
    // Her voice off (A25): a spoken request answered on screen only shows its words whole at once.
    {"name": "voice-silent", "acts": [shell.voice({"state": "done", "text": "Three are in progress: meetings and discussions, the pacing report, and the export timeout.", "spoken": "", "silent": true, "buttons": []})], "wait": 600},
    {"name": "voice-stream-a", "acts": [shell.voice({"state": "done", "text": "Three are in progress: meetings and discussions, the pacing report, and the export timeout.", "spoken": "Three are in progress:", "buttons": []})], "wait": 600, "speech": true},
    {"name": "voice-stream-b", "acts": [shell.voice({"state": "done", "text": "Three are in progress: meetings and discussions, the pacing report, and the export timeout.", "spoken": "Three are in progress: meetings and discussions, the pacing", "buttons": []})], "wait": 900},
    {"name": "voice-stream-long", "acts": [shell.voice({"state": "done", "text": "x", "spoken": "…the app search again. I couldn't open DataGrip at first. My app search kept failing on my side, so I couldn't see whether it was installed. It works now: DataGrip is open on your second workspace, with the analytics database connected.", "buttons": []})], "wait": 700, "speech": true},
    {"name": "voice-asking", "acts": [shell.voice({"state": "asking", "text": "Today's Daybook is still a draft. Send the draft, or yesterday's?", "spoken": "Today's Daybook is still a draft. Send the draft, or yesterday's?", "choices": ["The draft", "Yesterday's", "Write today's now"], "buttons": []})], "wait": 1300},
    {"name": "voice-confirm", "acts": [shell.voice({"state": "confirm", "text": "Today: priced the SSO vendors, fixed AD-2320, reviewed Robin's pull request.", "spoken": "Today: priced the SSO vendors, fixed AD-2320, reviewed Robin's pull request.", "proposal": "Send this to Jazer on Slack?", "buttons": ["send", "show", "cancel"], "tone": "accent"}, [{"id": "send", "label": "Send"}, {"id": "show", "label": "Show"}, {"id": "cancel", "label": "Cancel"}])]},
    // Folded with work in flight (A24 follow-up): the pill stays and says what runs, the worst state first.
    {"name": "voice-work-one", "acts": [shell.voice({"state": "done", "text": "", "buttons": [], "folded": true, "tone": "calm", "working": 1,
        "work": [{"kind": "thread", "title": "Analytics ETL health check", "state": "running", "minutes": 3}]}, [], "Katniss")], "wait": 900},
    {"name": "voice-work-many", "acts": [shell.voice({"state": "done", "text": "", "buttons": [], "folded": true, "tone": "calm", "working": 3,
        "work": [{"kind": "thread", "title": "Review PR 1558", "state": "running", "minutes": 1}, {"kind": "thread", "title": "Review PR 1559", "state": "needs you", "minutes": 4},
                 {"kind": "request", "title": "Sprint report", "state": "working"}]}, [], "Katniss")], "wait": 900},
    {"name": "voice-done", "acts": [shell.voice({"state": "done", "text": "Timer 25:00 tea", "buttons": ["undo"], "folded": true, "tone": "success"}, [{"id": "undo", "label": "Undo"}], "Timer 25:00 tea")], "wait": 1300},
    // Her console (A21): a card with a table and three tabs, a preview on the visible tab, the overview, the console.
    {"name": "console-card", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 7,
        "tabs": [{"stream": 7, "title": "Jira sprint", "glyph": "watch", "visible": true}, {"stream": 8, "title": "Jazer", "glyph": "done"}, {"stream": 9, "title": "Auth thread", "glyph": "done", "fresh": true}],
        "turns": [{"heard": "how many of my Jira tasks are pending?", "lede": "Seven, and two are overdue.", "step": {"text": "Checked Jira · 1.2 s", "live": false},
                   "blocks": [{"type": "heading", "level": 1, "html": "7 open in this sprint, 2 overdue"}, {"type": "results", "title": "7 open in this sprint", "columns": ["key", "summary", "status", "due"], "rows": [{"cells": ["AD-2320", "Fix login redirect after SSO", "In review", "2 days late"], "entity": {"kind": "jira", "id": "AD-2320"}}, {"cells": ["AD-2331", "Rate-limit the OTP endpoint", "To do", "due yesterday"], "entity": {"kind": "jira", "id": "AD-2331"}}, {"cells": ["AD-2342", "Mandate retry backoff", "In progress", "today"]}, {"cells": ["AD-2350", "Payout report CSV export", "To do", "Friday"]}, {"cells": ["AD-2357", "Pacing chart tooltips", "To do", "next Monday"]}], "total": 7, "matched": 7, "sort": "due"}, {"type": "suggestions", "items": ["Only the overdue ones", "Sort them by priority"]}]}]})], "wait": 900},
    {"name": "console-preview", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 8,
        "tabs": [{"stream": 7, "title": "Jira sprint", "glyph": "watch"}, {"stream": 8, "title": "Jazer", "glyph": "needs", "visible": true}],
        "turns": [{"heard": "tell Jazer on Slack I'm on it", "lede": "I'll tell Jazer you're on it.", "step": {"text": "Checked Slack · 0.3 s", "live": false},
                   "blocks": [{"type": "preview", "title": "Message Jazer", "text": "I'm on it."}]}]})], "wait": 900},
    // A routine's card (A26): drawn by the host from her routine call; the waiting line and a failed check stand out.
    {"name": "console-routine", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 9,
        "tabs": [{"stream": 7, "title": "Jira sprint", "glyph": "done"}, {"stream": 9, "title": "Slack desk", "glyph": "needs", "visible": true}],
        "turns": [{"heard": "keep an eye on the support channel and answer payout questions from the FAQ", "lede": "That's a routine. I've drafted it; one thing to settle.",
                   "blocks": [{"type": "routine", "routine": 3, "name": "Slack desk", "state": "draft", "version": 2,
                               "rows": [["Watches", "Slack, every 2 min · #artist-support"], ["On its own", "slack post message: rule 1"], ["Asks first", "slack dm: telling Arjun"], ["Never", "Promise a date"], ["Runs", "10:00 to 19:00, while the laptop is awake"], ["Tells you", "When it needs you; a digest at 13:00 and 18:00"], ["Costs", "At most 150 requests a day"]],
                               "rules": ["A payout question the FAQ answers: reply in the thread.", "Over 50,000 or missing for 30 days: hand it to Arjun."],
                               "waiting": [{"kind": "question", "title": "Who answers Kabir's zero payout?", "context": "Spotify's October report came two days late; the run on the 15th went without it.",
                                            "would": "Tell him it comes in the December run.", "buttons": [{"label": "Arjun", "say": "Answer Slack desk's question 4: Arjun"}, {"label": "And next time too", "say": "Answer Slack desk's question 4 as it would, and do the same next time"}]},
                                           {"kind": "draft", "title": "Reply to Studio Nine", "text": "Hi team, September's payout is held because the bank returned it; Arjun will write to you today.",
                                            "buttons": [{"label": "Send it", "say": "Send Slack desk's draft 5"}, {"label": "Drop it", "say": "Drop Slack desk's draft 5"}]}], "problems": [],
                               "buttons": [{"label": "Try it on yesterday", "say": "Try Slack desk on yesterday first"}, {"label": "Start it", "say": "Start Slack desk"}]}]}]})], "wait": 300},
    {"name": "console-routines", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 9, "tabs": [{"stream": 9, "title": "Routines", "glyph": "done", "visible": true}],
        "turns": [{"heard": "what did my routines do today?", "lede": "Eleven things; one needs you.",
                   "blocks": [{"type": "routines", "requests": 38, "rows": [{"name": "Slack desk", "state": "live", "today": "7 done · 2 handed on", "waiting": 1},
                                                                             {"name": "Mail to todos", "state": "live", "today": "3 done", "waiting": 0},
                                                                             {"name": "Weekday standup", "state": "paused", "today": "Nothing yet today", "waiting": 0}],
                               "buttons": [{"label": "Open Routines", "say": "Show my routines in the panel"}]}]}]})], "wait": 300},
    {"name": "console-wide", "acts": [shell.consoleAct({"shape": "card", "width": 880, "visible": 7, "tabs": [],
        "turns": [{"heard": "which pull requests are open?", "lede": "Five, one with failing checks.", "blocks": [{"type": "results", "title": "5 open", "columns": ["number", "title", "state", "author", "updated"], "rows": [{"cells": ["412", "MFA behind a flag", "open", "you", "today"]}], "total": 5, "matched": 5}]}]})], "wait": 900},
    {"name": "console-many", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 6, "tabs": [{"stream": 1, "title": "Tab number 1 with a long title", "glyph": "done"},{"stream": 2, "title": "Tab number 2 with a long title", "glyph": "done"},{"stream": 3, "title": "Tab number 3 with a long title", "glyph": "done"},{"stream": 4, "title": "Tab number 4 with a long title", "glyph": "done"},{"stream": 5, "title": "Tab number 5 with a long title", "glyph": "done"},{"stream": 6, "title": "Tab number 6 with a long title", "glyph": "done", "visible": true},{"stream": 7, "title": "Tab number 7 with a long title", "glyph": "done"},{"stream": 8, "title": "Tab number 8 with a long title", "glyph": "done"},{"stream": 9, "title": "Tab number 9 with a long title", "glyph": "done"}],
        "turns": [{"heard": "and which of those are in progress?", "lede": "Two are in progress.", "blocks": []}]})], "wait": 900},
    {"name": "console-overview", "acts": [shell.consoleAct({"shape": "overview", "width": 720, "visible": 7,
        "tabs": [{"stream": 7, "title": "Jira sprint", "glyph": "watch"}, {"stream": 8, "title": "Jazer", "glyph": "needs"}],
        "overview": [{"conversation": 8, "subject": "Jazer", "state": "confirm", "text": "Message ready. Send it?"}, {"conversation": 7, "subject": "Jira sprint", "state": "done", "thinking": true, "text": "Watching AD-2320"}], "turns": []})], "wait": 900},
    {"name": "console-focus", "acts": [shell.consoleAct({"shape": "console", "width": 720, "visible": 7, "focus": true, "tabs": [],
        "turns": [{"heard": "what's on my plate today?", "lede": "Three todos; the pacing report is due.", "blocks": [{"type": "paragraph", "html": "Three open, <b>one due today</b>."}, {"type": "list", "ordered": false, "items": [{"html": "Pacing report for the label", "blocks": []}, {"html": "Invoice for November", "blocks": []}, {"html": "Review PR 412", "blocks": []}]}, {"type": "table", "header": ["Todo", "Due"], "rows": [["Pacing report", "today"], ["Invoice", "Friday"]]}]}]})], "wait": 900},
    // Her words keep pace with her voice (D57 (1)): the lede never shows past `reveal`, then goes on from where it was.
    {"name": "console-reveal", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 5, "tabs": [{"stream": 5, "title": "Sprint", "glyph": "done", "visible": true}, {"stream": 6, "title": "Mail", "glyph": "done"}],
        "turns": [{"turn": 3, "heard": "what's in progress?", "lede": "Three are in progress. The pacing report is late.", "reveal": 22, "state": "done", "blocks": []}]})], "wait": 900},
    {"name": "console-reveal-more", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 5, "tabs": [{"stream": 5, "title": "Sprint", "glyph": "done", "visible": true}, {"stream": 6, "title": "Mail", "glyph": "done"}],
        "turns": [{"turn": 3, "heard": "what's in progress?", "lede": "Three are in progress. The **pacing report** is late.", "reveal": 53, "state": "done", "blocks": []}]})], "wait": 900},
    // Her words' timeline (A29): points relative to the state's start (made absolute when it runs); at 350 ms only the
    // first point (200 ms) has passed.
    {"name": "console-plan", "plan": true, "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 5, "tabs": [{"stream": 5, "title": "Sprint", "glyph": "done", "visible": true}],
        "turns": [{"turn": 9, "heard": "what's in progress?", "lede": "Three are in progress. The pacing report is late.", "reveal": 0,
                   "reveal_plan": [[200, 5], [700, 22]], "state": "done", "blocks": []}]})], "wait": 350},
    {"name": "console-typed", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 6, "tabs": [{"stream": 5, "title": "Sprint", "glyph": "done"}, {"stream": 6, "title": "Mail", "glyph": "thinking", "visible": true}],
        "turns": [{"turn": 1, "heard": "any mail?", "lede": "Nothing needs you in mail today.", "state": "working", "blocks": []}]})], "wait": 900},
    {"name": "voice-error", "acts": [shell.voice({"state": "error", "text": "Jira didn't answer in time. Nothing was changed.", "buttons": [], "tone": "warning"})], "wait": 900},
    // The deck (A28.2): three requests in one tab, the newest card in front, the others behind it.
    {"name": "console-deck", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 5, "tabs": [{"stream": 5, "title": "Sprint", "glyph": "done", "visible": true}],
        "turns": [{"key": "g1", "turn": 1, "heard": "how many are open?", "lede": "Seven are open in this sprint.", "state": "done", "blocks": [], "past": true},
                  {"key": "g2", "turn": 2, "heard": "which are mine?", "lede": "Three are yours.", "state": "done", "blocks": [], "past": true},
                  {"key": "g3", "turn": 3, "heard": "when is my standup?", "lede": "At 4:30, in twenty minutes.", "state": "done", "blocks": []}]})], "wait": 900},
    // A request on its way (A28.1): the fresh card listens in front of the tab's last answer.
    {"name": "console-listening", "acts": [shell.consoleAct({"shape": "card", "width": 720, "visible": 5, "tabs": [{"stream": 5, "title": "Sprint", "glyph": "done", "visible": true}],
        "turns": [{"key": "g3", "turn": 3, "heard": "when is my standup?", "lede": "At 4:30, in twenty minutes.", "state": "done", "blocks": []},
                  {"key": "g4", "turn": 0, "heard": "", "lede": "", "state": "listening", "blocks": [], "fresh": true}]})], "wait": 900, "mic": true},
    // Minimized (A28.3): her pill says what she does, in one line.
    {"name": "voice-mini-rest", "acts": [shell.voice({"state": "done", "text": "", "folded": true, "mini": true, "buttons": []})], "wait": 900},
    {"name": "voice-mini-listening", "acts": [shell.voice({"state": "listening", "text": "", "mini": true, "buttons": ["stop"]})], "wait": 900, "mic": true},
    {"name": "voice-mini-working", "acts": [shell.voice({"state": "working", "text": "Asking Jira.", "steps": ["Asking Jira"], "mini": true, "working": 2,
                                                         "work": [{"kind": "t3", "title": "Login fix", "state": "running", "minutes": 6}], "buttons": ["stop"]})], "wait": 900},
    {"name": "voice-mini-long", "acts": [shell.voice({"state": "asking", "text": "Anna's bug now has a thread in acme-platform working on the payout fix; want me to follow it and tell you when it lands?",
                                                      "mini": true, "working": 1, "work": [{"kind": "t3", "title": "Payout fix", "state": "running", "minutes": 2}], "buttons": []})], "wait": 900},
    // Her answer is ready but her voice hasn't started: the pill must not show it whole (2026-12-03); once she says it, it streams.
    {"name": "voice-mini-answer", "acts": [shell.voice({"state": "done", "text": "You have three PRs waiting and two Jira tickets due today.", "mini": true, "buttons": []})], "wait": 900},
    {"name": "voice-mini-answer-spoken", "acts": [shell.voice({"state": "done", "text": "You have three PRs waiting and two Jira tickets due today.", "spoken": "You have three PRs", "mini": true, "buttons": []})], "wait": 900},
    {"name": "voice-mini-confirm", "acts": [shell.voice({"state": "confirm", "text": "Merge PR 412 into main?", "proposal": "Merge PR 412 into main?", "mini": true, "buttons": ["send", "cancel"]})], "wait": 900},
    {"name": "voice-quiet", "acts": [shell.voice({"state": "working", "text": "Checking your todos.", "tools": [{"name": "Todos", "icon": "list-checks", "done": false}], "buttons": ["stop"], "quiet": true})], "wait": 900},
    {"name": "voice-split", "acts": [shell.voice({"state": "listening", "text": "Listening…", "buttons": ["stop"]}), {"id": "backup", "icon": "progress", "title": "Backing up", "progress": 0.4, "value": "40%", "priority": 10, "actions": []}], "wait": 900, "mic": true},
    // A timer's buttons can't be pressed on a bubble: beside her face it is a row too.
    {"name": "voice-timer-row", "acts": [shell.voice({"state": "listening", "text": "Listening…", "buttons": ["stop"]}), shell.timer(false)], "wait": 900, "mic": true},
    // Several activities at once (todo 730): what waits for the person gets its own pressable row beside her face, which
    // shrinks to a line to make room.
    {"name": "voice-review-working", "acts": [shell.voice({"state": "working", "text": "Reading today's Daybook.", "steps": ["Reading today's Daybook."], "tools": [], "buttons": ["stop"]}), shell.review()], "wait": 900},
    {"name": "voice-review-listening", "acts": [shell.voice({"state": "listening", "text": "Listening…", "buttons": ["stop"]}), shell.review(), shell.recording()], "wait": 900, "mic": true},
    {"name": "voice-review-confirm", "acts": [shell.voice({"state": "confirm", "text": "Merge PR 412 into main?", "proposal": "Merge PR 412 into main?", "buttons": ["send", "cancel"]}), shell.review()], "wait": 900},
    {"name": "voice-review-done", "acts": [shell.voice({"state": "done", "text": "Three are in progress.", "spoken": "Three are in progress.", "buttons": []}), shell.review()], "wait": 900},
    {"name": "voice-review-many", "acts": [shell.voice({"state": "working", "text": "Checking.", "steps": ["Checking"], "buttons": ["stop"]}), shell.review(), shell.discard(), shell.recording(), shell.timer(false)], "wait": 900},
    {"name": "review-under-timer", "acts": [shell.timer(false), shell.review()], "wait": 900},
    {"name": "voice-reduced", "acts": [shell.voice({"state": "working", "text": "Checking your todos and Jira.", "tools": [{"name": "Todos", "icon": "list-checks", "done": true}, {"name": "Jira", "icon": "ticket", "done": false}], "buttons": ["stop"]})], "reduce": true, "wait": 300}
  ]

  function consoleAct(c) {
    var a = shell.voice({"state": "done", "text": "", "spoken": "", "buttons": [], "tone": "calm"}, [], "Katniss")
    a.console = c
    return a
  }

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

  function review() {
    return {"id": "katniss-review", "icon": "file-check", "title": "Meeting notes ready to review", "subtitle": "Weekly sync · 2 tasks for you", "priority": 80, "needs_you": true,
            "actions": [{"id": "review", "label": "Review", "opens": {"ext": "katniss", "view_id": "meetings", "params": {"review": "m1"}}}, {"id": "dismiss", "label": "Later"}]}
  }
  function discard() {
    return {"id": "katniss-discard", "icon": "trash-2", "title": "Discard this recording?", "subtitle": "The audio is deleted and nothing is kept", "priority": 95, "needs_you": true,
            "actions": [{"id": "discard-yes", "label": "Discard", "danger": true}, {"id": "keep", "label": "Keep"}]}
  }
  function recording() {
    return {"id": "katniss-recording", "icon": "circle-dot", "title": "● 12:04 Weekly sync", "subtitle": "recording", "priority": 85,
            "actions": [{"id": "stop", "label": "Stop"}, {"id": "mark", "label": "Mark moment"}]}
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

    // ---- her console, used as a person would (2026-11-30: Esc did nothing; "every button" must work) ----
    // The first visible item under `root` the predicate accepts.
    function find(root, pred) {
      if (!root || root.visible === false)
        return null
      if (pred(root))
        return root
      var kids = root.children || []
      for (var i = 0; i < kids.length; i++) {
        var f = tc.find(kids[i], pred)
        if (f)
          return f
      }
      return null
    }
    function byText(t) {
      return tc.find(view, function (it) {
        return it.text === t && it.width > 0 && it.hasOwnProperty("font")
      })
    }
    function byIcon(n, after) {
      return tc.find(view, function (it) {
        return it.hasOwnProperty("stroke") && it.name === n && it.width > 0 && (!after || it.mapToItem(view, 0, 0).x > after)
      })
    }
    // The rightmost such icon (the header's close sits right of every tab's ×).
    function rightmostIcon(n) {
      var best = null
      var walk = function (it) {
        if (!it || it.visible === false)
          return
        if (it.hasOwnProperty("stroke") && it.name === n && it.width > 0
            && (!best || it.mapToItem(view, 0, 0).x > best.mapToItem(view, 0, 0).x))
          best = it
        var kids = it.children || []
        for (var i = 0; i < kids.length; i++)
          walk(kids[i])
      }
      walk(view)
      return best
    }
    property var got: []
    function act(a, b) {
      if (a === "katniss.voice")
        tc.got = tc.got.concat([b])
    }
    function console1() {
      return shell.consoleAct({"shape": "console", "width": 720, "visible": 7, "focus": true, "typed_voice": false, "text": 1,
                               "contrast": "normal", "attachments": [], "pinned": false, "overview": [], "scroll": {"pages": 0, "n": 0},
                               "subcommands": [{"name": "/routine", "what": "Make something run on its own"}, {"name": "/routines", "what": "Open your routines"}],
                               "tabs": [{"stream": 7, "title": "Jira sprint", "glyph": "done", "visible": true}, {"stream": 8, "title": "Jazer", "glyph": "done"}],
                               "turns": [{"turn": 1, "heard": "check the export thread", "lede": "It's still running.", "state": "done", "step": null,
                                          "receipts": [{"kind": "local", "title": "Logged 1 h", "undo": true}],
                                          "blocks": [{"type": "thread", "thread": "thr-1", "title": "Export fix", "state": "running", "minutes": 3,
                                                      "steps": ["Ran a command"], "branch": "fix/export", "prs": 0, "summary": null},
                                                     {"type": "preview", "title": "Message Jazer", "text": "On it."},
                                                     {"type": "suggestions", "items": ["Show its steps"]}],
                                          "buttons": [], "question": null, "choices": []}]})
    }
    function click(what, item) {
      console.log("HARNESS console-click " + JSON.stringify({"what": what, "found": !!item}))
      if (item)
        tc.mouseClick(item)
      tc.wait(150)
    }
    function test_console() {
      view.reduceMotion = true
      view.expandedByUser = false
      view.activities = [tc.console1()]
      view.action.connect(tc.act)
      tc.wait(900)
      tc.click("tab Jazer", tc.byText("Jazer"))
      tc.click("new tab", tc.byIcon("plus"))
      tc.click("Open in T3", tc.byText("Open in T3"))
      tc.click("Stop it", tc.byText("Stop it"))
      tc.click("Send", tc.byText("Send"))
      tc.click("Don't send", tc.byText("Don't send"))
      tc.click("suggestion", tc.byText("Show its steps"))
      tc.click("receipt Undo", tc.byText("Undo"))
      tc.click("voice switch", tc.byText("Voice"))
      tc.click("Aa", tc.byText("Aa"))
      tc.click("A+", tc.byText("A+"))
      tc.click("High contrast", tc.byText("High contrast"))
      // Keys in the typing line, as the person types.
      view.focusConsole()
      tc.wait(100)
      tc.keyClick(Qt.Key_Escape) // the text settings are open: Esc closes them first, the console stays
      tc.keyClick(Qt.Key_N, Qt.ControlModifier | Qt.ShiftModifier)
      tc.keyClick(Qt.Key_Tab, Qt.ControlModifier)
      tc.keyClick(Qt.Key_Delete, Qt.ControlModifier)
      tc.keyClick(Qt.Key_H)
      tc.keyClick(Qt.Key_I)
      tc.keyClick(Qt.Key_Return)
      // "/" offers her subcommands (A26): Tab takes the first, ↵ sends it.
      tc.keyClick(Qt.Key_Slash)
      tc.keyClick(Qt.Key_R)
      tc.keyClick(Qt.Key_O)
      tc.keyClick(Qt.Key_Tab)
      tc.keyClick(Qt.Key_Return)
      tc.keyClick(Qt.Key_Escape)
      tc.wait(100)
      tc.click("minimize", tc.byIcon("minimize-2"))
      tc.click("dock", tc.byIcon("panel-right"))
      tc.click("close", tc.rightmostIcon("x"))
      console.log("HARNESS console-actions " + JSON.stringify(tc.got))
      view.action.disconnect(tc.act)
    }

    // ---- several at once (todo 730): her face is busy and the person talks; the buttons beside it still work ----
    function test_waiting_rows() {
      view.reduceMotion = true
      view.expandedByUser = false
      view.activities = [shell.voice({"state": "listening", "text": "Listening…", "buttons": ["stop"]}), shell.review(), shell.recording()]
      tc.wait(500)
      const before = view.voice.state
      const clicks = {}
      for (const what of ["Review", "Later", "Stop", "Mark moment"]) {
        const it = tc.byText(what)
        clicks[what] = !!it && it.mapToItem(view, 0, 0).y >= view.pillItem.y + view.pillItem.height
        if (it)
          tc.mouseClick(it)
        tc.wait(100)
      }
      // Her face goes on listening while they are pressed: nothing the buttons do touches it.
      console.log("HARNESS waiting-click " + JSON.stringify({"found": clicks, "voiceBefore": before, "voiceAfter": view.voice.state, "face": shell.faceShape()}))
    }

    // ---- minimized (A28.3, 3B): the pointer on her pill opens the console, gone from it folds it ----
    function test_mini_peek() {
      view.reduceMotion = true
      view.expandedByUser = false
      tc.got = []
      view.action.connect(tc.act)
      view.activities = [shell.voice({"state": "done", "text": "", "folded": true, "mini": true, "buttons": []})]
      tc.wait(500)
      tc.mouseMove(view.pillItem, view.pillItem.width / 2, view.pillItem.height / 2)
      tc.wait(400)
      const opened = tc.got.slice()
      // The daemon answers with the console, peeking; the pointer leaves it.
      const c = tc.console1()
      c.voice.mini = true
      c.console.shape = "card"
      c.console.focus = false
      c.console.peek = true
      view.activities = [c]
      tc.wait(300)
      tc.mouseMove(view, 5, view.height - 5)
      tc.wait(900)
      console.log("HARNESS mini-peek " + JSON.stringify({"opened": opened, "all": tc.got}))
      view.action.disconnect(tc.act)
    }

    // ---- Review is reachable (todo 730, live 2026-12-01): pointing at her minimized pill or at the Review row did not
    // open the 700 px console (which threw the row out of reach), and Review pressed after the pointer came over it ----
    function test_review_hover() {
      view.reduceMotion = true
      view.expandedByUser = false
      tc.got = []
      view.action.connect(tc.act)
      view.activities = [shell.voice({"state": "done", "text": "", "folded": true, "mini": true, "buttons": []}), shell.review()]
      tc.wait(500)
      tc.mouseMove(view.pillItem, view.pillItem.width / 2, view.pillItem.height / 2)
      tc.wait(500)
      const onPill = tc.got.slice()
      const review = tc.byText("Review")
      tc.mouseMove(review, review.width / 2, review.height / 2)
      tc.wait(500)
      const onRow = tc.got.slice()
      const y0 = Math.round(view.waitingItem.y)
      tc.mouseClick(review)
      tc.wait(100)
      // The console already peeks (opened before the notice came); the pointer on the row keeps it there instead of
      // folding it out from under the button, and the button can still be pressed.
      const c = tc.console1()
      c.voice.mini = true
      c.console.shape = "card"
      c.console.focus = false
      c.console.peek = true
      view.activities = [c, shell.review()]
      tc.wait(300)
      const row = tc.byText("Later")
      tc.mouseMove(row, row.width / 2, row.height / 2)
      tc.wait(900)
      const peekOpenOnRow = tc.got.slice()
      tc.mouseMove(view, 5, view.height - 5)
      tc.wait(900)
      console.log("HARNESS review-hover " + JSON.stringify({"onPill": onPill, "onRow": onRow, "rowY": y0, "onRowWhilePeeking": peekOpenOnRow, "afterLeaving": tc.got}))
      view.action.disconnect(tc.act)
    }

    // ---- the deck (A28.2): PgUp / PgDn, Home / End and the wheel move through the cards, one at a time ----
    function deckTurn(n, ask, lede) {
      return {"key": "g" + n, "turn": n, "heard": ask, "lede": lede, "state": "done", "step": null, "receipts": [],
              "blocks": [], "buttons": [], "question": null, "choices": [], "past": n < 3}
    }
    function test_deck() {
      view.reduceMotion = true
      view.expandedByUser = false
      var c = tc.console1()
      c.console.turns = [tc.deckTurn(1, "how many are open?", "Seven are open."), tc.deckTurn(2, "which are mine?", "Three are yours."),
                         tc.deckTurn(3, "when is my standup?", "At 4:30.")]
      view.activities = [c]
      tc.wait(600)
      var fronts = [shell.consoleProp("front", -1)]
      view.focusConsole()
      tc.wait(100)
      tc.keyClick(Qt.Key_PageUp)
      fronts.push(shell.consoleProp("front", -1))
      tc.keyClick(Qt.Key_Home)
      fronts.push(shell.consoleProp("front", -1))
      tc.keyClick(Qt.Key_PageDown)
      fronts.push(shell.consoleProp("front", -1))
      tc.keyClick(Qt.Key_End)
      fronts.push(shell.consoleProp("front", -1))
      // One notch up over the card: an earlier card; a second notch at once is the same gesture, ignored.
      var card = tc.byText("At 4:30.")
      tc.mouseWheel(card, 10, 5, 0, 120)
      tc.mouseWheel(card, 10, 5, 0, 120)
      fronts.push(shell.consoleProp("front", -1))
      tc.wait(400)
      tc.mouseWheel(tc.byText("Three are yours."), 10, 5, 0, -120)
      fronts.push(shell.consoleProp("front", -1))
      console.log("HARNESS deck " + JSON.stringify({"fronts": fronts, "count": shell.consoleProp("deckCount", -1),
                                                    "touchpad": shell.consoleProp("wheelTakesTouchpad", false),
                                                    "shown": !!tc.byText("At 4:30."), "behind": !!tc.byText("Seven are open.")}))
    }
  }

  // The face's shape as drawn (its child of the pill).
  function consoleProp(name, none) {
    const p = view.pillItem
    for (let i = 0; i < p.children.length; i++)
      if (p.children[i].shownTabs !== undefined)
        return p.children[i][name]
    return none
  }

  function faceShape() {
    return shell.faceProp("shape", "")
  }
  function faceProp(name, none) {
    var p = view.pillItem
    // Her face (VoiceIsland: it has `spoken`), not the console beside it.
    for (let i = 0; i < p.children.length; i++)
      if (p.children[i].shape !== undefined && p.children[i].spoken !== undefined)
        return p.children[i][name]
    return none
  }

  FloatingWindow {
    id: win
    visible: true
    color: "#c9ccd1"
    // Room for her console (A21) at its largest; offscreen windows don't resize after they map.
    implicitWidth: 1000
    implicitHeight: 960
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
          "workLine": view.voiced ? String(shell.faceProp("workLine", "")) : "",
          "newest": view.voiced ? shell.faceProp("newestInView", false) : false,
          "scrolled": view.voiced ? shell.faceProp("olderScrolled", false) : false,
          "console": view.consoled ? String(view.consoleBlock.shape) : "",
          "consoleFocus": view.consoleFocus,
          "tabsShown": view.consoled ? (shell.consoleProp("shownTabs", []) || []).length : 0,
          "tabsAll": view.consoled ? (shell.consoleProp("tabs", []) || []).length : 0,
          "revealed": view.consoled ? (shell.consoleProp("revealed", {}) || {}) : {},
          "rowsBuilt": view.consoled ? shell.consoleProp("rowsBuilt", -1) : -1,
          "front": view.consoled ? shell.consoleProp("front", -1) : -1,
          "deckCount": view.consoled ? shell.consoleProp("deckCount", -1) : -1,
          "miniText": view.voiced ? String(shell.faceProp("miniText", "")) : "",
          "miniFits": view.voiced ? shell.faceProp("miniFits", true) : true,
          "waiting": view.waiting.length,
          "rows": view.waitingShown.length,
          "rowsY": Math.round(view.waitingItem.y),
          "rowsH": Math.round(view.waitingItem.height),
          "rowsW": Math.round(view.waitingItem.width),
          "rowsVisible": view.waitingItem.visible,
          "shrunk": view.faceShrunk,
          "implicitH": Math.round(view.implicitHeight)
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
      if (st.plan)
        for (const a of st.acts)
          for (const t of (a.console && a.console.turns) || [])
            t.reveal_plan = (t.reveal_plan || []).map(p => [Date.now() + p[0], p[1]])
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
