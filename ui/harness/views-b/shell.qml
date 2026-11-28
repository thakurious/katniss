pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import "Katniss"

// Phase 17.F part B, offscreen: the surfaces the panel harness can't reach on its own. Onboarding's five steps in the
// panel's window size (plus the model downloading and a failed download), Quick Look with a fake result, and the
// Island drawing an icon name it doesn't know. One picture per state in $HARNESS_OUT, one HARNESS line each.
ShellRoot {
  id: shell
  readonly property string out: Quickshell.env("HARNESS_OUT")
  property int at: 0

  // What Onboarding and Quick Look ask of the daemon, answered with nothing.
  QtObject {
    id: fake
    signal lineEvent(var msg)
    signal configArrived(var cfg)
    property var config: ({
        "hotkey": "SUPER + D"
      })
    property var sent: []
    function modelStatus() {
    }
    function modelDownload(a) {
      fake.sent = fake.sent.concat(["model_download:" + a])
    }
    function configSet(p) {
    }
    function setHotkey(c) {
    }
    function revealRow(r) {
      fake.sent = fake.sent.concat(["reveal:" + (r && r.path)])
    }
    function copyPath(r) {
      fake.sent = fake.sent.concat(["copy:" + (r && r.path)])
    }
  }

  readonly property var steps: [
    {"name": "onboarding-1-welcome", "step": 0},
    {"name": "onboarding-2-folders", "step": 1, "estimates": true},
    {"name": "onboarding-3-code", "step": 2, "code": true, "model": {"downloading": true, "bytes": 380000000, "total": 865000000, "present": false}},
    {"name": "onboarding-4-shortcut", "step": 3, "model": {"downloading": true, "bytes": 610000000, "total": 865000000, "present": false}},
    {"name": "onboarding-5-ready", "step": 4, "model": {"present": false, "error": "no network (could not resolve huggingface.co)"}},
    {"name": "onboarding-back", "step": 2, "back": true},
    {"name": "quicklook", "look": true},
    {"name": "island-unknown", "island": true}
  ]

  FloatingWindow {
    id: win
    visible: true
    color: Tokens.window
    implicitWidth: Tokens.windowWidth
    implicitHeight: Tokens.windowHeight

    Item {
      id: stage
      anchors.fill: parent

      Onboarding {
        id: onboard
        anchors.fill: parent
        client: fake
        visible: !look.visible && !islandStage.visible
      }

      QuickLook {
        id: look
        anchors.fill: parent
        visible: false
        client: fake
        total: 12
        position: 3
        row: ({
            "name": "lease-agreement-2024.pdf",
            "place": "p. 3",
            "path": "/home/me/Documents/lease-agreement-2024.pdf"
          })
        preview: ({})
        onStep: function (by) {
          console.log("HARNESS look-step " + JSON.stringify({"by": by}))
        }
      }

      Rectangle {
        id: islandStage
        anchors.fill: parent
        visible: false
        color: "#c9ccd1"
        Rectangle {
          width: parent.width
          height: 26
          color: "#1e2127"
        }
        IslandView {
          id: island
          y: 32
          anchors.horizontalCenter: parent.horizontalCenter
          reduceMotion: true
        }
      }
    }
  }

  Timer {
    id: timer
    interval: 600
    running: true
    property bool settle: false
    onTriggered: {
      if (settle) {
        var s = shell.steps[shell.at - 1]
        var state = {}
        if (s.look !== undefined)
          state = {"title": look.name, "sent": fake.sent}
        else if (s.island)
          state = {"icons": island.activities.map(function (a) {
                return island.iconName(a)
              })}
        else
          state = {"step": onboard.step, "canGoBack": onboard.canGoBack, "continue": onboard.continueTitle, "failed": onboard.modelFailed, "progress": Math.round(onboard.modelProgress * 100)}
        console.log("HARNESS " + s.name + " " + JSON.stringify(state))
        stage.grabToImage(function (r) {
          r.saveToFile(shell.out + "/" + s.name + ".png")
        })
        settle = false
        interval = 400
        start()
        return
      }
      if (shell.at >= shell.steps.length) {
        Qt.quit()
        return
      }
      var st = shell.steps[shell.at++]
      look.visible = !!st.look
      islandStage.visible = !!st.island
      if (st.look) {
        look.forceActiveFocus()
      } else if (st.island) {
        island.activities = [{"id": "note", "icon": "✎", "title": "Katniss note", "priority": 5, "actions": []}, {"id": "rec", "icon": "record", "title": "Recording", "priority": 4, "actions": []}]
      } else {
        onboard.step = st.step
        onboard.modelInfo = st.model || ({})
        if (st.estimates)
          onboard.applyEstimates(onboard.folderRows.map(function (r, i) {
            return {"path": r.path, "files": 120 * (i + 1), "est_seconds": 90 * (i + 1), "by_kind": {"screenshot": 40 * (i + 1), "pdf": 12 * (i + 1)}}
          }))
        if (st.code)
          onboard.searchCode = true
        if (st.back) {
          onboard.step = 2
          onboard.forceActiveFocus()
          onboard.back()
        }
      }
      settle = true
      interval = st.island ? 900 : 700
      start()
    }
  }
}
