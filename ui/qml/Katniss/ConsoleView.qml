pragma ComponentBehavior: Bound
import QtQuick

// Her console (PLAN A21, D55; design: "Katniss — Console" in Claude Design, design system components/Console): the
// Island grown into a chat of turns with a tab per stream. Her thread of light is its top edge: a comet while a stream
// works, lit while she speaks. The tabs hang on the thread as beads; the lit bead is the visible tab, which holds the
// floor (a bare yes answers only it). Results are drawn from the data the daemon sends (`results` blocks), never retyped.
//
// Everything is the daemon's (D40): the `console` block `{shape, width, tabs[], visible, turns[], overview[], focus,
// pinned}` comes on her activity; every click and key is an island action the daemon turns into an op (`tab:N` →
// console_show, `send`/`cancel`/`choice:N` → assistant_answer, `say:<text>` and `suggest:<text>` → a typed turn,
// `row:N` → card_select, `focus:0|1` → console_state, `close` → console_close). Only the thread, a tab's mote and a
// breathing bead loop, as render-thread animators; at rest nothing moves.
Item {
  id: root
  property var block: ({})
  property var voice: ({})
  // The person's voice level while the talk key is held (the fresh card listens, A28.1).
  property real micLevel: 0
  property bool reduceMotion: Motion.reduceMotion
  // The most it may grow, the screen's 70 % (A21.7); the surface is sized for it.
  property int maxHeight: Tokens.px(672)
  // Docked to the side (A24, 1C): it fills its panel, the typing line at the bottom.
  property bool fill: false
  readonly property bool docked: !!(root.block && root.block.dock === "side")
  // Her console's own text size and contrast (A24; `console_size {text | contrast}`).
  readonly property real textScale: root.block && root.block.text ? Number(root.block.text) : 1
  readonly property bool highContrast: !!(root.block && root.block.contrast === "high")
  readonly property color secondaryInk: root.highContrast ? Tokens.islandInk : Tokens.islandDim
  function sized(px) {
    return Math.round(px * root.textScale)
  }
  // What was sent from the typing line (↑ on an empty line brings the last back).
  property var sent: []
  // The size, contrast and keys panel.
  property bool prefsOpen: false
  // The typing line takes the keyboard (the window has just been given it: Island's focus prime).
  function takeFocus() {
    if (root.shape === "console")
      input.forceActiveFocus()
  }
  // For the keyboard trace (Island): whether the typing line holds the keyboard.
  readonly property bool typing: input.activeFocus
  // Esc from anywhere in the console (the typing line handles it first): its text settings, then fold it (2026-11-30:
  // Esc did nothing once the keyboard was on anything but the typing line).
  Keys.onEscapePressed: {
    if (root.prefsOpen)
      root.prefsOpen = false
    else
      root.action("close")
  }
  // Folded and opened again, it opens as it was left, without its settings panel over it.
  onVisibleChanged: if (!root.visible)
    root.prefsOpen = false
  // Moved by its grip (A24, 1B): how far the pointer went since the last report; ended when let go.
  signal moveBy(real dx, real dy)
  signal moveEnd
  // See-through now (A24, 1A), by its button.
  signal seeThrough
  signal action(string id)

  // A clicked tab shows as chosen at once; the daemon's answer confirms it (a click felt laggy waiting for it).
  property int pendingTab: -1
  onBlockChanged: {
    if (root.pendingTab >= 0 && root.block && root.block.visible === root.pendingTab)
      root.pendingTab = -1
    root.sync()
  }
  Component.onCompleted: root.sync()

  // The console is sent again several times a second while she speaks. What didn't change keeps the very same object,
  // so nothing in the view is built again (A23: a fresh array every time rebuilt every tab and turn, and her text
  // started over, "the console flickers every second").
  // How many turn rows and cards were built (the harness checks a live update builds none).
  property int rowsBuilt: 0
  property int cardsBuilt: 0
  property var stableTabs: []
  property var stableOverview: []
  property var turnKeys: []
  property var turnBy: ({})
  function same(a, b) {
    return JSON.stringify(a) === JSON.stringify(b)
  }
  function sync() {
    const b = root.block || {}
    const tabs = b.tabs || []
    if (!root.same(tabs, root.stableTabs))
      root.stableTabs = tabs
    const ov = b.overview || []
    if (!root.same(ov, root.stableOverview))
      root.stableOverview = ov
    const turns = b.turns || []
    // A turn's own key stays while it moves into its topic (A28: its card keeps its place in the deck).
    const keys = turns.map(t => t.key ? String(t.key) : String(b.visible) + ":" + String(t.turn))
    // A new request, or another tab: the deck comes back to the newest card (A28.2).
    if (keys.length > root.turnKeys.length || String(b.visible) !== root.deckTab) {
      root.deck = -1
      root.deckTab = String(b.visible)
    }
    const next = {}
    let changed = false
    for (let i = 0; i < turns.length; i++) {
      const old = root.turnBy[keys[i]]
      if (old && root.same(old, turns[i]))
        next[keys[i]] = old
      else {
        next[keys[i]] = turns[i]
        changed = true
      }
    }
    if (changed || Object.keys(root.turnBy).length !== keys.length)
      root.turnBy = next
    if (keys.join("|") !== root.turnKeys.join("|"))
      root.turnKeys = keys
  }
  // ---- the deck (A28.2; canvas "Katniss console: deck and minimized", 2A-2D) ----
  // One request and its answer fill the console; earlier ones wait behind it, newer ones in front. `deck` is the card in
  // front (-1: the newest). Moving through it is moving inside a view (docs/VOICE.md §4): the view's own.
  property int deck: -1
  property string deckTab: ""
  readonly property int deckCount: root.turnKeys.length
  // For the harness: the deck's wheel takes a touchpad's scroll too.
  readonly property bool wheelTakesTouchpad: (deckWheel.acceptedDevices & PointerDevice.TouchPad) !== 0
  readonly property int front: root.deck < 0 || root.deck >= root.deckCount ? root.deckCount - 1 : root.deck
  function flip(to) {
    const n = Math.max(0, Math.min(root.deckCount - 1, to))
    if (n === root.front || root.deckCount === 0)
      return
    if (root.reduceMotion) {
      root.deck = n === root.deckCount - 1 ? -1 : n
      return
    }
    flipAnim.stop()
    flipAnim.dir = n < root.front ? -1 : 1
    flipAnim.target = n === root.deckCount - 1 ? -1 : n
    flipAnim.start()
  }
  // One notch or one swipe flips one card: a gesture flips once, then waits for the wheel to rest (a swipe never
  // skips), and a card taller than the console scrolls inside first, flipping only from its edge.
  property real wheelSum: 0
  property bool wheelSpent: false
  Timer {
    id: wheelRest
    interval: 220 // ds-allow: a gesture's end, not a motion duration
    onTriggered: {
      root.wheelSum = 0
      root.wheelSpent = false
    }
  }
  function wheel(dy) {
    wheelRest.restart()
    const atTop = scroller.contentY <= 1
    const atEnd = scroller.contentY >= scroller.contentHeight - scroller.height - 1
    // Inside a tall card: scroll it until its edge.
    if (dy > 0 && !atTop) {
      scroller.contentY = Math.max(0, scroller.contentY - dy)
      root.wheelSpent = true
      return
    }
    if (dy < 0 && !atEnd) {
      scroller.contentY = Math.min(scroller.contentHeight - scroller.height, scroller.contentY - dy)
      root.wheelSpent = true
      return
    }
    if (root.wheelSpent)
      return
    root.wheelSum += dy
    if (Math.abs(root.wheelSum) >= 60) {
      root.wheelSpent = true
      root.flip(root.front + (root.wheelSum > 0 ? -1 : 1))
    }
  }

  // Cards already shown: redrawn without their arrival (a tab switch or a filter must not replay it).
  property var seen: ({})
  function firstTime(key) {
    if (root.seen[key])
      return false
    root.seen[key] = true
    return true
  }
  // As many tabs as fit beside the close button; the visible one always among them, the rest counted.
  // As many as fit in the strip left of its buttons and the deck's counter (live, 2026-12-01: a tab was cut mid-word
  // under the counter).
  // A tab is at most 184 (its title 118, glyph, × and padding); + and +N keep 64.
  readonly property int maxTabs: Math.max(1, Math.floor((tabRow.width - Tokens.px(64)) / Tokens.px(184)))
  readonly property var shownTabs: {
    const all = root.tabs
    if (all.length <= root.maxTabs)
      return all
    let vis = 0
    for (let i = 0; i < all.length; i++)
      if (all[i].visible)
        vis = i
    const start = Math.max(0, Math.min(vis - Math.floor(root.maxTabs / 2), all.length - root.maxTabs))
    return all.slice(start, start + root.maxTabs)
  }

  readonly property string shape: root.block && root.block.shape ? String(root.block.shape) : "card"
  readonly property var tabs: root.stableTabs
  readonly property var overview: root.stableOverview
  readonly property bool working: {
    for (let i = 0; i < root.tabs.length; i++)
      if (root.tabs[i].visible && root.tabs[i].glyph === "thinking")
        return true
    return false
  }
  readonly property bool speaking: !!(root.voice && root.voice.spoken) && String(root.voice.state) !== "listening"
  readonly property int targetWidth: Tokens.px(root.block && root.block.width ? root.block.width : 720)
  readonly property int targetHeight: Math.min(root.maxHeight, Math.round(content.implicitHeight) + Tokens.px(4))
  readonly property bool animating: root.visible && !root.reduceMotion

  // Hands a card component what it draws (each declares `b`, some `buttons`; a Loader's item is untyped).
  function hand(item, key, value) {
    if (item && key in item)
      item[key] = value
  }

  // A block's text: the panel's `html` (already escaped, StyledText-ready), else her inline markup.
  function textOf(b) {
    if (!b)
      return ""
    if (b.html !== undefined)
      return String(b.html)
    if (b.blocks)
      return b.blocks.map(x => root.textOf(x)).join("<br>")
    return root.inline(b.text)
  }

  // Inline markup of the renderer's blocks (**strong**, `code`, [label](url)) as Qt's StyledText, in the Island's ink.
  function inline(t) {
    var s = String(t || "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
    s = s.replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>")
    s = s.replace(/`([^`]+)`/g, "<font face=\"" + Type.mono + "\">$1</font>")
    s = s.replace(/\[([^\]]+)\]\(([^)]+)\)/g, "<a href=\"$2\">$1</a>")
    return s
  }

  // ---- her words typed in (D57 (1), A23) ----
  // How far each turn's text has shown (`stream:turn` → {text, n}): a turn's row can be built again (a tab shown
  // again), and what was shown stays shown.
  property var revealed: ({})
  function keep(key, text, n) {
    if (Object.keys(root.revealed).length > 200)
      root.revealed = ({})
    root.revealed[key] = {"text": text, "n": n}
  }
  // The same words, when the text changed only in spaces and markup (her draft becoming her answer): how much of the
  // new text the first `n` characters of the old one cover.
  function carry(old, n, now) {
    const skip = c => c === " " || c === "\n" || c === "\t" || "*_`#>|".indexOf(c) >= 0
    let i = 0
    let j = 0
    while (i < n && j < now.length) {
      if (skip(old[i])) {
        i++
        continue
      }
      if (skip(now[j])) {
        j++
        continue
      }
      if (old[i].toLowerCase() !== now[j].toLowerCase())
        break
      i++
      j++
    }
    return j
  }
  // The end of the word after `from` (with the spaces after it), at most `limit`.
  function wordEnd(text, from, limit) {
    let i = from
    while (i < limit && /\s/.test(text[i]))
      i++
    while (i < limit && !/\s/.test(text[i]))
      i++
    while (i < limit && /\s/.test(text[i]))
      i++
    return Math.max(i, Math.min(from + 1, limit))
  }

  // ---- her thread: the console's top edge ----
  Rectangle {
    id: thread
    x: Tokens.px(22)
    // A little below the rounded top, so the tabs' beads hang on it.
    y: Tokens.px(5)
    width: parent.width - Tokens.px(44)
    height: 2
    color: root.speaking ? Tokens.islandGlow : Tokens.islandTrack
    opacity: root.speaking ? 0.9 : 1
    clip: true
    Rectangle {
      id: comet
      visible: root.working && root.animating
      width: parent.width * 0.38
      height: parent.height
      gradient: Gradient {
        orientation: Gradient.Horizontal
        GradientStop {
          position: 0
          color: Tokens.islandGlowSoft
        }
        GradientStop {
          position: 0.5
          color: Tokens.islandGlowText
        }
        GradientStop {
          position: 1
          color: Tokens.islandGlowSoft
        }
      }
      XAnimator on x {
        from: -comet.width
        to: thread.width
        duration: Motion.loopEdgeSweep
        loops: Animation.Infinite
        running: comet.visible
      }
    }
  }

  // Its grip (A24, 1B): drag it anywhere; dropped near the bar's centre, or the dock button, docks it again.
  Item {
    id: grip
    z: 3
    visible: !root.fill
    anchors.horizontalCenter: parent.horizontalCenter
    y: 0
    width: Tokens.px(72)
    height: Tokens.px(16)
    Rectangle {
      anchors.centerIn: parent
      width: Tokens.px(36)
      height: Tokens.px(4)
      radius: height / 2
      color: gripDrag.active || gripHover.hovered ? Tokens.islandInk : Tokens.islandDim
      opacity: gripDrag.active || gripHover.hovered ? 1 : 0.6
    }
    HoverHandler {
      id: gripHover
      cursorShape: Qt.SizeAllCursor
    }
    DragHandler {
      id: gripDrag
      target: null
      property point last: Qt.point(0, 0)
      onActiveChanged: {
        if (gripDrag.active)
          gripDrag.last = gripDrag.centroid.scenePressPosition
        else
          root.moveEnd()
      }
      // Its surface stays still while it moves inside it: each report is how far the pointer went since the last.
      onCentroidChanged: if (gripDrag.active) {
        const p = gripDrag.centroid.scenePosition
        root.moveBy(p.x - gripDrag.last.x, p.y - gripDrag.last.y)
        gripDrag.last = p
      }
    }
    Accessible.role: Accessible.Grip
    Accessible.name: "Move the console"
  }

  // The wheel goes to the deck (A28.2): a tall card scrolls, then one notch or swipe flips one card.
  WheelHandler {
    id: deckWheel
    target: null
    // A touchpad too (live, 2026-12-01: "I can't use scroll, i am using touchpad"): a WheelHandler takes only a mouse's
    // wheel unless told (acceptedDevices is Mouse by default, checked on Quickshell 0.3.2 / Qt 6.12).
    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
    enabled: root.shape !== "overview" && !root.prefsOpen
    onWheel: event => root.wheel(event.pixelDelta.y !== 0 ? event.pixelDelta.y : event.angleDelta.y / 2)
  }

  // Where the card in front is in the deck (A28.2): a dot each (the front one long, in her light) and "N of M".
  Row {
    id: deckCounter
    z: 2
    visible: root.deckCount > 1 && root.shape !== "overview"
    anchors.right: miniButton.left
    anchors.rightMargin: Tokens.px(8)
    y: Tokens.px(12)
    height: Tokens.px(28)
    spacing: Tokens.px(6)
    Row {
      anchors.verticalCenter: parent.verticalCenter
      spacing: Tokens.px(3)
      Repeater {
        model: Math.min(root.deckCount, 9)
        delegate: Rectangle {
          required property int index
          readonly property bool on: index === Math.min(root.front, 8)
          width: on ? Tokens.px(12) : Tokens.px(5)
          height: Tokens.px(5)
          radius: height / 2
          color: on ? Tokens.islandGlow : Tokens.islandTrackHover
          Behavior on width {
            NumberAnimation {
              duration: Motion.base
            }
          }
        }
      }
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: (root.front + 1) + " of " + root.deckCount
      color: root.secondaryInk
      font.family: Type.mono
      font.pixelSize: Type.caption.size
    }
    Accessible.role: Accessible.StaticText
    Accessible.name: "Card " + (root.front + 1) + " of " + root.deckCount
  }

  // Minimized (A28.3, 3B): her console stays her pill until pointed at. Lit while it is on.
  Rectangle {
    id: miniButton
    z: 2
    visible: !root.fill
    readonly property bool on: !!(root.block && root.block.mini)
    anchors.right: seeButton.left
    anchors.rightMargin: Tokens.px(4)
    y: Tokens.px(12)
    width: Tokens.px(28)
    height: width
    radius: width / 2
    color: miniButton.on ? Tokens.islandGlowSoft : (miniMouse.containsMouse ? Tokens.islandTrackHover : "transparent") // ds-allow: no fill at rest
    Icon {
      anchors.centerIn: parent
      name: "minimize-2"
      size: Tokens.px(14)
      color: miniButton.on ? Tokens.islandGlowText : root.secondaryInk
    }
    MouseArea {
      id: miniMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.action(miniButton.on ? "mini:0" : "mini:1")
    }
    Accessible.role: Accessible.Button
    Accessible.name: miniButton.on ? "Stop keeping the console minimized" : "Keep the console minimized"
  }

  // See through it now (A24, 1A): it fades and lets clicks through until the pointer leaves it.
  Rectangle {
    id: seeButton
    z: 2
    visible: !root.fill
    anchors.right: prefsButton.left
    anchors.rightMargin: Tokens.px(4)
    y: Tokens.px(12)
    width: Tokens.px(28)
    height: width
    radius: width / 2
    color: seeMouse.containsMouse ? Tokens.islandTrackHover : "transparent" // ds-allow: no fill at rest
    Icon {
      anchors.centerIn: parent
      name: "eye"
      size: Tokens.px(14)
      color: root.secondaryInk
    }
    MouseArea {
      id: seeMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.seeThrough()
    }
    Accessible.role: Accessible.Button
    Accessible.name: "See through the console"
  }

  // Text size, contrast and the keys (A24).
  Rectangle {
    id: prefsButton
    z: 2
    anchors.right: dockButton.left
    anchors.rightMargin: Tokens.px(4)
    y: Tokens.px(12)
    width: Tokens.px(28)
    height: width
    radius: width / 2
    color: prefsMouse.containsMouse || root.prefsOpen ? Tokens.islandTrackHover : "transparent" // ds-allow: no fill at rest
    Text {
      anchors.centerIn: parent
      text: "Aa"
      color: root.secondaryInk
      font.family: Type.sans
      font.pixelSize: Type.caption.size
      font.weight: Font.DemiBold
    }
    MouseArea {
      id: prefsMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.prefsOpen = !root.prefsOpen
    }
    Accessible.role: Accessible.Button
    Accessible.name: "Text size, contrast and keys"
  }

  // Dock it to the side (windows make room) or back under the bar (A24).
  Rectangle {
    id: dockButton
    z: 2
    anchors.right: closeButton.left
    anchors.rightMargin: Tokens.px(4)
    y: Tokens.px(12)
    width: Tokens.px(28)
    height: width
    radius: width / 2
    color: dockMouse.containsMouse ? Tokens.islandTrackHover : "transparent" // ds-allow: no fill at rest
    Icon {
      anchors.centerIn: parent
      name: root.docked ? "panel-top" : "panel-right"
      size: Tokens.px(14)
      color: Tokens.islandDim
    }
    MouseArea {
      id: dockMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.action(root.docked ? "dock:bar" : "dock:side")
    }
    Accessible.role: Accessible.Button
    Accessible.name: root.docked ? "Dock under the bar" : "Dock to the side"
  }

  // Close: it folds and remembers where it was ("bring it back", the talk key or a click opens it there again).
  Rectangle {
    id: closeButton
    z: 2
    anchors.right: parent.right
    anchors.rightMargin: Tokens.px(12)
    y: Tokens.px(12)
    width: Tokens.px(28)
    height: width
    radius: width / 2
    color: closeMouse.containsMouse ? Tokens.islandTrackHover : "transparent" // ds-allow: no fill at rest
    Icon {
      anchors.centerIn: parent
      name: "x"
      size: Tokens.px(14)
      color: Tokens.islandDim
    }
    MouseArea {
      id: closeMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: root.action("close")
    }
  }

  Column {
    id: content
    width: parent.width
    spacing: 0

    // ---- tabs on the thread ----
    Row {
      id: tabRow
      // The person's tabs (A23): always there while typing, with a new-tab button.
      // Always there, so the buttons on the right never sit on the conversation (A24).
      visible: true
      height: Tokens.px(44)
      width: root.width - Tokens.px(204) - (deckCounter.visible ? deckCounter.width + Tokens.px(8) : 0)
      clip: true
      x: Tokens.px(16)
      topPadding: Tokens.px(14)
      spacing: Tokens.px(4)
      Repeater {
        model: root.shownTabs
        delegate: Item {
          id: tab
          required property var modelData
          readonly property bool on: root.shape !== "overview"
                                     && (root.pendingTab >= 0 ? root.pendingTab === tab.modelData.stream : !!tab.modelData.visible)
          readonly property string glyph: String(tab.modelData.glyph || "")
          readonly property bool closable: tab.on || tabMouse.containsMouse || closeTabMouse.containsMouse
          // Room for its × always, so a tab doesn't widen under the pointer and push the others along.
          width: tabBody.implicitWidth + Tokens.px(24) + Tokens.px(18)
          height: Tokens.px(30)
          Rectangle {
            anchors.fill: parent
            radius: height / 2
            color: tab.on ? Tokens.islandTrackHover : (tabMouse.containsMouse ? Tokens.islandTrack : "transparent") // ds-allow: no fill
          }
          // Its bead on the thread above: a bar of her light when it is the visible tab (the floor).
          Rectangle {
            id: bead
            anchors.horizontalCenter: parent.horizontalCenter
            // Centred on the thread (thread at 5, the tab's top at 14).
            y: -Tokens.px(11)
            width: tab.on ? Tokens.px(22) : Tokens.px(6)
            height: Tokens.px(4)
            radius: height / 2
            color: tab.on || tab.modelData.fresh ? Tokens.islandGlow : Tokens.islandDim
            opacity: tab.on || tab.modelData.fresh ? 1 : 0.6
            SequentialAnimation on opacity {
              running: !!tab.modelData.fresh && root.animating
              loops: Animation.Infinite
              NumberAnimation {
                to: 0.35
                duration: Motion.loopThinking / 2
                easing.type: Easing.InOutSine
              }
              NumberAnimation {
                to: 1
                duration: Motion.loopThinking / 2
                easing.type: Easing.InOutSine
              }
            }
            Behavior on width {
              enabled: !root.reduceMotion
              NumberAnimation {
                duration: Motion.voiceStepMs
                easing.type: Easing.OutCubic
              }
            }
          }
          Row {
            id: tabBody
            x: Tokens.px(12)
            anchors.verticalCenter: parent.verticalCenter
            spacing: Tokens.px(7)
            Item {
              visible: tab.glyph === "thinking"
              width: Tokens.px(13)
              height: width
              anchors.verticalCenter: parent.verticalCenter
              Rectangle {
                anchors.fill: parent
                anchors.margins: Tokens.px(2)
                radius: width / 2
                color: "transparent" // ds-allow: a ring
                border.width: 1.5
                border.color: Tokens.islandTrackHover
              }
              Item {
                anchors.fill: parent
                RotationAnimator on rotation {
                  from: 0
                  to: 360
                  duration: Motion.loopThinking
                  loops: Animation.Infinite
                  running: tab.glyph === "thinking" && root.animating
                }
                Rectangle {
                  x: (parent.width - width) / 2
                  width: Tokens.px(4)
                  height: width
                  radius: width / 2
                  color: Tokens.islandGlow
                }
              }
            }
            Rectangle {
              visible: tab.glyph === "needs"
              anchors.verticalCenter: parent.verticalCenter
              width: Tokens.px(7)
              height: width
              radius: width / 2
              color: Tokens.islandGlow
            }
            Icon {
              visible: ["done", "watch", "failed"].indexOf(tab.glyph) >= 0
              anchors.verticalCenter: parent.verticalCenter
              name: tab.glyph === "done" ? "check" : (tab.glyph === "watch" ? "eye" : "triangle-alert")
              size: Tokens.px(13)
              color: tab.glyph === "done" ? Tokens.islandSuccess : (tab.glyph === "failed" ? Tokens.islandWarning : Tokens.islandDim)
            }
            Text {
              anchors.verticalCenter: parent.verticalCenter
              width: Math.min(implicitWidth, Tokens.px(118))
              elide: Text.ElideRight
              text: tab.modelData.title || ""
              color: tab.on ? Tokens.islandInk : (tab.modelData.fresh ? Tokens.islandGlowText : Tokens.islandDim)
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: Type.caption.size
              font.weight: Font.Medium
            }
            Rectangle {
              visible: !!tab.modelData.fresh
              anchors.verticalCenter: parent.verticalCenter
              width: freshText.implicitWidth + Tokens.px(10)
              height: Tokens.px(16)
              radius: height / 2
              color: Tokens.islandGlow
              Text {
                id: freshText
                anchors.centerIn: parent
                text: "1 new"
                color: Tokens.islandFill
                font.family: Type.sans
                font.pixelSize: Type.caption.size - 2
                font.weight: Font.DemiBold
              }
            }
          }
          MouseArea {
            id: tabMouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: {
              root.pendingTab = tab.modelData.stream
              root.action("tab:" + tab.modelData.stream)
            }
          }
          // Close it (A23): the person's tabs go only when they close them.
          Rectangle {
            visible: tab.closable
            z: 1
            anchors.right: parent.right
            anchors.rightMargin: Tokens.px(6)
            anchors.verticalCenter: parent.verticalCenter
            width: Tokens.px(18)
            height: width
            radius: width / 2
            color: closeTabMouse.containsMouse ? Tokens.islandTrackHover : "transparent" // ds-allow: no fill at rest
            Icon {
              anchors.centerIn: parent
              name: "x"
              size: Tokens.px(11)
              color: Tokens.islandDim
            }
            MouseArea {
              id: closeTabMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: root.action("closetab:" + tab.modelData.stream)
            }
          }
        }
      }
      // A new tab of the person's own (A23).
      Rectangle {
        visible: root.shape === "console"
        width: Tokens.px(30)
        height: width
        radius: width / 2
        color: newTabMouse.containsMouse ? Tokens.islandTrackHover : "transparent" // ds-allow: no fill at rest
        Icon {
          anchors.centerIn: parent
          name: "plus"
          size: Tokens.px(14)
          color: Tokens.islandDim
        }
        MouseArea {
          id: newTabMouse
          anchors.fill: parent
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onClicked: root.action("newtab")
        }
      }
      // The tabs that don't fit: a click (or "show me everything") opens the overview of all of them.
      Text {
        visible: root.tabs.length > root.shownTabs.length
        height: Tokens.px(30)
        leftPadding: Tokens.px(6)
        rightPadding: Tokens.px(6)
        verticalAlignment: Text.AlignVCenter
        text: "+" + (root.tabs.length - root.shownTabs.length)
        color: moreMouse.containsMouse ? Tokens.islandInk : Tokens.islandDim
        font.family: Type.sans
        font.pixelSize: Type.caption.size
        font.weight: Font.Medium
        MouseArea {
          id: moreMouse
          anchors.fill: parent
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onClicked: root.action("overview")
        }
      }
    }

    // ---- text size, contrast and the keys (A24) ----
    Rectangle {
      visible: root.prefsOpen
      x: Tokens.px(16)
      width: root.width - Tokens.px(32)
      height: visible ? prefsCol.implicitHeight + Tokens.px(24) : 0
      radius: Tokens.px(12)
      color: Tokens.islandTrack
      Column {
        id: prefsCol
        x: Tokens.px(14)
        y: Tokens.px(12)
        width: parent.width - Tokens.px(28)
        spacing: Tokens.px(10)
        Row {
          spacing: Tokens.px(8)
          Repeater {
            model: [{"id": "text:-1", "label": "A−", "name": "Smaller text"}, {"id": "text:1", "label": "A+", "name": "Larger text"},
                    {"id": root.highContrast ? "contrast:normal" : "contrast:high", "label": root.highContrast ? "Normal contrast" : "High contrast", "name": "Contrast"}]
            delegate: Rectangle {
              id: pb
              required property var modelData
              width: pbText.implicitWidth + Tokens.px(24)
              height: Tokens.px(30)
              radius: height / 2
              color: pbMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
              border.width: root.highContrast ? 1 : 0
              border.color: Tokens.islandInk
              Text {
                id: pbText
                anchors.centerIn: parent
                text: pb.modelData.label
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
                font.weight: Font.Medium
              }
              MouseArea {
                id: pbMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.action(pb.modelData.id)
              }
              Accessible.role: Accessible.Button
              Accessible.name: pb.modelData.name
            }
          }
          Text {
            anchors.verticalCenter: parent.verticalCenter
            text: Math.round(root.textScale * 100) + " %"
            color: root.secondaryInk
            font.family: Type.mono
            font.pixelSize: Type.caption.size
          }
        }
        Grid {
          columns: 2
          columnSpacing: Tokens.px(18)
          rowSpacing: Tokens.px(6)
          Repeater {
            model: [["Tap the Copilot key", "type"], ["Hold the Copilot key", "talk"], ["Ctrl Shift N", "new tab"], ["Ctrl Delete", "close tab"],
                    ["Ctrl Tab", "next tab"], ["↑", "your last message"], ["@", "mention a tab or an item"], ["/", "her commands, like /routine"], ["Esc", "fold"]]
            delegate: Row {
              id: key
              required property var modelData
              spacing: Tokens.px(8)
              Text {
                text: key.modelData[0]
                color: Tokens.islandGlowText
                font.family: Type.mono
                font.pixelSize: Type.caption.size
              }
              Text {
                text: key.modelData[1]
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
              }
            }
          }
        }
      }
    }

    // ---- the overview: every stream as one line ----
    Column {
      visible: root.shape === "overview"
      width: parent.width
      topPadding: Tokens.px(12)
      bottomPadding: Tokens.px(10)
      Repeater {
        model: root.overview
        delegate: Item {
          id: ov
          required property var modelData
          width: root.width
          height: Tokens.px(44)
          Rectangle {
            anchors.top: parent.top
            x: Tokens.px(16)
            width: parent.width - Tokens.px(32)
            height: 1
            color: Tokens.islandTrack
          }
          Row {
            anchors.verticalCenter: parent.verticalCenter
            x: Tokens.px(18)
            spacing: Tokens.px(12)
            Rectangle {
              anchors.verticalCenter: parent.verticalCenter
              width: Tokens.px(8)
              height: width
              radius: width / 2
              color: ov.modelData.state === "confirm" || ov.modelData.state === "asking" ? Tokens.islandGlow
                                                                                        : (ov.modelData.thinking ? Tokens.islandGlowSoft : Tokens.islandDim)
            }
            Text {
              anchors.verticalCenter: parent.verticalCenter
              width: root.width - Tokens.px(80)
              elide: Text.ElideRight
              text: (ov.modelData.subject ? ov.modelData.subject + ": " : "") + (ov.modelData.text || "")
              color: Tokens.islandInk
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: Type.body.size
            }
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.action("tab:" + ov.modelData.conversation)
          }
        }
      }
    }

    // The deck's edges (A28.2): earlier cards behind the one in front, two at most, as slivers narrowing away.
    Item {
      id: olderEdge
      readonly property int count: Math.max(0, Math.min(2, root.front))
      visible: root.shape !== "overview" && olderEdge.count > 0
      width: parent.width
      height: Tokens.px(10)
      Column {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        spacing: Tokens.px(2)
        Repeater {
          model: olderEdge.count
          delegate: Rectangle {
            required property int index
            anchors.horizontalCenter: parent.horizontalCenter
            width: olderEdge.width - Tokens.px(60 + (1 - index) * 40)
            height: Tokens.px(3)
            radius: height / 2
            color: Tokens.islandTrack
          }
        }
      }
    }

    // ---- the visible tab: its turn, its card ----
    Flickable {
      id: scroller
      visible: root.shape !== "overview"
      width: parent.width
      readonly property real edges: (olderEdge.visible ? olderEdge.height : 0) + (newerEdge.visible ? newerEdge.height : 0)
      height: root.fill ? Math.max(0, root.height - tabRow.height - inputBox.height - edges - Tokens.px(8))
                        : Math.min(turnCol.implicitHeight, root.maxHeight - tabRow.height - inputBox.height - edges - Tokens.px(8))
      contentHeight: turnCol.implicitHeight
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      // The wheel is the deck's (A28.2: it scrolls a tall card, then flips); dragging is off (a laptop's touchpad
      // scrolls by wheel events).
      interactive: false
      // The newest card's end stays in view while it is written, unless she was asked to scroll ("scroll up", "go to
      // the top": `console_scroll`, hands-free); an earlier card opens at its top.
      readonly property int pages: root.block && root.block.scroll ? root.block.scroll.pages : 0
      readonly property int asked: root.block && root.block.scroll ? root.block.scroll.n : 0
      function place() {
        if (root.front < root.deckCount - 1)
          contentY = 0
        else
          contentY = Math.max(0, contentHeight - height - pages * height * 0.8)
      }
      onContentHeightChanged: place()
      onAskedChanged: place()
      Connections {
        target: root
        function onFrontChanged() {
          scroller.place()
        }
      }
      Column {
        id: turnCol
        width: scroller.width
        topPadding: Tokens.px(16)
        bottomPadding: Tokens.px(16)
        spacing: Tokens.px(12)
        // The flip (A28.2, 2C): back in time the card in front sinks and dims, the one behind rises and takes the light;
        // forward, the reverse; the console's height follows. Reduce Motion: no flip, the card at once.
        transform: [
          Scale {
            id: deckScale
            origin.x: turnCol.width / 2
            origin.y: 0
          },
          Translate {
            id: deckShift
          }
        ]
        SequentialAnimation {
          id: flipAnim
          property int dir: -1
          property int target: -1
          ParallelAnimation {
            NumberAnimation {
              target: deckShift
              property: "y"
              to: flipAnim.dir < 0 ? Tokens.px(22) : -Tokens.px(14)
              duration: Motion.fast
              easing.type: Easing.InQuad
            }
            NumberAnimation {
              target: deckScale
              properties: "xScale,yScale"
              to: 0.95
              duration: Motion.fast
              easing.type: Easing.InQuad
            }
            NumberAnimation {
              target: turnCol
              property: "opacity"
              to: 0.2
              duration: Motion.fast
              easing.type: Easing.InQuad
            }
          }
          ScriptAction {
            script: {
              root.deck = flipAnim.target
              deckShift.y = flipAnim.dir < 0 ? -Tokens.px(12) : Tokens.px(18)
              deckScale.xScale = 0.96
              deckScale.yScale = 0.96
              turnCol.opacity = 0.5
            }
          }
          ParallelAnimation {
            NumberAnimation {
              target: deckShift
              property: "y"
              to: 0
              duration: Motion.fast
              easing.type: Easing.OutCubic
            }
            NumberAnimation {
              target: deckScale
              properties: "xScale,yScale"
              to: 1
              duration: Motion.fast
              easing.type: Easing.OutCubic
            }
            NumberAnimation {
              target: turnCol
              property: "opacity"
              to: 1
              duration: Motion.fast
              easing.type: Easing.OutCubic
            }
          }
        }
        Repeater {
          model: root.turnKeys
          delegate: Column {
            id: turn
            // Its key (`stream:turn`); what it shows is looked up, so the row stays while its content changes.
            required property var modelData
            readonly property var t: root.turnBy[turn.modelData] || ({})
            // Its cards, swapped only when they changed (each swap builds them again).
            property var blocks: []
            property var buttons: []
            property int blockCount: 0
            property string cardsJson: ""
            function refresh() {
              const j = JSON.stringify([turn.t.blocks || [], turn.t.buttons || []])
              if (j !== turn.cardsJson) {
                turn.cardsJson = j
                turn.buttons = turn.t.buttons || []
                turn.blocks = turn.t.blocks || []
                if (turn.blockCount !== turn.blocks.length)
                  turn.blockCount = turn.blocks.length
              }
            }
            onTChanged: turn.refresh()
            Component.onCompleted: {
              root.rowsBuilt++
              turn.refresh()
            }
            // An earlier turn of the conversation (A24). In the deck (A28.2) each is a card of its own, shown whole when
            // it is in front, and only then.
            readonly property bool past: !!turn.t.past
            property bool tablesOpen: true
            required property int index
            visible: turn.index === root.front
            x: Tokens.px(18)
            width: root.width - Tokens.px(36)
            spacing: Tokens.px(12)
            // A request on its way (A28.1, 1A): the talk key held (your voice's level in her light), then her ears on
            // it, on a fresh card in front.
            Row {
              visible: turn.t.state === "listening" || (!!turn.t.fresh && turn.t.state === "heard")
              spacing: Tokens.px(8)
              height: Tokens.px(28)
              Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                width: Tokens.px(8)
                height: width
                radius: width / 2
                color: Tokens.islandGlow
              }
              Text {
                anchors.verticalCenter: parent.verticalCenter
                text: turn.t.state === "listening" ? "Listening" : "Hearing you…"
                color: Tokens.islandGlowText
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: root.sized(Type.body.size)
                font.weight: Font.Medium
              }
              Row {
                anchors.verticalCenter: parent.verticalCenter
                visible: turn.t.state === "listening"
                height: Tokens.px(20)
                spacing: Tokens.px(2)
                Repeater {
                  model: [0.45, 0.8, 1, 0.65, 0.9, 0.55, 0.75]
                  delegate: Rectangle {
                    required property real modelData
                    y: (Tokens.px(20) - height) / 2
                    width: Tokens.px(3)
                    height: Tokens.px(4) + Math.min(1, root.micLevel) * Tokens.px(16) * modelData
                    radius: width / 2
                    color: Tokens.islandGlow
                  }
                }
              }
            }
            // What you said, after your cold white tick.
            Row {
              spacing: Tokens.px(8)
              visible: !!turn.t.heard
              Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                width: Tokens.px(14)
                height: 2
                radius: height / 2
                color: Tokens.islandYou
                opacity: 0.8
              }
              Text {
                width: turn.width - Tokens.px(22)
                text: turn.t.heard || ""
                color: root.secondaryInk
                wrapMode: Text.Wrap
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: Type.caption.size
              }
            }
            // Her lede, typed in a word at a time, each new word fading in (D57 (1), A23). When the turn speaks, only as
            // far as her voice has got (`reveal`); else as she writes it. Plain text in three pieces: what is in, the word
            // coming in (its own item, its opacity animated), and an invisible copy of both that places that word where
            // the text will wrap. No rich text is rebuilt per frame (2026-11-30: per-character colours every frame crashed
            // the shell's renderer).
            Item {
              id: lede
              readonly property string full: String(turn.t.lede || "")
              readonly property bool synced: turn.t.reveal !== undefined && turn.t.reveal !== null
              // Her words' timeline (A29): `[unix ms, UTF-16 units]` points, when more of her words are heard from the
              // audio already queued; between the daemon's posts the console follows them on its own clock.
              readonly property var plan: turn.t.reveal_plan || []
              property real clock: Date.now()
              onPlanChanged: lede.clock = Date.now()
              Timer {
                interval: 33 // ds-allow: a clock tick, not a motion duration
                repeat: true
                running: lede.synced && lede.plan.length > 0 && lede.clock < lede.plan[lede.plan.length - 1][0]
                onTriggered: lede.clock = Date.now()
              }
              readonly property int heardNow: {
                let n = Number(turn.t.reveal)
                for (let i = 0; i < lede.plan.length; i++)
                  if (lede.plan[i][0] <= lede.clock)
                    n = Math.max(n, lede.plan[i][1])
                return n
              }
              readonly property int target: lede.synced ? Math.max(0, Math.min(lede.full.length, lede.heardNow)) : lede.full.length
              readonly property bool live: ["working", "heard", "listening"].indexOf(String(turn.t.state)) >= 0
              // In (solid) up to `from`; the word from `from` to `to` is coming in.
              property int from: 0
              property int to: 0
              property string was: ""
              // Set once it has taken over what was shown (a change before that is its own creation, not new text).
              property bool ready: false
              width: turn.width
              height: Math.max(solid.implicitHeight, lede.to > lede.from ? coming.y + lede.lineH : 0)
              visible: lede.to > 0
              function start() {
                const was = root.revealed[turn.modelData]
                let n
                if (root.reduceMotion)
                  n = lede.target
                else if (was)
                  // What was shown stays shown (never taken back).
                  n = Math.min(lede.full.length, root.carry(was.text, was.n, lede.full))
                else
                  // A turn met for the first time while it is still being written or said types in; one opened later shows.
                  n = (lede.live || (lede.synced && lede.target < lede.full.length)) ? 0 : lede.target
                lede.from = n
                lede.to = n
                lede.was = lede.full
                root.keep(turn.modelData, lede.full, n)
                lede.ready = true
              }
              Component.onCompleted: lede.start()
              onFullChanged: {
                // A row going away (its tab switched off) sees no text for a moment: what it showed stays recorded.
                if (!lede.ready || !root.turnBy[turn.modelData])
                  return
                if (lede.was !== lede.full) {
                  const n = Math.min(lede.to, root.carry(lede.was, lede.to, lede.full))
                  lede.from = Math.min(lede.from, n)
                  lede.to = n
                  lede.was = lede.full
                }
                root.keep(turn.modelData, lede.full, lede.to)
              }
              onTargetChanged: if (root.reduceMotion) {
                lede.from = lede.target
                lede.to = lede.target
              }
              // Her pace (A29, the human, 2026-12-01: "the animation of text streaming is not fluid"): a word at a
              // time, at least 18 characters a second and quick enough that what her voice has already said is in within
              // about a quarter of a second (typed answers: 70 a second); the first word of a burst at once; each word's
              // fade finishes before the next begins (a fixed 45 ms step cut every fade short and typed in bursts between
              // posts). The check runs only while words wait; far behind, several words go in at a tick.
              property real lastAt: 0
              property int wait: 0
              readonly property int behind: lede.target - lede.to
              readonly property real rate: lede.synced ? Math.max(18, lede.behind / 0.25) : Math.max(70, lede.behind / 0.5) // ds-allow: typing pace, not a motion duration
              Timer {
                id: typing
                interval: 33 // ds-allow: a check tick, not a motion duration
                repeat: true
                triggeredOnStart: true
                running: !root.reduceMotion && lede.to < lede.target
                onTriggered: {
                  const now = Date.now()
                  if (now - lede.lastAt < lede.wait)
                    return
                  // As many characters as her pace gives a tick, at least a word.
                  let end = root.wordEnd(lede.full, lede.to, lede.target)
                  const budget = lede.rate * 0.033
                  while (end < lede.target && end - lede.to < budget)
                    end = root.wordEnd(lede.full, end, lede.target)
                  // How long these words take at her pace: the next waits that long, and their fade fits in it.
                  const gap = Math.max(16, Math.min(420, Math.round((end - lede.to) * 1000 / lede.rate))) // ds-allow: typing pace, not a motion duration
                  lede.lastAt = now
                  lede.wait = gap
                  lede.from = lede.to
                  lede.to = end
                  coming.opacity = 0
                  fadeIn.duration = Math.min(Motion.voiceStepMs, gap)
                  fadeIn.restart()
                  root.keep(turn.modelData, lede.full, lede.to)
                }
              }
              // Where the solid text's last line ends (its lines as laid out): the coming word starts there, or on the next
              // line when it doesn't fit (as the wrap will put it once it is in).
              property real lastX: 0
              property real lastY: 0
              // Every card in front is read at the lede's size (A28.2: an earlier card is no longer a dimmed line above).
              property real lineH: root.sized(Type.body.lineHeight + 6)
              Text {
                id: solid
                width: parent.width
                text: lede.full.slice(0, lede.from)
                textFormat: Text.PlainText
                color: Tokens.islandInk
                wrapMode: Text.Wrap
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: root.sized(Type.body.size + 5)
                font.weight: Font.Medium
                lineHeight: lede.lineH
                lineHeightMode: Text.FixedHeight
                onLineLaidOut: line => {
                  lede.lastX = line.implicitWidth
                  lede.lastY = line.y
                }
                onTextChanged: if (solid.text.length === 0) {
                  lede.lastX = 0
                  lede.lastY = 0
                }
              }
              TextMetrics {
                id: wordWidth
                font: solid.font
                text: lede.full.slice(lede.from, lede.to).trim()
              }
              TextMetrics {
                id: spaceWidth
                font: solid.font
                text: "x x"
              }
              TextMetrics {
                id: xWidth
                font: solid.font
                text: "xx"
              }
              Text {
                id: coming
                // After a space the word starts one space on; a word that doesn't fit goes to the next line.
                readonly property real gap: lede.from > 0 && /[ \t]/.test(lede.full[lede.from - 1]) ? spaceWidth.advanceWidth - xWidth.advanceWidth : 0
                readonly property bool wraps: lede.from > 0 && lede.lastX + coming.gap + wordWidth.advanceWidth > lede.width
                x: lede.from === 0 || coming.wraps ? 0 : lede.lastX + coming.gap
                y: lede.from === 0 ? 0 : (coming.wraps ? lede.lastY + lede.lineH : lede.lastY)
                text: lede.full.slice(lede.from, lede.to).trim()
                textFormat: Text.PlainText
                color: Tokens.islandInk
                font: solid.font
                lineHeight: lede.lineH
                lineHeightMode: Text.FixedHeight
                NumberAnimation {
                  id: fadeIn
                  target: coming
                  property: "opacity"
                  from: 0
                  to: 1
                  duration: Motion.voiceStepMs
                  easing.type: Easing.OutQuad
                  // All in: the word joins the text.
                  onFinished: if (lede.to >= lede.target)
                    lede.from = lede.to
                }
              }
            }
            // One step line: live while she works, then what she checked and how long it took.
            Row {
              visible: !!turn.t.step
              spacing: Tokens.px(8)
              Icon {
                anchors.verticalCenter: parent.verticalCenter
                visible: !!turn.t.step && !turn.t.step.live
                name: "check"
                size: Tokens.px(13)
                color: Tokens.islandSuccess
              }
              Text {
                text: turn.t.step ? turn.t.step.text : ""
                color: Tokens.islandDim
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: Type.caption.size
              }
            }
            Repeater {
              // One slot per card, kept while the count holds: a card's new data is handed to it in place, so a live
              // thread card updating never rebuilds the table beside it (A24).
              model: turn.blockCount
              delegate: Loader {
                id: block
                required property int index
                readonly property var cardData: turn.blocks[block.index] || ({})
                property string json: ""
                width: turn.width
                sourceComponent: block.cardData.type === "results" ? (turn.past && !turn.tablesOpen ? foldedResults : resultsCard)
                                                               : block.cardData.type === "suggestions" ? suggestionsRow
                                                                                                  : block.cardData.type === "preview" ? previewFrame
                                                                                                                                 : block.cardData.type === "thread" ? threadCard
                                                                                                                                 : block.cardData.type === "routine" ? routineCard
                                                                                                                                 : block.cardData.type === "routines" ? routinesCard : textBlock
                function give() {
                  const j = JSON.stringify([block.cardData, turn.buttons])
                  if (!block.item || j === block.json)
                    return
                  block.json = j
                  root.hand(block.item, "b", block.cardData)
                  root.hand(block.item, "buttons", turn.buttons)
                }
                onCardDataChanged: block.give()
                // Each card declares what it draws; the Loader hands it over.
                onLoaded: {
                  root.cardsBuilt++
                  block.json = ""
                  root.hand(block.item, "open", () => turn.tablesOpen = true)
                  block.give()
                }
              }
            }
            // What it did (A24): each thing she changed or sent, with Undo where it can be undone.
            Repeater {
              model: turn.t.receipts || []
              delegate: Rectangle {
                id: rcpt
                required property var modelData
                width: turn.width
                height: rcRow.implicitHeight + Tokens.px(16)
                radius: Tokens.px(10)
                color: Tokens.islandTrack
                border.width: rcpt.modelData.kind === "failed" || root.highContrast ? 1 : 0
                border.color: rcpt.modelData.kind === "failed" ? Tokens.islandWarning : Tokens.islandInk
                Row {
                  id: rcRow
                  x: Tokens.px(12)
                  y: Tokens.px(8)
                  width: parent.width - Tokens.px(24)
                  spacing: Tokens.px(10)
                  Icon {
                    anchors.verticalCenter: parent.verticalCenter
                    name: rcpt.modelData.kind === "failed" ? "triangle-alert" : (rcpt.modelData.kind === "dropped" ? "x" : "check")
                    size: Tokens.px(14)
                    color: rcpt.modelData.kind === "failed" ? Tokens.islandWarning : (rcpt.modelData.kind === "dropped" ? root.secondaryInk : Tokens.islandSuccess)
                  }
                  Column {
                    width: rcRow.width - Tokens.px(24) - (undoBtn.visible ? undoBtn.width + Tokens.px(10) : 0)
                    spacing: Tokens.px(2)
                    Text {
                      width: parent.width
                      text: String(rcpt.modelData.title || "")
                      elide: Text.ElideRight
                      color: Tokens.islandInk
                      font.family: Type.sans
                      font.pixelSize: root.sized(Type.caption.size + 1)
                    }
                    Text {
                      visible: !!rcpt.modelData.detail
                      width: parent.width
                      text: String(rcpt.modelData.detail || "")
                      elide: Text.ElideRight
                      color: root.secondaryInk
                      font.family: Type.sans
                      font.pixelSize: root.sized(Type.caption.size)
                    }
                  }
                  Rectangle {
                    id: undoBtn
                    visible: !!rcpt.modelData.undo && !turn.past
                    anchors.verticalCenter: parent.verticalCenter
                    width: undoText.implicitWidth + Tokens.px(22)
                    height: Tokens.px(26)
                    radius: height / 2
                    color: undoMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
                    Text {
                      id: undoText
                      anchors.centerIn: parent
                      text: "Undo"
                      color: Tokens.islandInk
                      font.family: Type.sans
                      font.pixelSize: Type.caption.size
                      font.weight: Font.Medium
                    }
                    MouseArea {
                      id: undoMouse
                      anchors.fill: parent
                      hoverEnabled: true
                      cursorShape: Qt.PointingHandCursor
                      onClicked: root.action("undo:" + root.block.visible)
                    }
                    Accessible.role: Accessible.Button
                    Accessible.name: "Undo " + String(rcpt.modelData.title || "")
                  }
                }
              }
            }
          }
        }
      }
    }

    // The deck's edges (A28.2): newer cards in front of the one in front, two at most, as slivers narrowing away.
    Item {
      id: newerEdge
      readonly property int count: Math.max(0, Math.min(2, root.deckCount - 1 - root.front))
      visible: root.shape !== "overview" && newerEdge.count > 0
      width: parent.width
      height: Tokens.px(10)
      Column {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        spacing: Tokens.px(2)
        Repeater {
          model: newerEdge.count
          delegate: Rectangle {
            required property int index
            anchors.horizontalCenter: parent.horizontalCenter
            width: newerEdge.width - Tokens.px(60 + index * 40)
            height: Tokens.px(3)
            radius: height / 2
            color: Tokens.islandTrack
          }
        }
      }
    }

    // ---- the typing line (A24): several lines, ↑ for the last message, @ to mention, text or voice ----
    Item {
      id: inputBox
      visible: root.shape === "console"
      width: parent.width
      height: visible ? field.height + hints.height + (mentions.visible ? mentions.height + Tokens.px(6) : 0)
                        + (chips.visible ? chips.height + Tokens.px(6) : 0) + Tokens.px(20) : 0
      readonly property var attached: root.block && root.block.attachments ? root.block.attachments : []
      // What @ offers: the tabs, and the items on the card in front.
      readonly property string at: {
        const m = /(?:^|\s)@([^\s@]*)$/.exec(input.text)
        return m ? m[1].toLowerCase() : "\u0000"
      }
      // What "/" offers (A26): her subcommands, from the daemon, while the line is one word starting with "/".
      readonly property string slash: {
        const m = /^\/(\S*)$/.exec(input.text)
        return m ? m[1].toLowerCase() : "\u0000"
      }
      readonly property var offers: {
        if (inputBox.slash !== "\u0000") {
          const subs = root.block && root.block.subcommands ? root.block.subcommands : []
          return subs.filter(s => String(s.name).slice(1).indexOf(inputBox.slash) === 0)
                     .map(s => ({"label": String(s.name), "kind": String(s.what), "slash": true}))
        }
        if (inputBox.at === "\u0000")
          return []
        const out = []
        for (const t of root.tabs)
          out.push({"label": String(t.title || ""), "kind": "Tab"})
        const turns = root.block && root.block.turns ? root.block.turns : []
        for (const tn of turns)
          for (const b of (tn.blocks || []))
            if (b.type === "results")
              for (const r of (b.rows || []).slice(0, 40)) {
                const cells = r.cells || []
                if (cells.length)
                  out.push({"label": String(cells[0]) + (cells.length > 1 ? " " + String(cells[1]) : ""), "kind": "Item"})
              }
        return out.filter(o => o.label.toLowerCase().indexOf(inputBox.at) >= 0).slice(0, 5)
      }
      function pick(label) {
        if (inputBox.slash !== "\u0000")
          input.text = label + " "
        else
          input.text = input.text.replace(/@([^\s@]*)$/, label + " ")
        input.cursorPosition = input.text.length
      }
      Column {
        id: mentions
        visible: inputBox.offers.length > 0
        x: Tokens.px(18)
        y: Tokens.px(4)
        width: parent.width - Tokens.px(36)
        spacing: Tokens.px(2)
        Repeater {
          model: inputBox.offers
          delegate: Rectangle {
            id: mo
            required property var modelData
            width: mentions.width
            height: Tokens.px(28)
            radius: Tokens.px(8)
            color: moMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
            Text {
              anchors.verticalCenter: parent.verticalCenter
              x: Tokens.px(10)
              width: parent.width - Tokens.px(20)
              text: mo.modelData.label + "  · " + mo.modelData.kind
              elide: Text.ElideRight
              color: Tokens.islandInk
              font.family: Type.sans
              font.pixelSize: Type.caption.size + 1
            }
            MouseArea {
              id: moMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: inputBox.pick(mo.modelData.label)
            }
          }
        }
      }
      // What goes with the next message (A24, D59): a att each, × takes it off.
      Flow {
        id: chips
        visible: inputBox.attached.length > 0
        x: Tokens.px(18)
        y: mentions.visible ? mentions.y + mentions.height + Tokens.px(6) : Tokens.px(4)
        width: parent.width - Tokens.px(36)
        spacing: Tokens.px(6)
        Repeater {
          model: inputBox.attached
          delegate: Rectangle {
            id: att
            required property var modelData
            required property int index
            width: attRow.implicitWidth + Tokens.px(16)
            height: Tokens.px(28)
            radius: height / 2
            color: Tokens.islandTrack
            border.width: root.highContrast ? 1 : 0
            border.color: Tokens.islandInk
            Row {
              id: attRow
              anchors.centerIn: parent
              spacing: Tokens.px(6)
              Icon {
                anchors.verticalCenter: parent.verticalCenter
                name: att.modelData.kind === "image" ? "image" : "paperclip"
                size: Tokens.px(12)
                color: root.secondaryInk
              }
              Text {
                anchors.verticalCenter: parent.verticalCenter
                text: String(att.modelData.name || "")
                width: Math.min(implicitWidth, Tokens.px(180))
                elide: Text.ElideMiddle
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
              }
              Text {
                anchors.verticalCenter: parent.verticalCenter
                text: "×"
                color: attX.containsMouse ? Tokens.islandInk : root.secondaryInk
                font.family: Type.sans
                font.pixelSize: Type.body.size
                MouseArea {
                  id: attX
                  anchors.fill: parent
                  anchors.margins: -Tokens.px(4)
                  hoverEnabled: true
                  cursorShape: Qt.PointingHandCursor
                  onClicked: root.action("detach:" + att.index)
                }
              }
            }
          }
        }
      }
      Rectangle {
        id: field
        x: Tokens.px(18)
        y: chips.visible ? chips.y + chips.height + Tokens.px(6) : (mentions.visible ? mentions.y + mentions.height + Tokens.px(6) : Tokens.px(4))
        width: parent.width - Tokens.px(36)
        height: Math.max(Tokens.px(40), Math.min(input.contentHeight, root.sized(Type.body.size) * 5) + Tokens.px(20))
        radius: Tokens.px(20)
        color: Tokens.islandTrack
        border.width: 1.5
        border.color: Tokens.islandGlow
        TextEdit {
          id: input
          x: Tokens.px(16)
          y: Tokens.px(10)
          width: parent.width - Tokens.px(32) - voiceSwitch.width - attachButton.width - Tokens.px(16)
          height: parent.height - Tokens.px(20)
          clip: true
          wrapMode: TextEdit.Wrap
          color: Tokens.islandInk
          selectionColor: Tokens.islandGlowSoft
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: root.sized(Type.body.size)
          focus: root.shape === "console"
          function send() {
            const t = input.text.trim()
            if (!t.length)
              return
            root.action("say:" + t.slice(0, 2000))
            root.sent = root.sent.concat([t]).slice(-20)
            input.text = ""
          }
          // Esc closes what is open over the console first (its text settings), then folds it.
          Keys.onEscapePressed: {
            if (root.prefsOpen)
              root.prefsOpen = false
            else
              root.action("close")
          }
          // ↵ sends, Shift ↵ a new line, ↑ on an empty line brings back the last message, Tab or ↵ takes the first
          // mention offered. The person's tabs from the keyboard (A23; View-pool keys, 02-keyboard): Ctrl Shift N a new
          // tab, Ctrl Delete (with nothing typed) closes the one in front, Ctrl Tab / Ctrl Shift Tab the next / previous;
          // the deck (A28.2): PgUp / PgDn an earlier / a newer card, Home / End (nothing typed) the first / the newest.
          Keys.onPressed: event => {
            const ctrl = (event.modifiers & Qt.ControlModifier) !== 0
            const shift = (event.modifiers & Qt.ShiftModifier) !== 0
            if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && !shift) {
              if (inputBox.offers.length)
                inputBox.pick(inputBox.offers[0].label)
              else
                input.send()
              event.accepted = true
            } else if (event.key === Qt.Key_Tab && !ctrl && inputBox.offers.length) {
              inputBox.pick(inputBox.offers[0].label)
              event.accepted = true
            } else if (event.key === Qt.Key_Up && input.text.length === 0 && root.sent.length) {
              input.text = root.sent[root.sent.length - 1]
              input.cursorPosition = input.text.length
              event.accepted = true
            } else if (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown) {
              // The deck (A28.2; View pool: PgUp / PgDn a page): an earlier or a newer card.
              root.flip(root.front + (event.key === Qt.Key_PageUp ? -1 : 1))
              event.accepted = true
            } else if ((event.key === Qt.Key_Home || event.key === Qt.Key_End) && input.text.length === 0 && root.deckCount > 1) {
              // Home / End with nothing typed: the first or the newest card.
              root.flip(event.key === Qt.Key_Home ? 0 : root.deckCount - 1)
              event.accepted = true
            } else if (ctrl && event.key === Qt.Key_V) {
              // An image or copied files on the clipboard are attached (A24); text still pastes here as usual.
              root.action("attach:clipboard")
            } else if (ctrl && shift && event.key === Qt.Key_N) {
              root.action("newtab")
              event.accepted = true
            } else if (ctrl && event.key === Qt.Key_Delete && input.text.length === 0 && root.block && root.block.visible) {
              root.action("closetab:" + root.block.visible)
              event.accepted = true
            } else if (ctrl && (event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) && root.tabs.length > 1) {
              const back = shift || event.key === Qt.Key_Backtab
              let i = root.tabs.findIndex(t => t.visible)
              i = (i + (back ? root.tabs.length - 1 : 1)) % root.tabs.length
              root.pendingTab = root.tabs[i].stream
              root.action("tab:" + root.tabs[i].stream)
              event.accepted = true
            }
          }
          Accessible.role: Accessible.EditableText
          Accessible.name: "Type to Katniss"
        }
        Text {
          visible: input.text.length === 0
          x: Tokens.px(16)
          y: Tokens.px(10)
          text: "Type to Katniss, or hold the Copilot key to talk"
          color: root.secondaryInk
          font.family: Type.sans
          font.pixelSize: root.sized(Type.body.size)
        }
        // Attach files (the file chooser) (A24, D59).
        Rectangle {
          id: attachButton
          anchors.right: voiceSwitch.left
          anchors.rightMargin: Tokens.px(6)
          anchors.verticalCenter: parent.verticalCenter
          width: Tokens.px(28)
          height: width
          radius: width / 2
          color: clipMouse.containsMouse ? Tokens.islandTrackHover : "transparent" // ds-allow: no fill at rest
          Icon {
            anchors.centerIn: parent
            name: "paperclip"
            size: Tokens.px(14)
            color: root.secondaryInk
          }
          MouseArea {
            id: clipMouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: root.action("attach:files")
          }
          Accessible.role: Accessible.Button
          Accessible.name: "Attach files"
        }
        // Text only, or answered aloud too (typed requests; D58 (5) by default text only).
        Row {
          id: voiceSwitch
          anchors.right: parent.right
          anchors.rightMargin: Tokens.px(8)
          anchors.verticalCenter: parent.verticalCenter
          readonly property bool aloud: !!(root.block && root.block.typed_voice)
          spacing: 0
          Repeater {
            model: [{"id": "typedvoice:0", "label": "Text", "on": !voiceSwitch.aloud}, {"id": "typedvoice:1", "label": "Voice", "on": voiceSwitch.aloud}]
            delegate: Rectangle {
              id: vs
              required property var modelData
              width: vsText.implicitWidth + Tokens.px(18)
              height: Tokens.px(26)
              radius: height / 2
              color: vs.modelData.on ? Tokens.islandInk : "transparent" // ds-allow: an unselected segment has no fill
              Text {
                id: vsText
                anchors.centerIn: parent
                text: vs.modelData.label
                color: vs.modelData.on ? Tokens.islandFill : root.secondaryInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
                font.weight: vs.modelData.on ? Font.DemiBold : Font.Normal
              }
              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: root.action(vs.modelData.id)
              }
              Accessible.role: Accessible.RadioButton
              Accessible.name: vs.modelData.label === "Text" ? "Answer typed requests as text only" : "Answer typed requests aloud too"
              Accessible.checked: vs.modelData.on
            }
          }
        }
      }
      Row {
        id: hints
        x: Tokens.px(26)
        y: field.y + field.height + Tokens.px(6)
        spacing: Tokens.px(14)
        Repeater {
          model: ["↵ send", "Shift ↵ new line", "↑ last message", "@ mention", "/ commands", "Ctrl V attach", "Esc fold"]
          delegate: Text {
            required property var modelData
            text: modelData
            color: root.secondaryInk
            font.family: Type.sans
            font.pixelSize: Type.caption.size - 1
          }
        }
      }
    }
  }

  // ---- blocks ----
  Component {
    id: textBlock
    Item {
      id: tb
      property var b: ({})
      implicitHeight: col.implicitHeight
      Column {
        id: col
        width: parent.width
        spacing: Tokens.px(6)
        Text {
          visible: tb.b.type === "heading"
          width: parent.width
          text: root.textOf(tb.b)
          textFormat: Text.StyledText
          color: Tokens.islandInk
          wrapMode: Text.Wrap
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.body.size + 2
          font.weight: Font.DemiBold
        }
        Text {
          visible: ["paragraph", "quote", "callout"].indexOf(tb.b.type) >= 0
          width: parent.width
          text: root.textOf(tb.b)
          textFormat: Text.StyledText
          color: tb.b.type === "paragraph" ? Tokens.islandInk : Tokens.islandDim
          linkColor: Tokens.islandGlowText
          wrapMode: Text.Wrap
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.body.size
          lineHeight: Type.body.lineHeight
          lineHeightMode: Text.FixedHeight
        }
        Repeater {
          model: tb.b.type === "list" ? (tb.b.items || []) : []
          delegate: Row {
            id: li
            required property var modelData
            required property int index
            spacing: Tokens.px(8)
            Text {
              text: tb.b.ordered ? (li.index + 1) + "." : "•"
              color: Tokens.islandDim
              font.family: Type.sans
              font.pixelSize: Type.body.size
            }
            Text {
              width: tb.width - Tokens.px(20)
              text: typeof li.modelData === "string" ? root.inline(li.modelData) : root.textOf(li.modelData)
              textFormat: Text.StyledText
              color: Tokens.islandInk
              wrapMode: Text.Wrap
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: Type.body.size
            }
          }
        }
        Repeater {
          model: tb.b.type === "table" ? [tb.b.header || []].concat(tb.b.rows || []) : []
          delegate: Row {
            id: tr
            required property var modelData
            required property int index
            spacing: Tokens.px(12)
            Repeater {
              model: tr.modelData
              delegate: Text {
                id: tc
                required property var modelData
                width: (tb.width - Tokens.px(12) * Math.max(0, tr.modelData.length - 1)) / Math.max(1, tr.modelData.length)
                elide: Text.ElideRight
                text: typeof tc.modelData === "string" ? tc.modelData : root.textOf(tc.modelData)
                textFormat: Text.StyledText
                color: tr.index === 0 ? Tokens.islandDim : Tokens.islandInk
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: Type.caption.size + 1
                font.weight: tr.index === 0 ? Font.Medium : Font.Normal
              }
            }
          }
        }
        Text {
          visible: tb.b.type === "code"
          width: parent.width
          text: tb.b.text || ""
          color: Tokens.islandInk
          wrapMode: Text.Wrap
          font.family: Type.mono
          font.pixelSize: Type.code.size
        }
      }
    }
  }

  Component {
    id: resultsCard
    Rectangle {
      id: rc
      property var b: ({})
      readonly property var cols: rc.b.columns || []
      implicitHeight: rcCol.implicitHeight
      radius: Tokens.px(14)
      color: Tokens.islandTrack
      clip: true
      opacity: 0
      // Its arrival plays once per card; redrawn (a tab switch, a filter, a row changed) it is simply there.
      property bool fresh: false
      property bool ready: false
      onBChanged: {
        if (rc.ready || !rc.b || !rc.b.type)
          return
        rc.fresh = root.firstTime((rc.b.title || "") + "|" + (rc.b.from || "") + "|" + (rc.b.total || 0))
        rc.ready = true
        if (rc.fresh && !root.reduceMotion)
          appear.start()
        else
          rc.opacity = 1
      }
      ParallelAnimation {
        id: appear
        NumberAnimation {
          target: rc
          property: "opacity"
          to: 1
          duration: root.reduceMotion ? 0 : Motion.voiceStepMs
        }
        NumberAnimation {
          target: rcCol
          property: "y"
          from: root.reduceMotion ? 0 : Tokens.px(6)
          to: 0
          duration: root.reduceMotion ? 0 : Motion.voiceStepMs
          easing.type: Easing.OutCubic
        }
      }
      // Her light sweeps across the card once as it arrives.
      Rectangle {
        id: sweep
        visible: !root.reduceMotion && rc.fresh
        width: parent.width * 0.4
        height: parent.height
        opacity: 0.5
        gradient: Gradient {
          orientation: Gradient.Horizontal
          GradientStop {
            position: 0
            color: "transparent" // ds-allow: a fade
          }
          GradientStop {
            position: 0.5
            color: Tokens.islandGlowSoft
          }
          GradientStop {
            position: 1
            color: "transparent" // ds-allow: a fade
          }
        }
        XAnimator on x {
          from: -sweep.width
          to: rc.width
          duration: Motion.voiceChoiceMs
          running: sweep.visible
          loops: 1
        }
      }
      Column {
        id: rcCol
        width: parent.width
        Item {
          width: parent.width
          height: Tokens.px(40)
          Text {
            anchors.verticalCenter: parent.verticalCenter
            x: Tokens.px(16)
            width: parent.width * 0.6
            elide: Text.ElideRight
            text: rc.b.title || ""
            color: Tokens.islandInk
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: Type.body.size + 1
            font.weight: Font.DemiBold
          }
          Text {
            anchors.verticalCenter: parent.verticalCenter
            anchors.right: parent.right
            anchors.rightMargin: Tokens.px(16)
            text: (rc.b.matched < rc.b.total ? rc.b.matched + " of " + rc.b.total : rc.b.total + "") + (rc.b.where ? " · filtered" : "") + (rc.b.sort ? " · by " + String(rc.b.sort).split(" ")[0] : "")
            color: Tokens.islandDim
            font.family: Type.sans
            font.pixelSize: Type.caption.size - 1
          }
        }
        Repeater {
          model: rc.ready ? (rc.b.rows || []) : []
          delegate: Item {
            id: row
            required property var modelData
            required property int index
            readonly property bool selected: rc.b.selected === row.index + 1
            readonly property bool live: !!rc.b.live && row.modelData.entity && rc.b.live.entity
                                         && row.modelData.entity.id === rc.b.live.entity.id
            width: rc.width
            height: Tokens.px(34)
            opacity: rc.fresh ? 0 : 1
            Component.onCompleted: if (rc.fresh)
              rowIn.start()
            SequentialAnimation {
              id: rowIn
              PauseAnimation {
                duration: root.reduceMotion ? 0 : Math.min(row.index, 8) * Motion.voiceChoiceStaggerMs / 3
              }
              NumberAnimation {
                target: row
                property: "opacity"
                to: 1
                duration: root.reduceMotion ? 0 : Motion.voiceStepMs
              }
            }
            Rectangle {
              anchors.fill: parent
              color: row.selected ? Tokens.islandGlowSoft : (rowMouse.containsMouse ? Tokens.islandTrack : "transparent") // ds-allow: no fill
            }
            Rectangle {
              x: Tokens.px(16)
              width: parent.width - Tokens.px(32)
              height: 1
              color: Tokens.islandTrack
            }
            Row {
              anchors.verticalCenter: parent.verticalCenter
              x: Tokens.px(16)
              spacing: Tokens.px(12)
              Repeater {
                model: row.modelData.cells || []
                delegate: Text {
                  id: cellText
                  required property var modelData
                  required property int index
                  readonly property string col: String(rc.cols[cellText.index] || "")
                  readonly property bool mono: cellText.col === "key" || cellText.col === "number" || cellText.col === "id"
                  // The key in mono, the text column widest, the rest share what is left.
                  readonly property real avail: rc.width - Tokens.px(32) - Tokens.px(12) * Math.max(0, rc.cols.length - 1)
                  readonly property real keyW: ["key", "number", "id"].indexOf(String(rc.cols[0] || "")) >= 0 ? Tokens.px(76) : 0
                  readonly property real textW: (cellText.avail - cellText.keyW) * (rc.cols.length > 2 ? 0.5 : 1)
                  width: cellText.mono ? Tokens.px(76) : (cellText.index === (cellText.keyW > 0 ? 1 : 0) ? cellText.textW : (cellText.avail - cellText.keyW - cellText.textW) / Math.max(1, rc.cols.length - (cellText.keyW > 0 ? 2 : 1)))
                  elide: Text.ElideRight
                  text: String(cellText.modelData)
                  color: row.live && cellText.col === rc.b.live.field ? Tokens.islandGlowText : (cellText.mono || cellText.index > 1 ? Tokens.islandDim : Tokens.islandInk)
                  font.family: cellText.mono ? Type.mono : Type.sans
                  font.features: Type.features
                  font.pixelSize: cellText.mono ? Type.code.size : Type.caption.size + 1
                }
              }
            }
            MouseArea {
              id: rowMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: root.action("row:" + (row.index + 1))
            }
          }
        }
        Text {
          visible: rc.b.matched > (rc.b.rows ? rc.b.rows.length : 0)
          x: Tokens.px(16)
          height: Tokens.px(32)
          verticalAlignment: Text.AlignVCenter
          text: "Showing " + (rc.b.rows ? rc.b.rows.length : 0) + " of " + rc.b.matched + " · say “show all”"
          color: Tokens.islandDim
          font.family: Type.sans
          font.pixelSize: Type.caption.size - 1
        }
      }
    }
  }

  Component {
    id: suggestionsRow
    Flow {
      property var b: ({})
      spacing: Tokens.px(6)
      Repeater {
        model: parent.b.items || []
        delegate: Rectangle {
          id: chip
          required property var modelData
          width: chipText.implicitWidth + Tokens.px(26)
          height: Tokens.px(30)
          radius: height / 2
          color: chipMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
          Text {
            id: chipText
            anchors.centerIn: parent
            text: String(chip.modelData)
            color: Tokens.islandInk
            font.family: Type.sans
            font.pixelSize: Type.caption.size
            font.weight: Font.Medium
          }
          MouseArea {
            id: chipMouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: root.action("suggest:" + String(chip.modelData))
          }
        }
      }
    }
  }

  Component {
    id: foldedResults
    // An earlier turn's table, folded to one line (A24): a click opens it in place.
    Rectangle {
      id: fr
      property var b: ({})
      property var buttons: []
      property var open: null
      implicitHeight: Tokens.px(30)
      implicitWidth: frText.implicitWidth + Tokens.px(28)
      width: implicitWidth
      radius: height / 2
      color: frMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
      Text {
        id: frText
        anchors.centerIn: parent
        text: (fr.b.title || "A table") + " · show table"
        color: Tokens.islandDim
        font.family: Type.sans
        font.pixelSize: Type.caption.size
        font.weight: Font.Medium
      }
      MouseArea {
        id: frMouse
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: if (fr.open)
          fr.open()
      }
    }
  }

  Component {
    id: threadCard
    // A coding thread she follows, live (A24): its state and time, its newest steps (newest last), its branch and PR,
    // its last words once done; Open in T3 and, while it runs, Stop it.
    Rectangle {
      id: tc
      property var b: ({})
      property var buttons: []
      readonly property bool running: tc.b.state === "running"
      readonly property bool needs: tc.b.state === "needs you"
      readonly property var steps: tc.b.steps || []
      implicitHeight: tcCol.implicitHeight + Tokens.px(28)
      radius: Tokens.px(14)
      color: Tokens.islandTrack
      border.width: tc.needs ? 1 : 0
      border.color: Tokens.islandGlow
      Column {
        id: tcCol
        x: Tokens.px(16)
        y: Tokens.px(14)
        width: parent.width - Tokens.px(32)
        spacing: Tokens.px(9)
        Item {
          width: parent.width
          height: tcTitle.implicitHeight
          Text {
            id: tcTitle
            width: parent.width - tcState.implicitWidth - Tokens.px(12)
            text: tc.b.title || "Coding thread"
            elide: Text.ElideRight
            color: Tokens.islandInk
            font.family: Type.sans
            font.pixelSize: Type.caption.size + 1
            font.weight: Font.DemiBold
          }
          Text {
            id: tcState
            anchors.right: parent.right
            text: (tc.b.minutes !== undefined && tc.b.minutes !== null ? tc.b.minutes + " min · " : "") + (tc.b.state || "")
            color: tc.needs ? Tokens.islandGlowText : (tc.b.state === "failed" ? Tokens.islandWarning : Tokens.islandDim)
            font.family: Type.mono
            font.pixelSize: Type.caption.size
          }
        }
        // While it runs, her light moves along a track.
        Rectangle {
          id: tcTrack
          visible: tc.running
          width: tcCol.width
          height: 3
          radius: height / 2
          color: Tokens.islandTrack
          clip: true
          Rectangle {
            width: tcTrack.width * 0.3
            height: tcTrack.height
            radius: height / 2
            color: Tokens.islandGlow
            XAnimator on x {
              from: -tcTrack.width * 0.3
              to: tcTrack.width
              duration: Motion.loopEdgeSweep
              loops: Animation.Infinite
              running: tc.running && root.animating
            }
          }
        }
        Repeater {
          model: tc.steps
          delegate: Row {
            id: st
            required property var modelData
            required property int index
            readonly property bool current: tc.running && st.index === tc.steps.length - 1
            spacing: Tokens.px(8)
            Item {
              width: Tokens.px(14)
              height: Tokens.px(18)
              Icon {
                anchors.centerIn: parent
                visible: !st.current
                name: "check"
                size: Tokens.px(12)
                color: Tokens.islandSuccess
              }
              Rectangle {
                anchors.centerIn: parent
                visible: st.current
                width: Tokens.px(7)
                height: width
                radius: width / 2
                color: Tokens.islandGlow
              }
            }
            Text {
              width: tcCol.width - Tokens.px(22)
              text: String(st.modelData)
              elide: Text.ElideRight
              color: st.current ? Tokens.islandInk : Tokens.islandDim
              font.family: Type.sans
              font.pixelSize: Type.caption.size + 1
            }
          }
        }
        Text {
          visible: !!tc.b.summary
          width: parent.width
          text: String(tc.b.summary || "")
          textFormat: Text.PlainText
          wrapMode: Text.Wrap
          maximumLineCount: 4
          elide: Text.ElideRight
          color: Tokens.islandInk
          font.family: Type.sans
          font.pixelSize: Type.body.size
        }
        Text {
          visible: !!tc.b.branch || (tc.b.prs || 0) > 0
          text: (tc.b.branch ? tc.b.branch : "") + ((tc.b.prs || 0) > 0 ? (tc.b.branch ? " · " : "") + tc.b.prs + " open PR" : "")
          color: Tokens.islandDim
          font.family: Type.mono
          font.pixelSize: Type.caption.size
        }
        Row {
          spacing: Tokens.px(6)
          Repeater {
            model: tc.running ? [{"id": "t3open", "label": "Open in T3"}, {"id": "t3stop", "label": "Stop it"}] : [{"id": "t3open", "label": "Open in T3"}]
            delegate: Rectangle {
              id: tbtn
              required property var modelData
              width: tbtnText.implicitWidth + Tokens.px(28)
              height: Tokens.px(30)
              radius: height / 2
              color: tbtnMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
              Text {
                id: tbtnText
                anchors.centerIn: parent
                text: tbtn.modelData.label
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
                font.weight: Font.Medium
              }
              MouseArea {
                id: tbtnMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.action(tbtn.modelData.id + ":" + tc.b.thread)
              }
            }
          }
        }
      }
    }
  }

  Component {
    id: routinesCard
    // Every routine in a line (A26, 2D: "what did my routines do?"): its name, today in a few words, what waits; the
    // requests used today; a button to open the manager. Static.
    Rectangle {
      id: rsc
      property var b: ({})
      property var buttons: []
      implicitHeight: rscCol.implicitHeight + Tokens.px(28)
      radius: Tokens.px(14)
      color: Tokens.islandTrack
      Accessible.role: Accessible.Grouping
      Accessible.name: "Your routines"
      Column {
        id: rscCol
        x: Tokens.px(16)
        y: Tokens.px(14)
        width: parent.width - Tokens.px(32)
        spacing: Tokens.px(8)
        Repeater {
          model: rsc.b.rows || []
          delegate: Item {
            id: rr
            required property var modelData
            width: rscCol.width
            height: rrName.implicitHeight
            Rectangle {
              id: rrDot
              anchors.verticalCenter: parent.verticalCenter
              width: Tokens.px(7)
              height: width
              radius: width / 2
              color: (rr.modelData.waiting || 0) > 0 ? Tokens.islandWarning : (rr.modelData.state === "live" ? Tokens.islandSuccess : Tokens.islandDim)
            }
            Text {
              id: rrName
              x: Tokens.px(15)
              width: Tokens.px(190)
              text: String(rr.modelData.name || "")
              elide: Text.ElideRight
              color: Tokens.islandInk
              font.family: Type.sans
              font.pixelSize: Type.caption.size + 1
              font.weight: Font.Medium
            }
            Text {
              x: Tokens.px(215)
              width: parent.width - x
              text: ((rr.modelData.waiting || 0) > 0 ? rr.modelData.waiting + " waiting · " : "") + String(rr.modelData.today || "")
              elide: Text.ElideRight
              color: (rr.modelData.waiting || 0) > 0 ? Tokens.islandWarning : Tokens.islandDim
              font.family: Type.sans
              font.pixelSize: Type.caption.size + 1
            }
          }
        }
        Text {
          text: "Today: " + (rsc.b.requests || 0) + " model requests"
          color: Tokens.islandDim
          font.family: Type.mono
          font.pixelSize: Type.caption.size
        }
        Row {
          spacing: Tokens.px(6)
          Repeater {
            model: rsc.b.buttons || []
            delegate: Rectangle {
              id: rsbtn
              required property var modelData
              width: rsbtnText.implicitWidth + Tokens.px(28)
              height: Tokens.px(30)
              radius: height / 2
              color: rsbtnMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
              Accessible.role: Accessible.Button
              Accessible.name: rsbtn.modelData.label
              Text {
                id: rsbtnText
                anchors.centerIn: parent
                text: rsbtn.modelData.label
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
                font.weight: Font.Medium
              }
              MouseArea {
                id: rsbtnMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.action("suggest:" + rsbtn.modelData.say)
              }
            }
          }
        }
      }
    }
  }

  Component {
    id: routineCard
    // A routine (A26, the canvas "Katniss routines" 1A–1D): its name and state, what it watches or when it runs, what it
    // does on its own, asks first and never, when it runs, tells and costs, its numbered rules, what waits for the
    // person and a failed check; the next step as buttons, each a request to her in words. Static: nothing animates.
    Rectangle {
      id: rc
      property var b: ({})
      property var buttons: []
      readonly property bool needs: (rc.b.problems || []).length > 0 || (rc.b.waiting || []).length > 0
      implicitHeight: rcCol.implicitHeight + Tokens.px(28)
      radius: Tokens.px(14)
      color: Tokens.islandTrack
      border.width: rc.needs ? 1 : 0
      border.color: Tokens.islandWarning
      Accessible.role: Accessible.Grouping
      Accessible.name: "Routine " + (rc.b.name || "")
      Column {
        id: rcCol
        x: Tokens.px(16)
        y: Tokens.px(14)
        width: parent.width - Tokens.px(32)
        spacing: Tokens.px(9)
        Item {
          width: parent.width
          height: rcTitle.implicitHeight
          Icon {
            id: rcIcon
            anchors.verticalCenter: parent.verticalCenter
            name: "refresh-cw"
            size: Tokens.px(13)
            color: Tokens.islandGlow
          }
          Text {
            id: rcTitle
            x: rcIcon.width + Tokens.px(8)
            width: parent.width - x - rcState.implicitWidth - Tokens.px(12)
            text: rc.b.name || "Routine"
            elide: Text.ElideRight
            color: Tokens.islandInk
            font.family: Type.sans
            font.pixelSize: Type.caption.size + 1
            font.weight: Font.DemiBold
          }
          Text {
            id: rcState
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            text: (rc.b.state || "") + (rc.b.version ? " · version " + rc.b.version : "")
            color: rc.b.state === "live" ? Tokens.islandSuccess : Tokens.islandDim
            font.family: Type.mono
            font.pixelSize: Type.caption.size
          }
        }
        Repeater {
          model: rc.b.rows || []
          delegate: Row {
            id: rrow
            required property var modelData
            spacing: Tokens.px(12)
            Text {
              width: Tokens.px(96)
              text: String(rrow.modelData[0] || "")
              color: Tokens.islandDim
              font.family: Type.sans
              font.pixelSize: Type.caption.size + 1
            }
            Text {
              width: rcCol.width - Tokens.px(108)
              text: String(rrow.modelData[1] || "")
              textFormat: Text.PlainText
              wrapMode: Text.Wrap
              color: Tokens.islandInk
              font.family: Type.sans
              font.pixelSize: Type.caption.size + 1
            }
          }
        }
        Text {
          visible: (rc.b.rules || []).length > 0
          text: "Rules"
          color: Tokens.islandDim
          font.family: Type.sans
          font.pixelSize: Type.caption.size
          font.weight: Font.DemiBold
        }
        Repeater {
          model: rc.b.rules || []
          delegate: Row {
            id: rule
            required property var modelData
            required property int index
            spacing: Tokens.px(8)
            Text {
              width: Tokens.px(18)
              text: String(rule.index + 1)
              color: Tokens.islandDim
              font.family: Type.mono
              font.pixelSize: Type.caption.size
            }
            Text {
              width: rcCol.width - Tokens.px(26)
              text: String(rule.modelData)
              textFormat: Text.PlainText
              wrapMode: Text.Wrap
              color: Tokens.islandInk
              font.family: Type.sans
              font.pixelSize: Type.caption.size + 1
            }
          }
        }
        // What waits for the person (2B, 2C): a question with what it found and would do, or a draft whole; its
        // buttons are words to her. A plain string (an older post) is one line.
        Repeater {
          model: rc.b.waiting || []
          delegate: Rectangle {
            id: wait
            required property var modelData
            readonly property var w: typeof wait.modelData === "string" ? {"title": wait.modelData} : wait.modelData
            width: rcCol.width
            implicitHeight: waitCol.implicitHeight + Tokens.px(20)
            radius: Tokens.px(10)
            color: "transparent"
            border.width: 1
            border.color: Tokens.islandWarning
            Column {
              id: waitCol
              x: Tokens.px(12)
              y: Tokens.px(10)
              width: parent.width - Tokens.px(24)
              spacing: Tokens.px(6)
              Text {
                width: parent.width
                text: (wait.w.kind === "draft" ? "Draft · " : (wait.w.kind === "question" ? "Asks · " : "")) + String(wait.w.title || "")
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size + 1
                font.weight: Font.Medium
              }
              Text {
                visible: !!wait.w.context
                width: parent.width
                text: String(wait.w.context || "")
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Tokens.islandDim
                font.family: Type.sans
                font.pixelSize: Type.caption.size + 1
              }
              Text {
                visible: !!wait.w.would
                width: parent.width
                text: "It would: " + String(wait.w.would || "")
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size + 1
              }
              Rectangle {
                visible: !!wait.w.text
                width: parent.width
                implicitHeight: draftText.implicitHeight + Tokens.px(16)
                radius: Tokens.px(8)
                color: Tokens.islandTrack
                Text {
                  id: draftText
                  x: Tokens.px(10)
                  y: Tokens.px(8)
                  width: parent.width - Tokens.px(20)
                  text: String(wait.w.text || "")
                  textFormat: Text.PlainText
                  wrapMode: Text.Wrap
                  maximumLineCount: 8
                  elide: Text.ElideRight
                  color: Tokens.islandInk
                  font.family: Type.sans
                  font.pixelSize: Type.caption.size + 1
                }
              }
              Flow {
                visible: (wait.w.buttons || []).length > 0
                width: parent.width
                spacing: Tokens.px(6)
                Repeater {
                  model: wait.w.buttons || []
                  delegate: Rectangle {
                    id: wbtn
                    required property var modelData
                    width: wbtnText.implicitWidth + Tokens.px(24)
                    height: Tokens.px(28)
                    radius: height / 2
                    color: wbtnMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
                    Accessible.role: Accessible.Button
                    Accessible.name: wbtn.modelData.label
                    Text {
                      id: wbtnText
                      anchors.centerIn: parent
                      text: wbtn.modelData.label
                      color: Tokens.islandInk
                      font.family: Type.sans
                      font.pixelSize: Type.caption.size
                      font.weight: Font.Medium
                    }
                    MouseArea {
                      id: wbtnMouse
                      anchors.fill: parent
                      hoverEnabled: true
                      cursorShape: Qt.PointingHandCursor
                      onClicked: root.action("suggest:" + wbtn.modelData.say)
                    }
                  }
                }
              }
            }
          }
        }
        Repeater {
          model: rc.b.problems || []
          delegate: Text {
            required property var modelData
            width: rcCol.width
            text: String(modelData)
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Tokens.islandWarning
            font.family: Type.sans
            font.pixelSize: Type.caption.size + 1
          }
        }
        Row {
          spacing: Tokens.px(6)
          visible: (rc.b.buttons || []).length > 0
          Repeater {
            model: rc.b.buttons || []
            delegate: Rectangle {
              id: rbtn
              required property var modelData
              width: rbtnText.implicitWidth + Tokens.px(28)
              height: Tokens.px(30)
              radius: height / 2
              color: rbtnMouse.containsMouse ? Tokens.islandTrackHover : Tokens.islandTrack
              Accessible.role: Accessible.Button
              Accessible.name: rbtn.modelData.label
              Text {
                id: rbtnText
                anchors.centerIn: parent
                text: rbtn.modelData.label
                color: Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
                font.weight: Font.Medium
              }
              MouseArea {
                id: rbtnMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.action("suggest:" + rbtn.modelData.say)
              }
            }
          }
        }
      }
    }
  }

  Component {
    id: previewFrame
    Rectangle {
      id: pf
      property var b: ({})
      property var buttons: []
      implicitHeight: pfCol.implicitHeight + Tokens.px(28)
      radius: Tokens.px(14)
      color: Tokens.islandTrack
      border.width: 1
      border.color: Tokens.islandGlow
      Column {
        id: pfCol
        x: Tokens.px(16)
        y: Tokens.px(14)
        width: parent.width - Tokens.px(32)
        spacing: Tokens.px(10)
        Text {
          text: "Waiting for your yes · " + (pf.b.title || "")
          width: parent.width
          elide: Text.ElideRight
          color: Tokens.islandGlowText
          font.family: Type.sans
          font.pixelSize: Type.caption.size
        }
        Row {
          visible: !!pf.b.text
          spacing: Tokens.px(10)
          Rectangle {
            width: 2
            height: pvText.height
            radius: height / 2
            color: Tokens.islandGlow
          }
          Text {
            id: pvText
            width: pfCol.width - Tokens.px(12)
            text: root.inline(String(pf.b.text || "").replace(/\*\*To:\*\*/g, "To:"))
            textFormat: Text.StyledText
            color: Tokens.islandInk
            wrapMode: Text.Wrap
            maximumLineCount: 8
            elide: Text.ElideRight
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: Type.body.size
          }
        }
        Row {
          spacing: Tokens.px(6)
          Repeater {
            model: [{"id": "send", "label": "Send"}, {"id": "cancel", "label": "Don't send"}]
            delegate: Rectangle {
              id: pbtn
              required property var modelData
              readonly property bool primary: pbtn.modelData.id === "send"
              width: pbtnText.implicitWidth + Tokens.px(28)
              height: Tokens.px(30)
              radius: height / 2
              color: pbtn.primary ? Tokens.islandGlow : Tokens.islandTrackHover
              Text {
                id: pbtnText
                anchors.centerIn: parent
                text: pbtn.modelData.label
                color: pbtn.primary ? Tokens.islandFill : Tokens.islandInk
                font.family: Type.sans
                font.pixelSize: Type.caption.size
                font.weight: Font.Medium
              }
              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: root.action(pbtn.modelData.id)
              }
            }
          }
        }
      }
    }
  }
}
