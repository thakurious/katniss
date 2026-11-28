pragma ComponentBehavior: Bound
import QtQuick
import QtTest
import Quickshell
import "Katniss"

// Phase 17.Q round 2, offscreen: Quick Look (its own window, not the panel) through every global key, by real key events
// (QtTest). Before each key it is shown again on a fake result; after it, one HARNESS line says what happened: closed,
// a step to the previous / next result, or what it asked the client (open, reveal, copy).
ShellRoot {
  id: shell
  property int at: 0
  property bool closed: false
  property var steps: []
  property var sent: []
  property bool ready: false
  readonly property var keys: JSON.parse(Quickshell.env("KEYMAP_LOOK_KEYS") || "[]")

  QtObject {
    id: fake
    function openRow(r) {
      shell.sent = shell.sent.concat(["open:" + (r && r.path)])
    }
    function revealRow(r) {
      shell.sent = shell.sent.concat(["reveal:" + (r && r.path)])
    }
    function copyPath(r) {
      shell.sent = shell.sent.concat(["copy:" + (r && r.path)])
    }
  }

  FloatingWindow {
    id: win
    visible: true
    color: Tokens.window
    implicitWidth: 1200
    implicitHeight: 800

    QuickLook {
      id: look
      anchors.fill: parent
      client: fake
      total: 12
      position: 3
      row: ({
          "name": "lease-agreement-2024.pdf",
          "place": "p. 3",
          "path": "/home/me/Documents/lease-agreement-2024.pdf"
        })
      preview: ({})
      onClosed: shell.closed = true
      onStep: function (by) {
        shell.steps = shell.steps.concat([by])
      }
    }
  }

  Timer {
    interval: 500
    running: true
    onTriggered: shell.ready = true
  }

  TestCase {
    id: tc
    name: "quicklook"
    when: shell.ready
    function test_keys() {
      for (var i = 0; i < shell.keys.length; i++) {
        var k = shell.keys[i]
        shell.closed = false
        shell.steps = []
        shell.sent = []
        look.forceActiveFocus()
        tc.wait(30)
        tc.keyClick(k.key, k.mods || 0)
        tc.wait(30)
        console.log("HARNESS look:" + k.name + " " + JSON.stringify({
          "closed": shell.closed,
          "steps": shell.steps,
          "sent": shell.sent,
          "focus": look.activeFocus || shell.closed
        }))
      }
      Qt.quit()
    }
  }
}
