pragma ComponentBehavior: Bound
import QtQuick
import "DeskModel.js" as DeskModel
import "LucidePaths.js" as Lucide

// The Island's drawing (P-D29, PHASE9-PLAN.md §1.1): a near-black pill that grows out of the
// bar's bottom edge. Pure Item: Island.qml puts it on a layer surface, the harness in a window.
//   compact  — icon · title · trailing value (a countdown counts itself from `ends_at`)
//   split    — compact + a round bubble for the second activity (+N for more)
//   expanded — hover 300 ms, a click, or an alert: subtitle, progress bar, up to 3 buttons, the
//              other activities as lines
//   alert    — expanded with one bounce, back to compact after 4 s
// Every size change is one spring (UI-DESIGN island section); reduce motion makes it instant.
// Phase 17.F (design system: Island): a fixed near-black palette in every theme (#0b0b0d, text #f4f4f5 / #a1a1aa),
// no theme accent; icons are Lucide names (old KindIcon names map), and a name it doesn't know draws circle-help.
Item {
  id: root
  property var activities: []
  property bool reduceMotion: Motion.reduceMotion
  // Seconds (Unix) the countdowns read; ticks once a second only while something counts.
  property real now: Date.now() / 1000
  property bool expandedByUser: false
  property bool hoverExpanded: false
  property string alertId: ""
  property var alerted: ({})
  signal action(string activityId, string actionId)
  // Her face (A17.12): the mic's and her voice's levels (0…1) and when each last arrived (ms).
  property real micLevel: 0
  property real speechLevel: 0
  property real micAt: 0
  property real speechAt: 0
  // The expanded card's buttons (the click harness presses them).
  readonly property alias actionChips: actionRepeater

  readonly property var primary: activities.length ? activities[0] : null
  // The others, split in two: what is carried in its own row under the pill (below), and the rest, which keep the
  // bubble beside it. Nothing that has a button is ever only a bubble behind her face (todo 730: a finished meeting's
  // Review button sat under her working activity and could not be pressed).
  //   - an activity that `needs_you` (a Review button, a question, a preview) always gets a row;
  //   - while her face (or console) is the first activity, so does every other one that has a button, since a bubble
  //     can't be pressed there.
  readonly property var waiting: {
    const out = []
    for (let i = 1; i < root.activities.length; i++) {
      const a = root.activities[i]
      if (a.needs_you === true || (root.voiced && a.actions && a.actions.length > 0))
        out.push(a)
    }
    return out
  }
  readonly property var rest: root.activities.slice(1).filter(function (a) {
    return root.waiting.indexOf(a) < 0
  })
  readonly property var second: root.rest.length ? root.rest[0] : null
  // At most this many rows; the rest are counted ("+N more") and come up as these are dealt with.
  readonly property int waitingMax: 3
  readonly property var waitingShown: root.waiting.slice(0, root.waitingMax)
  // Something truly waits for the person: her working activity gives way (below).
  readonly property bool needy: root.waiting.some(function (a) {
    return a.needs_you === true
  })
  // Her face shrinks to its one line (the minimized form) while something waits, so both fit and neither hides the
  // other. Not when she herself waits for a yes or a choice, can't do it, or holds a button (Undo): that is what the
  // person must see first, and the rows sit beneath it.
  readonly property bool faceShrunk: root.voiced && root.needy && ["confirm", "asking", "error"].indexOf(String(root.voice.state)) < 0
                                     && !(root.primary.actions || []).some(function (a) {
                                       return a.id !== "stop"
                                     })
  // The first activity carries her face (`island-voice`): the pill becomes the VoiceIsland.
  readonly property var voice: root.primary && root.primary.voice ? root.primary.voice : null
  readonly property bool voiced: root.voice !== null
  // Her console (`island-console`, A21): a card, the console with focus, or the overview; the face otherwise.
  readonly property var consoleBlock: root.primary && root.primary.console ? root.primary.console : null
  // Docked to the side (A24): the console is drawn in its own panel there, and the Island keeps her face.
  property bool docked: false
  // The console's grip and see-through button (A24): the window that holds it moves, or steps aside.
  signal consoleMoveBy(real dx, real dy)
  signal consoleMoveEnd
  signal consoleSeeThrough
  readonly property bool consoled: root.consoleBlock !== null && ["card", "console", "overview"].indexOf(String(root.consoleBlock.shape)) >= 0
                                   && !(root.voice && root.voice.folded) && !root.docked
  readonly property bool consoleFocus: root.consoled && root.consoleBlock.shape === "console"
  readonly property int more: Math.max(0, root.rest.length - 1)
  readonly property bool expanded: root.primary !== null && !root.voiced && (root.expandedByUser || root.hoverExpanded || root.alertId.length > 0)
  readonly property string mode: !root.primary ? "hidden" : (root.voiced ? "voice" : (root.expanded ? "expanded" : (root.second ? "split" : "compact")))
  readonly property bool counting: {
    for (let i = 0; i < root.activities.length; i++)
      if (root.activities[i].ends_at)
        return true
    return false
  }
  // The island is still drawn while it shrinks away.
  readonly property bool mapped: root.primary !== null || shrinkTimer.running
  readonly property alias pillItem: pill
  // Its console's typing line takes the keyboard (Island calls it once its window has the keyboard).
  function focusConsole() {
    consoleView.takeFocus()
  }
  readonly property bool consoleTyping: consoleView.typing
  readonly property alias bubbleItem: bubble
  // The rows of what waits for the person, under the pill (the Island's input mask includes them).
  readonly property alias waitingItem: waitingCol

  readonly property color fill: "#0b0b0d"
  readonly property color ink: "#f4f4f5"
  readonly property color dim: "#a1a1aa"
  readonly property color track: Qt.rgba(1, 1, 1, 0.12)
  readonly property color dangerFill: Qt.rgba(1, 120 / 255, 110 / 255, 0.18)
  readonly property color dangerInk: "#ffb4ad"

  readonly property int compactHeight: 30
  readonly property int expandedWidth: 380
  // The expanded card is as tall as its content (title, bar, buttons, other lines) + margins.
  readonly property int expandedHeight: Math.max(60, Math.round(expandedCol.implicitHeight) + 26)
  readonly property int compactWidth: Math.max(168, Math.min(340, compactRow.implicitWidth + 28))

  // Wide and tall enough for her largest shape (confirm, 600 × ≤ 200) and a bubble beside it.
  implicitWidth: Math.max(root.expandedWidth + 40, Tokens.px(root.consoled ? 880 : 600) + 80)
  // The surface is the largest state's size (a resize each spring frame would cost a configure each time); the console
  // grows it once, to the screen's 70 %.
  // Under the pill, room for the rows that wait for the person (their largest count), so the surface never resizes as
  // they come and go.
  readonly property int waitingRoom: root.waitingMax * (root.waitingRowHeight + 6) + 24
  readonly property int waitingRowHeight: 44
  implicitHeight: (root.consoled ? Tokens.px(700) : 240) + root.waitingRoom

  function valueOf(a) {
    if (!a)
      return ""
    if (a.ends_at)
      return DeskModel.clock(a.ends_at - root.now)
    return a.value || ""
  }

  // 0…1 left of a countdown, else the activity's own progress; -1 for none.
  function fractionOf(a) {
    if (!a)
      return -1
    if (a.ends_at && a.total > 0)
      return Math.max(0, Math.min(1, (a.ends_at - root.now) / a.total))
    if (a.progress !== undefined && a.progress !== null)
      return Math.max(0, Math.min(1, a.progress))
    return -1
  }

  // Minimized (A28.3, 3B): pointing at her pill opens the console (`peek:1`, after 150 ms); the pointer leaving it folds
  // it back after 600 ms (`peek:0`), unless the typing line holds the keyboard. The daemon decides what shows (D40).
  readonly property bool miniOn: !!(root.voice && root.voice.mini)
  readonly property bool peeking: !!(root.consoleBlock && root.consoleBlock.peek)
  property bool hovering: false
  // The pointer is on a row of what waits for the person (a Review button): that is where it is going to press, so it
  // neither opens the console nor lets an open peek fold out from under it.
  property bool rowsHovered: false
  // Pointing at her pill opens the console only while nothing waits for the person: the console is 700 px tall and the
  // rows sit under whatever the pill is, so opening it on the way to Review threw the button out of reach (todo 730,
  // live 2026-12-01). A click on her face still opens it.
  readonly property bool peekByHover: root.miniOn && root.waiting.length === 0
  Timer {
    id: peekOpen
    interval: 150 // ds-allow: a hover's wait, not a motion duration
    onTriggered: if (root.peekByHover && !root.consoled && root.hovering && !root.rowsHovered && root.primary)
      root.action(root.primary.id, "peek:1")
  }
  Timer {
    id: peekClose
    interval: 600 // ds-allow: a hover's wait, not a motion duration
    onTriggered: {
      if (!root.peeking || root.hovering || root.rowsHovered || !root.primary)
        return
      if (consoleView.typing)
        peekClose.restart()
      else
        root.action(root.primary.id, "peek:0")
    }
  }
  // Opened by pointing, it folds once the pointer has gone, even if it never came over the console itself.
  onPeekingChanged: if (root.peeking && !root.hovering)
    peekClose.restart()

  // The rows of what waits report hover here.
  function rowsHoverChanged(on) {
    root.rowsHovered = on
    if (on) {
      peekOpen.stop()
      peekClose.stop()
    } else if (root.peeking && !root.hovering) {
      peekClose.restart()
    }
  }

  // The pill and the bubble report hover here; moving from one to the other doesn't collapse.
  function hoverChanged(on) {
    root.hovering = on
    if (root.miniOn) {
      if (on) {
        peekClose.stop()
        peekOpen.restart()
      } else {
        peekOpen.stop()
        peekClose.restart()
      }
    }
    if (on) {
      leaveTimer.stop()
      hoverTimer.restart()
    } else {
      hoverTimer.stop()
      leaveTimer.restart()
    }
  }

  // Older names (KindIcon, protocol v4 activities) and their Lucide icons.
  readonly property var iconAliases: ({
      "progress": "loader-circle",
      "record": "circle-dot",
      "sound": "volume-2",
      "refresh": "refresh-cw",
      "sleep": "moon",
      "checkcircle": "circle-check",
      "audio": "music",
      "doc": "file-text",
      "pdf": "file-text",
      "snippet": "braces",
      "process": "activity",
      "app": "layout-grid",
      "screenshot": "monitor",
      "bar": "app-window",
      "settings": "sliders-horizontal",
      "files": "copy",
      "html": "code",
      "touchpad": "square"
    })

  // The Lucide icon an activity draws: its own name, an old name's icon, bell when it names none, and circle-help
  // for a name the set doesn't have (a Unicode glyph such as "✎" included).
  function iconName(a) {
    var n = a && a.icon ? String(a.icon) : ""
    if (!n.length)
      return "bell"
    if (Lucide.has(n))
      return n
    return root.iconAliases[n] || "circle-help"
  }
  function iconKind(a) {
    return root.iconName(a)
  }

  onActivitiesChanged: {
    root.now = Date.now() / 1000
    if (!root.primary) {
      root.expandedByUser = false
      root.hoverExpanded = false
      root.alertId = ""
      shrinkTimer.restart()
      return
    }
    // A new alert (a timer finished) expands the island once and bounces.
    for (let i = 0; i < root.activities.length; i++) {
      const a = root.activities[i]
      const key = a.id + "@" + (a.ends_at || "") + (a.subtitle || "")
      if (a.alert && !root.alerted[key]) {
        const seen = root.alerted
        seen[key] = true
        root.alerted = seen
        root.alertId = a.id
        alertTimer.restart()
        bounce.restart()
        break
      }
    }
    if (root.alertId.length && !root.activities.some(function (x) {
        return x.id === root.alertId
      }))
      root.alertId = ""
  }

  Timer {
    id: tick
    interval: 1000
    repeat: true
    running: root.counting && root.primary !== null
    onTriggered: root.now = Date.now() / 1000
  }

  Timer {
    id: alertTimer
    interval: 4000
    onTriggered: root.alertId = ""
  }

  Timer {
    id: hoverTimer
    interval: 300
    onTriggered: root.hoverExpanded = true
  }

  Timer {
    id: leaveTimer
    interval: 200
    onTriggered: {
      root.hoverExpanded = false
      root.expandedByUser = false
    }
  }

  // Unmap only after the shrink has played.
  Timer {
    id: shrinkTimer
    interval: root.reduceMotion ? 0 : 320
  }

  Rectangle {
    id: pill
    readonly property real targetWidth: root.mode === "hidden" ? 96 : (root.consoled ? consoleView.targetWidth : (root.voiced ? face.targetWidth : (root.expanded ? root.expandedWidth : root.compactWidth)))
    readonly property real targetHeight: root.mode === "hidden" ? 0 : (root.consoled ? consoleView.targetHeight : (root.voiced ? face.targetHeight : (root.expanded ? root.expandedHeight : root.compactHeight)))
    anchors.top: parent.top
    x: (root.width - width - (bubble.shown ? bubble.width + 6 : 0)) / 2
    width: targetWidth
    height: targetHeight
    radius: Math.min(height / 2, root.expanded || root.voiced ? 22 : 15)
    color: root.fill
    // Her console is large and as dark as many windows: a faint edge keeps it a shape of its own (real-use, 2026-11-29).
    border.width: root.consoled ? 1 : 0
    border.color: Qt.rgba(1, 1, 1, 0.10)
    clip: true
    opacity: root.mode === "hidden" ? 0 : 1
    transformOrigin: Item.Top

    Behavior on width {
      enabled: !root.reduceMotion
      SpringAnimation {
        spring: 4
        damping: 0.32
        epsilon: 0.25
      }
    }
    Behavior on height {
      enabled: !root.reduceMotion
      SpringAnimation {
        spring: 4
        damping: 0.32
        epsilon: 0.25
      }
    }
    Behavior on opacity {
      enabled: !root.reduceMotion
      NumberAnimation {
        duration: 160
      }
    }

    SequentialAnimation {
      id: bounce
      NumberAnimation {
        target: pill
        property: "scale"
        to: root.reduceMotion ? 1 : 1.06
        duration: root.reduceMotion ? 0 : 140
        easing.type: Easing.OutQuad
      }
      SpringAnimation {
        target: pill
        property: "scale"
        to: 1
        spring: 5
        damping: 0.25
      }
    }

    // A HoverHandler stays hovered while the pointer is over the buttons inside; a MouseArea
    // here lost its hover to the buttons' own MouseAreas and the island collapsed under them.
    HoverHandler {
      onHoveredChanged: root.hoverChanged(hovered)
    }

    MouseArea {
      anchors.fill: parent
      onClicked: {
        if (root.consoled) {
          // A click on the console gives it focus (the input line), never steals it on its own (A21.7).
          if (!root.consoleFocus)
            root.action(root.primary.id, "focus:1")
          return
        }
        if (root.voiced) {
          // A click on her face opens the Assistant view (the whole conversation).
          root.action(root.primary.id, "open")
          return
        }
        if (root.alertId.length) {
          root.alertId = ""
          root.expandedByUser = false
          root.hoverExpanded = false
        } else
          root.expandedByUser = !root.expanded
      }
    }

    // ---- compact: icon · title · value
    Row {
      id: compactRow
      visible: !root.expanded && !root.voiced && root.primary !== null
      anchors.verticalCenter: parent.verticalCenter
      anchors.horizontalCenter: parent.horizontalCenter
      spacing: 8

      Item {
        width: 18
        height: 18
        anchors.verticalCenter: parent.verticalCenter
        Ring {
          anchors.fill: parent
          fraction: root.fractionOf(root.primary)
        }
        Icon {
          anchors.centerIn: parent
          name: root.iconName(root.primary)
          size: root.fractionOf(root.primary) >= 0 ? 10 : 16
          color: root.ink
        }
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: root.primary ? root.primary.title : ""
        color: root.ink
        font.family: Type.sans
        font.features: Type.features
        font.pixelSize: 12
        font.weight: Font.Medium
        elide: Text.ElideRight
        width: Math.min(implicitWidth, 190)
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        visible: text.length > 0
        text: root.valueOf(root.primary)
        color: root.ink
        font.family: Type.mono
        font.pixelSize: 12
        font.weight: Font.Medium
        font.features: {
          "tnum": 1
        }
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        visible: root.more > 0 && !root.second
        text: "+" + root.more
        color: root.dim
        font.family: Type.sans
        font.pixelSize: 11
      }
    }

    // ---- her face: the conversation as one living shape
    ConsoleView {
      id: consoleView
      anchors.fill: parent
      visible: root.consoled
      block: root.consoleBlock || ({})
      voice: root.voice || ({})
      micLevel: root.micLevel
      reduceMotion: root.reduceMotion
      onMoveBy: (dx, dy) => root.consoleMoveBy(dx, dy)
      onMoveEnd: root.consoleMoveEnd()
      onSeeThrough: root.consoleSeeThrough()
      onAction: function (id) {
        root.action(root.primary.id, id)
      }
    }

    VoiceIsland {
      id: face
      anchors.fill: parent
      visible: root.voiced && !root.consoled
      voice: root.voice || ({})
      shrunk: root.faceShrunk
      title: root.primary ? root.primary.title : ""
      actions: root.primary && root.primary.actions ? root.primary.actions : []
      micLevel: root.micLevel
      speechLevel: root.speechLevel
      micAt: root.micAt
      speechAt: root.speechAt
      reduceMotion: root.reduceMotion
      onAction: function (id) {
        root.action(root.primary.id, id)
      }
    }

    // ---- expanded: the first activity in full, the others as lines
    Column {
      id: expandedCol
      visible: root.expanded && root.primary !== null
      anchors.fill: parent
      anchors.margins: 14
      anchors.topMargin: 12
      spacing: 8

      Row {
        width: parent.width
        spacing: 10
        Item {
          width: 34
          height: 34
          Ring {
            anchors.fill: parent
            fraction: root.fractionOf(root.primary)
            thickness: 3
          }
          Icon {
            anchors.centerIn: parent
            name: root.iconName(root.primary)
            size: 18
            color: root.ink
          }
        }
        Column {
          width: parent.width - 44 - bigValue.width - 10
          anchors.verticalCenter: parent.verticalCenter
          spacing: 1
          Text {
            width: parent.width
            text: root.primary ? root.primary.title : ""
            color: root.ink
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: 14
            font.weight: Font.DemiBold
            elide: Text.ElideRight
          }
          Text {
            width: parent.width
            visible: text.length > 0
            text: (root.primary && root.primary.subtitle) ? root.primary.subtitle : ""
            color: root.dim
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: 12
            elide: Text.ElideRight
          }
        }
        Text {
          id: bigValue
          anchors.verticalCenter: parent.verticalCenter
          text: root.valueOf(root.primary)
          color: root.ink
          font.family: Type.mono
          font.pixelSize: 22
          font.weight: Font.Medium
          font.features: {
            "tnum": 1
          }
        }
      }

      Rectangle {
        width: parent.width
        height: 4
        radius: 2
        visible: root.fractionOf(root.primary) >= 0
        color: root.track
        Rectangle {
          height: parent.height
          radius: 2
          // No animation: it moves once a second, and on first show it must not grow from 0.
          width: parent.width * Math.max(0, root.fractionOf(root.primary))
          color: root.ink
        }
      }

      Row {
        spacing: 8
        visible: !!(root.primary && root.primary.actions && root.primary.actions.length > 0)
        Repeater {
          id: actionRepeater
          model: (root.primary && root.primary.actions) ? root.primary.actions : []
          delegate: Rectangle {
            id: chip
            required property var modelData
            width: label.implicitWidth + 24
            height: 26
            radius: 13
            color: chip.modelData.danger ? (btn.containsMouse ? Qt.rgba(1, 120 / 255, 110 / 255, 0.3) : root.dangerFill) : Qt.rgba(1, 1, 1, btn.containsMouse ? 0.18 : 0.1)
            Text {
              id: label
              anchors.centerIn: parent
              text: chip.modelData.label
              color: chip.modelData.danger ? root.dangerInk : root.ink
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: 12
              font.weight: Font.Medium
            }
            MouseArea {
              id: btn
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: root.action(root.primary.id, chip.modelData.id)
            }
          }
        }
      }

      Repeater {
        model: root.rest.slice(0, 2)
        delegate: Item {
          id: line
          required property var modelData
          width: expandedCol.width
          height: 22
          Rectangle {
            width: parent.width
            height: 1
            color: Qt.rgba(1, 1, 1, 0.08)
          }
          Icon {
            anchors.left: parent.left
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 1
            name: root.iconName(line.modelData)
            size: 14
            color: root.dim
          }
          Text {
            anchors.left: parent.left
            anchors.leftMargin: 22
            anchors.right: lineValue.left
            anchors.rightMargin: 8
            anchors.bottom: parent.bottom
            text: line.modelData.title + (line.modelData.subtitle ? " · " + line.modelData.subtitle : "")
            color: root.dim
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: 12
            elide: Text.ElideRight
          }
          Text {
            id: lineValue
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            text: root.valueOf(line.modelData)
            color: root.ink
            font.family: Type.mono
            font.pixelSize: 12
            font.features: {
              "tnum": 1
            }
          }
        }
      }
    }
  }

  // ---- what waits for the person: one row each under the pill, always pressable
  Column {
    id: waitingCol
    width: Math.min(root.width, 460)
    // Under the pill, wherever its spring has taken it.
    x: (root.width - width) / 2
    y: pill.y + pill.height + 6
    spacing: 6
    visible: root.mode !== "hidden" && root.waiting.length > 0
    HoverHandler {
      onHoveredChanged: root.rowsHoverChanged(hovered)
    }
    Repeater {
      id: waitingRepeater
      model: root.waitingShown
      delegate: Rectangle {
        id: wrow
        required property var modelData
        readonly property var acts: wrow.modelData.actions || []
        width: waitingCol.width
        height: root.waitingRowHeight
        radius: 16
        color: root.fill
        border.width: wrow.modelData.needs_you === true ? 1 : 0
        border.color: Qt.rgba(1, 1, 1, 0.14)
        Icon {
          id: wicon
          anchors.left: parent.left
          anchors.leftMargin: 14
          anchors.verticalCenter: parent.verticalCenter
          name: root.iconName(wrow.modelData)
          size: 16
          color: root.ink
        }
        Row {
          id: wbuttons
          anchors.right: parent.right
          anchors.rightMargin: 10
          anchors.verticalCenter: parent.verticalCenter
          spacing: 6
          Repeater {
            model: wrow.acts
            delegate: Rectangle {
              id: wchip
              required property var modelData
              required property int index
              readonly property bool first: wchip.index === 0
              width: wlabel.implicitWidth + 22
              height: 26
              radius: 13
              color: wchip.modelData.danger ? (wbtn.containsMouse ? Qt.rgba(1, 120 / 255, 110 / 255, 0.3) : root.dangerFill) : Qt.rgba(1, 1, 1, wbtn.containsMouse ? 0.22 : (wchip.first ? 0.14 : 0.07))
              Text {
                id: wlabel
                anchors.centerIn: parent
                text: wchip.modelData.label
                color: wchip.modelData.danger ? root.dangerInk : (wchip.first ? root.ink : root.dim)
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: 12
                font.weight: Font.Medium
              }
              MouseArea {
                id: wbtn
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.action(wrow.modelData.id, wchip.modelData.id)
              }
            }
          }
        }
        Column {
          anchors.left: wicon.right
          anchors.leftMargin: 10
          anchors.right: wbuttons.left
          anchors.rightMargin: 10
          anchors.verticalCenter: parent.verticalCenter
          spacing: 1
          Text {
            width: parent.width
            text: wrow.modelData.title
            color: root.ink
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: 12
            font.weight: Font.Medium
            elide: Text.ElideRight
          }
          Text {
            width: parent.width
            visible: text.length > 0
            text: wrow.modelData.subtitle || root.valueOf(wrow.modelData)
            color: root.dim
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: 11
            elide: Text.ElideRight
          }
        }
      }
    }
    Text {
      visible: root.waiting.length > root.waitingMax
      width: parent.width
      horizontalAlignment: Text.AlignHCenter
      text: "+" + (root.waiting.length - root.waitingMax) + " more waiting"
      color: root.dim
      font.family: Type.sans
      font.pixelSize: 11
    }
  }

  // ---- split: the second activity's bubble
  Rectangle {
    id: bubble
    readonly property bool shown: root.mode === "split" || (root.mode === "voice" && root.second !== null)
    anchors.top: parent.top
    x: pill.x + pill.width + 6
    width: shown ? root.compactHeight : 0
    height: root.compactHeight
    radius: height / 2
    color: root.fill
    opacity: shown ? 1 : 0
    visible: opacity > 0.01
    Behavior on width {
      enabled: !root.reduceMotion
      SpringAnimation {
        spring: 4
        damping: 0.32
        epsilon: 0.25
      }
    }
    Behavior on opacity {
      enabled: !root.reduceMotion
      NumberAnimation {
        duration: 140
      }
    }
    Ring {
      anchors.fill: parent
      anchors.margins: 4
      fraction: root.fractionOf(root.second)
    }
    Icon {
      anchors.centerIn: parent
      name: root.iconName(root.second)
      size: root.fractionOf(root.second) >= 0 ? 10 : 14
      color: root.ink
    }
    Text {
      anchors.right: parent.right
      anchors.bottom: parent.bottom
      visible: root.more > 0
      text: "+" + root.more
      color: root.dim
      font.family: Type.sans
      font.pixelSize: 8
    }
    MouseArea {
      anchors.fill: parent
      onClicked: root.expandedByUser = true
    }
    HoverHandler {
      onHoveredChanged: root.hoverChanged(hovered)
    }
  }

  // A thin ring for time left (or progress); nothing when -1.
  component Ring: Canvas {
    property real fraction: -1
    property real thickness: 2
    visible: fraction >= 0
    onFractionChanged: requestPaint()
    onVisibleChanged: requestPaint()
    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      if (fraction < 0)
        return
      var r = Math.min(width, height) / 2 - thickness
      if (r <= 0)
        return
      ctx.lineWidth = thickness
      ctx.lineCap = "round"
      ctx.strokeStyle = Qt.rgba(1, 1, 1, 0.16)
      ctx.beginPath()
      ctx.arc(width / 2, height / 2, r, 0, Math.PI * 2)
      ctx.stroke()
      ctx.strokeStyle = "#f4f4f5"
      ctx.beginPath()
      ctx.arc(width / 2, height / 2, r, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * Math.max(0.02, fraction))
      ctx.stroke()
    }
  }
}
