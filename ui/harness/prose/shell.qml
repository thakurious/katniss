pragma ComponentBehavior: Bound
import QtQuick
import QtTest
import Quickshell
import "Katniss"
import "Katniss/ProseModel.js" as PM
import "fixtures.js" as F

// Prose specimen (Phase 17.D): realistic notes, answers and code drawn by Prose in detail-pane-sized cards,
// plus a stream with its caret, saved as one picture. Prints one HARNESS line per card. Offscreen only.
// Phase 17.Q: a card of the ext-ui-4 blocks (metrics, timeline, transcript hits, images), and one selection across the
// meeting card's blocks made with real mouse events (a drag, then Shift+click), logged as `prose-select` and
// `prose-shift` (what Ctrl+C would copy) before the picture is taken.
ShellRoot {
  id: shell
  readonly property string out: Quickshell.env("HARNESS_OUT")
  readonly property string repo: Quickshell.env("HARNESS_REPO")
  // HARNESS_ONLY=meeting,q draws only those cards (a screen-sized picture, for a GPU render of the same specimen).
  readonly property var only: (Quickshell.env("HARNESS_ONLY") || "").split(",").filter(function (x) { return x.length > 0 })
  readonly property var cards: shell.allCards.filter(function (c) { return !shell.only.length || shell.only.indexOf(c.name) >= 0 })
  readonly property var allCards: [
    { "name": "meeting", "blocks": PM.parse(F.meeting) },
    { "name": "answer", "blocks": PM.parse(F.answer) },
    { "name": "code", "blocks": PM.parse(F.code) },
    { "name": "katniss-paneld", "blocks": F.blocks },
    { "name": "stream", "blocks": PM.parse(F.stream), "caret": true },
    { "name": "q", "blocks": F.q(shell.repo) }
  ]

  // Each card's Prose and selection, by card index (filled as the cards are made).
  property var drawnProse: []
  property var selections: []

  TestCase {
    id: tc
    name: "prose"
    when: false
  }

  FloatingWindow {
    visible: true
    color: Tokens.window
    implicitWidth: shell.cards.length * 500 + 20
    implicitHeight: 1100

    Rectangle {
      id: sheet
      anchors.fill: parent
      color: Tokens.window
      Row {
        x: 10
        y: 10
        spacing: 10
        Repeater {
          model: shell.cards
          delegate: Rectangle {
            id: card
            required property var modelData
            required property int index
            width: 490
            height: 1080
            radius: Tokens.radiusMd
            color: Tokens.surface1
            Prose {
              id: prose
              x: 20
              y: 16
              width: card.width - 40
              blocks: card.modelData.blocks
              caret: !!card.modelData.caret
              selectByMouse: false
              Component.onCompleted: shell.drawnProse[card.index] = prose
            }
            ProseSelection {
              id: sel
              anchors.fill: prose
              scope: prose
              Component.onCompleted: shell.selections[card.index] = sel
            }
          }
        }
      }
    }

    Timer {
      running: true
      interval: 1200
      onTriggered: {
        for (var i = 0; i < shell.cards.length; i++) {
          var d = shell.cards[i], p = shell.drawnProse[i]
          var state = {
            "blocks": d.blocks.length,
            "types": d.blocks.map(function (b) { return b.type }),
            "height": Math.round(p.implicitHeight),
            "measure": Math.round(p.measure),
            "drawn": p.children.length
          }
          if (d.name === "q") {
            var kids = [], imgs = []
            for (var k = 0; k < p.children.length; k++) {
              var it = p.children[k].item
              if (!it)
                continue
              kids.push(Math.round(it.height))
            }
            state.heights = kids
          }
          console.log("HARNESS prose-" + d.name + " " + JSON.stringify(state))
        }
        // A drag from the first heading ("Summary") into the second list's first item, with real mouse events.
        var s = shell.selections[shell.cards.map(function (c) { return c.name }).indexOf("meeting")]
        if (!s) {
          shot.start()
          return
        }
        tc.mousePress(s, 30, 8)
        tc.mouseMove(s, 60, 40)
        tc.mouseMove(s, 120, 200)
        tc.mouseMove(s, 90, 300)
        tc.mouseRelease(s, 90, 300)
        console.log("HARNESS prose-select " + JSON.stringify({ "text": s.text() }))
        shot.start()
      }
    }
    Timer {
      id: shot
      interval: 300
      onTriggered: {
        sheet.grabToImage(function (r) {
          r.saveToFile(shell.out)
          // Shift+click extends the same selection (from its anchor) down to the third list's last item.
          var s = shell.selections[shell.cards.map(function (c) { return c.name }).indexOf("meeting")]
          if (!s) {
            Qt.quit()
            return
          }
          tc.mouseClick(s, 200, 430, Qt.LeftButton, Qt.ShiftModifier)
          console.log("HARNESS prose-shift " + JSON.stringify({ "text": s.text() }))
          tc.mouseClick(s, 200, 430)
          console.log("HARNESS prose-clear " + JSON.stringify({ "text": s.text() }))
          Qt.quit()
        })
      }
    }
  }
}
