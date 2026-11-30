import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import Quickshell.Io

// The Island's surface (P-D29): a layer of the panel plugin just below the bar, centered on the
// monitor Hyprland had focused when it appeared. Not a bar widget (D25). The input mask is the
// pill and its bubble only, so the rest of the strip stays clickable, and it never takes the
// keyboard. Replaces the keyboard-lock pill, which sat on top of the bar.
Item {
  id: root
  required property var client
  // `Style.bar.sizeHorizontal` from the plugin host (P0: 26 on this machine).
  property int barHeight: 26
  property var targetScreen: null
  // A button that carries `opens` ({ext, view_id, params}) opens that extension view in the panel (P-D43).
  signal openView(var spec)

  function buttonOf(activityId, actionId) {
    var list = root.client.island || []
    for (var i = 0; i < list.length; i++) {
      if (list[i].id !== activityId)
        continue
      var b = list[i].actions || []
      for (var j = 0; j < b.length; j++)
        if (b[j].id === actionId)
          return b[j]
    }
    return null
  }

  // Her console docked to the side (A24, 1C): its own panel on the right edge that reserves its width, so Hyprland
  // lays the windows out beside it and nothing is covered; the Island under the bar keeps her face.
  readonly property var firstActivity: (root.client.island || []).length ? root.client.island[0] : null
  readonly property var dockBlock: root.firstActivity && root.firstActivity.console ? root.firstActivity.console : null
  readonly property bool docked: !!root.dockBlock && root.dockBlock.dock === "side"
                                 && ["card", "console", "overview"].indexOf(String(root.dockBlock.shape)) >= 0

  // Steps aside (A24, 1A): the pointer resting on the console under the bar for a moment (and nothing being typed)
  // fades it to an outline and lets clicks through to the window under it; it comes back when the pointer leaves its
  // area (Hyprland's cursor position, read while it is aside), on the talk key, or when it takes the keyboard.
  property bool aside: false
  // Moved off the bar by its grip (A24, 1B): where it sits on the screen; dropped near the bar's centre it docks again.
  // Moved, its surface covers the whole screen (input only where it is drawn) and the view moves inside it: a layer
  // surface moved by its margins lags the pointer by a configure round trip each step, which made it wobble.
  property bool floating: false
  property real fx: 0
  property real fy: 0
  // Moved and open: folded to her pill, it goes back under the bar (and reopens where it was moved to).
  readonly property bool moved: root.floating && view.consoled
  // Open to type (under the bar): her surface covers the screen and takes every click, so the pointer is always over it
  // and Hyprland's focus-follows-mouse leaves the keyboard with her (2026-11-30: keys went to the window under the
  // pointer, Esc too); a click outside the console gives the keyboard back. Omarchy's own keyboard panels do the same.
  readonly property bool typingModal: view.consoleFocus && !root.docked
  readonly property bool full: root.moved || root.typingModal
  // The surface has taken the whole screen (after the configure that follows `moved`); until then the view stays
  // where the small surface is.
  // (Full width and taller than the view: Hyprland may start it under the bar, 32 px down, live 2026-11-30.)
  readonly property bool fullSurface: !!win.screen && win.width >= win.screen.width - 1 && win.height > view.implicitHeight + 1
  // Where the full surface starts on the screen (it is anchored to the bottom): the view is placed against that.
  readonly property real surfaceTop: root.fullSurface && win.screen ? win.screen.height - win.height : 0
  function moveBy(dx, dy) {
    const sc = win.screen
    if (!sc)
      return
    if (!root.floating) {
      root.fx = (sc.width - view.implicitWidth) / 2
      root.fy = root.barHeight + 6
      root.floating = true
    }
    root.fx = Math.max(-view.implicitWidth / 2, Math.min(sc.width - view.implicitWidth / 2, root.fx + dx))
    root.fy = Math.max(root.barHeight, Math.min(sc.height - 80, root.fy + dy))
  }
  function moveEnd() {
    const sc = win.screen
    if (!sc)
      return
    const centred = Math.abs(root.fx - (sc.width - view.implicitWidth) / 2) < 160
    if (centred && root.fy < root.barHeight + 60)
      root.floating = false
  }
  // The keyboard's prime (see `win`): Exclusive for a moment each time the console opens to type, then OnDemand.
  property bool focusPrimed: false
  // The keyboard's trace (the shell's log, `katniss-keys`): whether her window has the keyboard and the typing line
  // holds it, at each step of opening to type (a check the offscreen harness can't make).
  function keysTrace(kind) {
    console.log("katniss-keys " + JSON.stringify({"kind": kind, "wanted": view.consoleFocus, "primed": root.focusPrimed,
                                                   "active": view.Window.active === true, "typing": view.consoleTyping}))
  }
  Connections {
    target: view
    function onConsoleTypingChanged() {
      root.keysTrace("typing")
    }
    function onConsoleFocusChanged() {
      root.keysTrace("asked")
      if (view.consoleFocus) {
        root.focusPrimed = false
        prime.restart()
        Qt.callLater(view.focusConsole)
      } else {
        prime.stop()
        root.focusPrimed = false
      }
    }
  }
  // Already open to type when the shell starts (a restart): the same prime, or it would stay Exclusive.
  Component.onCompleted: if (view.consoleFocus) {
    prime.restart()
    Qt.callLater(view.focusConsole)
  }
  Timer {
    id: prime
    interval: 75 // ds-allow: how long the keyboard grab lasts before it relaxes to on-demand (Omarchy's), not motion
    onTriggered: {
      root.focusPrimed = true
      view.focusConsole()
      root.keysTrace("primed")
    }
  }
  readonly property bool sideWantsKeys: root.docked && !!root.dockBlock && root.dockBlock.focus === true
  property bool sidePrimed: false
  onSideWantsKeysChanged: {
    if (root.sideWantsKeys) {
      root.sidePrimed = false
      sidePrime.restart()
      Qt.callLater(sideConsole.takeFocus)
    } else {
      sidePrime.stop()
    }
  }
  Timer {
    id: sidePrime
    interval: 75 // ds-allow: the keyboard grab's length before on-demand (Omarchy's), not motion
    onTriggered: {
      root.sidePrimed = true
      sideConsole.takeFocus()
    }
  }
  // Where the pointer last rested, so a hand's tremor on the touchpad doesn't keep restarting the wait.
  property point restAt: Qt.point(-1000, -1000)
  readonly property bool canStepAside: view.consoled && !view.consoleFocus && !root.docked
  onCanStepAsideChanged: if (!root.canStepAside)
    root.aside = false
  Timer {
    id: dwell
    interval: 1500 // ds-allow: how long the pointer rests before it steps aside, not a motion duration
    onTriggered: if (rest.hovered && root.canStepAside)
      root.aside = true
  }
  // Back on the talk key (a new turn listening) or when she starts answering something new.
  Connections {
    target: view
    function onVoiceChanged() {
      if (view.voice && ["listening", "heard"].indexOf(String(view.voice.state)) >= 0)
        root.aside = false
    }
  }
  Process {
    id: cursor
    command: ["hyprctl", "cursorpos", "-j"]
    stdout: StdioCollector {
      onStreamFinished: {
        let p = null
        try {
          p = JSON.parse(this.text)
        } catch (e) {
          root.aside = false
          return
        }
        const sc = win.screen
        if (!sc) {
          root.aside = false
          return
        }
        const pill = view.pillItem
        const origin = pill.mapToItem(view, 0, 0)
        const x0 = sc.x + (root.fullSurface ? 0 : (sc.width - win.width) / 2) + view.x + origin.x
        const y0 = sc.y + (root.fullSurface ? root.surfaceTop : root.barHeight + 6) + view.y + origin.y
        const margin = 12
        if (p.x < x0 - margin || p.x > x0 + pill.width + margin || p.y < y0 - margin || p.y > y0 + pill.height + margin)
          root.aside = false
      }
    }
  }
  Timer {
    interval: 150 // ds-allow: how often the cursor is read while aside, not a motion duration
    repeat: true
    running: root.aside
    onTriggered: if (!cursor.running)
      cursor.running = true
  }

  function focusedScreen() {
    var m = Hyprland.focusedMonitor
    var name = m ? String(m.name || "") : ""
    var all = Quickshell.screens
    for (var i = 0; i < all.length; i++)
      if (all[i].name === name)
        return all[i]
    return all.length ? all[0] : null
  }

  Connections {
    target: view
    function onMappedChanged() {
      if (view.mapped)
        root.targetScreen = root.focusedScreen()
    }
  }

  PanelWindow {
    id: win
    visible: view.mapped
    screen: root.targetScreen
    color: "transparent"
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.namespace: "katniss-panel-popup"
    WlrLayershell.layer: WlrLayer.Overlay
    // Focus only when asked (A21.7): opened to type, it takes the keyboard with a brief Exclusive prime, then holds it on
    // demand (Omarchy's KeyboardPanel pattern: a layer switched to OnDemand is given no focus until clicked, so the
    // typing line looked ready while keys, Esc too, still went to the window under it; 2026-11-30). Esc gives it back.
    WlrLayershell.keyboardFocus: view.consoleFocus ? (root.focusPrimed ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.Exclusive)
                                                   : WlrKeyboardFocus.None
    anchors.top: true
    anchors.left: root.full
    anchors.right: root.full
    anchors.bottom: root.full
    margins.top: root.full ? 0 : root.barHeight + 6
    // A fixed surface the size of the largest state: resizing a layer surface every spring frame
    // costs a configure round trip each time.
    implicitWidth: view.implicitWidth
    implicitHeight: view.implicitHeight
    // Aside, nothing of it takes the pointer: clicks reach the window under it.
    mask: root.aside ? noInput : (root.typingModal && root.fullSurface ? allInput : pillInput)
    Region {
      id: pillInput
      item: view.pillItem
      Region {
        item: view.bubbleItem
      }
      // Empty, but it moves with the view: a region follows its item's own geometry, not its parents', so this makes
      // the mask be worked out again when the console moves inside its surface.
      Region {
        x: view.x
        y: view.y
        width: 0
        height: 0
      }
    }
    Region {
      id: noInput
    }
    // Open to type: all of it takes the pointer (a click outside the console gives the keyboard back).
    Region {
      id: allInput
      item: outside
    }
    MouseArea {
      id: outside
      anchors.fill: parent
      enabled: root.typingModal
      acceptedButtons: Qt.AllButtons
      onPressed: root.client.islandAction("katniss.voice", "focus:0")
    }

    IslandView {
      id: view
      x: !root.fullSurface ? 0 : root.moved ? root.fx : (win.width - view.implicitWidth) / 2
      y: !root.fullSurface ? 0 : (root.moved ? root.fy : root.barHeight + 6) - root.surfaceTop
      // In the small surface it fills it, as it is configured (its size follows the view's a frame later).
      width: root.fullSurface ? view.implicitWidth : win.width
      height: root.fullSurface ? view.implicitHeight : win.height
      docked: root.docked
      opacity: root.aside ? 0.15 : 1
      Behavior on opacity {
        NumberAnimation {
          duration: Motion.voiceStepMs
          easing.type: Easing.OutCubic
        }
      }
      HoverHandler {
        id: rest
        enabled: root.canStepAside
        onHoveredChanged: rest.hovered ? dwell.restart() : dwell.stop()
        // Moving more than a few pixels starts the wait again; a touchpad's tremor doesn't.
        onPointChanged: if (rest.hovered && !root.aside) {
          const p = rest.point.position
          if (Math.abs(p.x - root.restAt.x) > 8 || Math.abs(p.y - root.restAt.y) > 8) {
            root.restAt = p
            dwell.restart()
          }
        }
      }
      onConsoleMoveBy: (dx, dy) => root.moveBy(dx, dy)
      onConsoleMoveEnd: root.moveEnd()
      onConsoleSeeThrough: root.aside = true
      activities: root.client.island || []
      micLevel: root.client.micLevel
      speechLevel: root.client.speechLevel
      micAt: root.client.micAt
      speechAt: root.client.speechAt
      onAction: function (activityId, actionId) {
        if (actionId === "dock:bar" || actionId === "dock:side")
          root.floating = false
        var b = root.buttonOf(activityId, actionId)
        root.client.islandAction(activityId, actionId)
        if (b && b.opens && b.opens.ext && b.opens.view_id)
          root.openView(b.opens)
        // A click on her face ("open") reopens her console where it was: the daemon handles it (A21; the Assistant
        // view it used to open is retired).
      }
    }
  }

  PanelWindow {
    id: side
    visible: root.docked
    screen: root.targetScreen || root.focusedScreen()
    color: "transparent"
    exclusionMode: ExclusionMode.Normal
    exclusiveZone: side.implicitWidth
    WlrLayershell.namespace: "katniss-console-dock"
    WlrLayershell.layer: WlrLayer.Top
    // A click gives it the keyboard (its typing line); asked to type (the talk key's tap, a new tab) it takes it with
    // the same brief prime as the console under the bar.
    WlrLayershell.keyboardFocus: root.sideWantsKeys && !root.sidePrimed ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.OnDemand
    anchors.right: true
    anchors.top: true
    anchors.bottom: true
    implicitWidth: Tokens.px(440)

    Rectangle {
      anchors.fill: parent
      color: Tokens.islandFill
      Rectangle {
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        width: 1
        color: Tokens.islandTrack
      }
      ConsoleView {
        id: sideConsole
        anchors.fill: parent
        anchors.bottomMargin: Tokens.px(6)
        fill: true
        maxHeight: side.height
        block: root.dockBlock || ({})
        voice: root.firstActivity && root.firstActivity.voice ? root.firstActivity.voice : ({})
        onAction: function (id) {
          root.client.islandAction(root.firstActivity ? root.firstActivity.id : "katniss.voice", id)
        }
      }
    }
  }
}
