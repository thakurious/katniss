import QtQuick
import QtTest
import Quickshell

// Offscreen harness: drives Panel through a scripted session against `katniss-paneld --mock` and
// saves each state to out/<name>.png. Never touches the live session.
ShellRoot {
  id: shell
  property int step: 0
  property bool walked: false
  property var steps: []
  // A "press" step's name: its state is logged (":post") on the next tick.
  property string pending: ""
  readonly property string out: Quickshell.env("HARNESS_OUT")

  Panel {
    id: panel
  }

  // Real pointer events (QtTest): a click selects a row, a double click runs it, a click outside closes.
  TestCase {
    id: tc
    name: "panel"
    when: shell.walked
    // The y of a row in the list on screen, from the model (pooled delegates can be stale).
    function rowY(rowId) {
      var m = panel.current.model
      var y = 0
      for (var i = 0; i < m.count; i++) {
        var t = m.get(i).rowType
        if (m.get(i).rowId === rowId)
          return y
        y += t === "header" ? 28 : (t === "fold" ? 26 : (t === "row" ? 48 : 36))
      }
      return -1
    }
    function test_pointer() {
      panel.harnessSkipOnboarding()
      tc.wait(600)
      panel.open("{}")
      tc.wait(400)
      panel.harnessType("notes")
      tc.wait(900)
      var before = panel.selection
      var lv = panel.current.listView
      var y = rowY("app:obsidian") + 20
      tc.mouseMove(lv, 100, y)
      tc.wait(100)
      tc.mouseClick(lv, 100, y)
      tc.wait(200)
      console.log("HARNESS click " + JSON.stringify({"before": before, "after": panel.selection, "opened": panel.opened, "type": panel.selectedType}))
      var picked = panel.selection
      tc.mouseDoubleClickSequence(lv, 100, y)
      tc.wait(400)
      console.log("HARNESS dblclick " + JSON.stringify({"opened": panel.opened, "lastOpened": panel.lastOpened, "picked": picked}))
      panel.open("{}")
      tc.wait(500)
      tc.mouseClick(panel.harnessWindowItem(), 4, 4)
      tc.wait(400)
      console.log("HARNESS outside " + JSON.stringify({"opened": panel.opened}))
    }
  }

  Component.onCompleted: {
    var script = JSON.parse(Quickshell.env("HARNESS_SCRIPT") || "[]")
    shell.steps = script
    timer.start()
  }

  Timer {
    id: timer
    interval: 400
    onTriggered: {
      if (shell.pending.length) {
        console.log("HARNESS " + shell.pending + ":post " + panel.harnessKeys())
        shell.pending = ""
      }
      if (shell.step >= shell.steps.length) {
        // HARNESS_CLICKS: the pointer test below runs (and ends the app) instead of quitting.
        if (Quickshell.env("HARNESS_CLICKS"))
          shell.walked = true
        else
          Qt.quit()
        return
      }
      var s = shell.steps[shell.step++]
      var wait = s.wait || 400
      if (s.do === "ready")
        panel.harnessSkipOnboarding()
      else if (s.do === "open")
        panel.open(s.payload ? JSON.stringify(s.payload) : "{}")
      else if (s.do === "clipboard")
        panel.openClipboard()
      else if (s.do === "type")
        panel.harnessType(s.text)
      else if (s.do === "down")
        panel.moveSelection(1)
      else if (s.do === "up")
        panel.moveSelection(-1)
      else if (s.do === "tab")
        panel.harnessTab(s.id)
      else if (s.do === "close")
        panel.dismiss()
      else if (s.do === "age")
        panel.closedAt -= s.seconds

      else if (s.do === "command")
        panel.runCommand(s.id)
      else if (s.do === "enter")
        panel.openSelected()
      else if (s.do === "key-enter")
        panel.pressEnter(s.how || "plain")
      else if (s.do === "back")
        panel.goBack()
      else if (s.do === "esc")
        panel.escapeStep()
      else if (s.do === "actions")
        panel.harnessActions()
      else if (s.do === "call")
        panel.harnessCall(s.target || "panel", s.fn, s.args || [])
      else if (s.do === "log")
        console.log("HARNESS " + s.what + " " + panel.harnessState())
      else if (s.do === "logext")
        console.log("HARNESS " + s.what + " " + panel.harnessExtState())
      else if (s.do === "logdetail")
        console.log("HARNESS " + s.what + " " + panel.harnessDetail())
      else if (s.do === "key")
        panel.harnessKey(s.key, s.mods || 0, s.text || "")
      else if (s.do === "drag") {
        // A real mouse drag over the extension pane (pane coordinates), in steps; `mods` on the press (Shift).
        var it = panel.harnessPane(), f = s.from, t = s.to
        tc.mousePress(it, f[0], f[1], Qt.LeftButton, s.mods || 0)
        for (var k = 1; k <= 4; k++)
          tc.mouseMove(it, f[0] + (t[0] - f[0]) * k / 4, f[1] + (t[1] - f[1]) * k / 4)
        tc.mouseRelease(it, t[0], t[1], Qt.LeftButton, s.mods || 0)
      } else if (s.do === "paneclick")
        tc.mouseClick(panel.harnessPane(), s.at[0], s.at[1], Qt.LeftButton, s.mods || 0)
      else if (s.do === "readkey")
        panel.harnessReaderKey(s.key, s.mods || 0, s.text || "")
      else if (s.do === "logq")
        console.log("HARNESS " + s.what + " " + panel.harnessQ())
      else if (s.do === "pick")
        panel.harnessPickAction(s.id)
      else if (s.do === "click" || s.do === "dblclick") {
        // A real pointer event (QtTest) on what the panel names: the accessory's trigger, a menu option, a tile.
        var t = panel.harnessClickTarget(s.what, s.index || 0)
        if (t && s.do === "click")
          tc.mouseClick(t.item, t.x, t.y)
        else if (t)
          tc.mouseDoubleClickSequence(t.item, t.x, t.y)
      } else if (s.do === "logui")
        console.log("HARNESS " + s.what + " " + panel.harnessUiState())
      else if (s.do === "press") {
        // A real key event (QtTest) into the panel's window, wherever focus is (Phase 17.Q round 2: the keymap check);
        // the state before is logged now (":pre"), after on the next tick (":post").
        if (s.what)
          console.log("HARNESS " + s.what + ":pre " + panel.harnessKeys())
        panel.harnessKeyReset()
        tc.keyClick(s.key, s.mods || 0)
        shell.pending = s.what || ""
      } else if (s.do === "logkeys")
        console.log("HARNESS " + s.what + " " + panel.harnessKeys())
      else if (s.do === "shot")
        panel.harnessShot(shell.out + "/" + s.name + ".png")
      timer.interval = wait
      timer.start()
    }
  }
}
