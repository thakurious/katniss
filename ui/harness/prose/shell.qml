pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import "Trowel"
import "Trowel/ProseModel.js" as PM
import "fixtures.js" as F

// Prose specimen (Phase 17.D): realistic notes, answers and code drawn by Prose in detail-pane-sized cards,
// plus a stream with its caret, saved as one picture. Prints one HARNESS line per card. Offscreen only.
ShellRoot {
  id: shell
  readonly property string out: Quickshell.env("HARNESS_OUT")
  readonly property var cards: [
    { "name": "meeting", "blocks": PM.parse(F.meeting) },
    { "name": "answer", "blocks": PM.parse(F.answer) },
    { "name": "code", "blocks": PM.parse(F.code) },
    { "name": "troweld", "blocks": F.blocks },
    { "name": "stream", "blocks": PM.parse(F.stream), "caret": true }
  ]

  // Each card's Prose, by card index (filled as the cards are made).
  property var drawnProse: []

  FloatingWindow {
    visible: true
    color: Tokens.window
    implicitWidth: 5 * 500 + 20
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
              Component.onCompleted: shell.drawnProse[card.index] = prose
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
          console.log("HARNESS prose-" + d.name + " " + JSON.stringify({
            "blocks": d.blocks.length,
            "types": d.blocks.map(function (b) { return b.type }),
            "height": Math.round(p.implicitHeight),
            "measure": Math.round(p.measure),
            "drawn": p.children.length
          }))
        }
        sheet.grabToImage(function (r) {
          r.saveToFile(shell.out)
          Qt.quit()
        })
      }
    }
  }
}
