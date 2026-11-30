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
  property bool reduceMotion: Motion.reduceMotion
  // The most it may grow, the screen's 70 % (A21.7); the surface is sized for it.
  property int maxHeight: Tokens.px(672)
  signal action(string id)

  // A clicked tab shows as chosen at once; the daemon's answer confirms it (a click felt laggy waiting for it).
  property int pendingTab: -1
  onBlockChanged: if (root.pendingTab >= 0 && root.block && root.block.visible === root.pendingTab)
    root.pendingTab = -1
  // Cards already shown: redrawn without their arrival (a tab switch or a filter must not replay it).
  property var seen: ({})
  function firstTime(key) {
    if (root.seen[key])
      return false
    root.seen[key] = true
    return true
  }
  // As many tabs as fit beside the close button; the visible one always among them, the rest counted.
  readonly property int maxTabs: Math.max(1, Math.floor((root.width - Tokens.px(96)) / Tokens.px(158)))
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
  readonly property var tabs: root.block && root.block.tabs ? root.block.tabs : []
  readonly property var turns: root.block && root.block.turns ? root.block.turns : []
  readonly property var overview: root.block && root.block.overview ? root.block.overview : []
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

  // ---- her words typed in (D57 (1)) ----
  // How far each turn's text has shown (`stream:turn` → {text, n}): the console is redrawn on every change, and what
  // was shown stays shown.
  property var revealed: ({})
  function keep(key, text, n) {
    if (Object.keys(root.revealed).length > 200)
      root.revealed = ({})
    root.revealed[key] = {"text": text, "n": n}
  }
  // Where a turn's text starts: where it was; else nothing yet for a live turn or one her voice is still saying; else
  // all of it (a tab opened later).
  function startAt(key, full, fresh) {
    const was = root.revealed[key]
    if (was)
      return root.carry(was.text, Math.floor(was.n), full)
    return fresh ? 0 : full.length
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
  function escaped(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/\n/g, "<br>")
  }
  // The ink at `a` opacity, as StyledText takes it (#AARRGGBB).
  function inkAt(a) {
    const c = Tokens.islandInk
    const hex = x => ("0" + Math.round(Math.max(0, Math.min(1, x)) * 255).toString(16)).slice(-2)
    return "#" + hex(a) + hex(c.r) + hex(c.g) + hex(c.b)
  }
  // The text typed so far: in full up to `solid`, then the newest characters fading in up to `n`.
  function typed(full, n, solid) {
    let out = root.escaped(full.slice(0, solid))
    const tail = full.slice(solid, n)
    for (let k = 0; k < tail.length; k++)
      out += "<font color=\"" + root.inkAt(1 - (k + 1) / (tail.length + 1) * 0.85) + "\">" + root.escaped(tail[k]) + "</font>"
    return out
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
      visible: root.tabs.length > 1 || root.shape === "overview"
      width: root.width - Tokens.px(64)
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
          width: tabBody.implicitWidth + Tokens.px(24)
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
            anchors.centerIn: parent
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

    // ---- the visible tab: its turn, its card ----
    Flickable {
      id: scroller
      visible: root.shape !== "overview"
      width: parent.width
      height: Math.min(turnCol.implicitHeight, root.maxHeight - tabRow.height - inputBox.height - Tokens.px(8))
      contentHeight: turnCol.implicitHeight
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      // The newest stays in view (a chat: newest at the bottom), unless she was asked to scroll ("scroll up", "go to the
      // top": `console_scroll`, hands-free).
      readonly property int pages: root.block && root.block.scroll ? root.block.scroll.pages : 0
      readonly property int asked: root.block && root.block.scroll ? root.block.scroll.n : 0
      function place() {
        contentY = Math.max(0, contentHeight - height - pages * height * 0.8)
      }
      onContentHeightChanged: place()
      onAskedChanged: place()
      Column {
        id: turnCol
        width: scroller.width
        topPadding: Tokens.px(16)
        bottomPadding: Tokens.px(16)
        spacing: Tokens.px(12)
        Repeater {
          model: root.turns
          delegate: Column {
            id: turn
            required property var modelData
            x: Tokens.px(18)
            width: root.width - Tokens.px(36)
            spacing: Tokens.px(12)
            // What you said, after your cold white tick.
            Row {
              spacing: Tokens.px(8)
              visible: !!turn.modelData.heard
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
                text: turn.modelData.heard || ""
                color: Tokens.islandDim
                wrapMode: Text.Wrap
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: Type.caption.size
              }
            }
            // Her lede (D57 (1), amending D55 (1)): when the turn speaks, her words show as her voice reaches them
            // (`reveal`: how much of it is heard), typed in and faded; else her text types in as she writes it. How far
            // each turn has shown is kept by the console, so a redraw never plays it again (A22.18 (2): the text came
            // twice); a tab opened later shows its text at once.
            Text {
              id: lede
              readonly property string full: String(turn.modelData.lede || "")
              readonly property bool synced: turn.modelData.reveal !== undefined && turn.modelData.reveal !== null
              readonly property int target: lede.synced ? Math.max(0, Math.min(lede.full.length, Number(turn.modelData.reveal))) : lede.full.length
              readonly property string key: String(root.block.visible) + ":" + String(turn.modelData.turn)
              readonly property bool fresh: (lede.synced && lede.target < lede.full.length)
                                            || ["working", "heard", "listening"].indexOf(String(turn.modelData.state)) >= 0
              // Typed so far, and (trailing it) the part already fully in: between them the words fade in.
              property real shown: 0
              property real solid: 0
              width: turn.width
              visible: Math.floor(lede.shown) > 0
              Component.onCompleted: {
                lede.shown = root.reduceMotion ? lede.target : Math.min(lede.full.length, root.startAt(lede.key, lede.full, lede.fresh));
                lede.solid = lede.shown;
                root.keep(lede.key, lede.full, lede.shown);
              }
              onFullChanged: {
                const was = root.revealed[lede.key];
                if (was && was.text !== lede.full) {
                  lede.shown = Math.min(lede.shown, root.carry(was.text, Math.floor(lede.shown), lede.full));
                  lede.solid = Math.min(lede.solid, lede.shown);
                }
                root.keep(lede.key, lede.full, lede.shown);
              }
              onTargetChanged: if (root.reduceMotion) {
                lede.shown = lede.target;
                lede.solid = lede.target;
              }
              Timer {
                interval: 16 // ds-allow: one frame of the typing, not a motion duration
                repeat: true
                running: !root.reduceMotion && (lede.shown < lede.target || lede.solid < lede.shown)
                onTriggered: {
                  // Typing: a character a frame at least, quicker when far behind (her voice moves a word at a time;
                  // text she won't say comes in at a reading pace).
                  const behind = lede.target - lede.shown;
                  if (behind > 0)
                    lede.shown = Math.min(lede.target, lede.shown + Math.max(1, behind / (lede.synced ? 6 : 20)));
                  lede.solid = Math.min(lede.shown, lede.solid + Math.max(0.5, (lede.shown - lede.solid) / 7));
                  root.keep(lede.key, lede.full, lede.shown);
                }
              }
              text: root.typed(lede.full, Math.floor(lede.shown), Math.floor(lede.solid))
              textFormat: Text.StyledText
              color: Tokens.islandInk
              wrapMode: Text.Wrap
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: Type.body.size + 5
              font.weight: Font.Medium
              lineHeight: Type.body.lineHeight + 6
              lineHeightMode: Text.FixedHeight
            }
            // One step line: live while she works, then what she checked and how long it took.
            Row {
              visible: !!turn.modelData.step
              spacing: Tokens.px(8)
              Icon {
                anchors.verticalCenter: parent.verticalCenter
                visible: !!turn.modelData.step && !turn.modelData.step.live
                name: "check"
                size: Tokens.px(13)
                color: Tokens.islandSuccess
              }
              Text {
                text: turn.modelData.step ? turn.modelData.step.text : ""
                color: Tokens.islandDim
                font.family: Type.sans
                font.features: Type.features
                font.pixelSize: Type.caption.size
              }
            }
            Repeater {
              model: turn.modelData.blocks || []
              delegate: Loader {
                id: block
                required property var modelData
                required property int index
                width: turn.width
                sourceComponent: block.modelData.type === "results" ? resultsCard
                                                                     : block.modelData.type === "suggestions" ? suggestionsRow
                                                                                                             : block.modelData.type === "preview" ? previewFrame : textBlock
                // Each card declares what it draws; the Loader hands it over.
                onLoaded: {
                    root.hand(item, "b", block.modelData)
                    root.hand(item, "buttons", turn.modelData.buttons || [])
                }
              }
            }
          }
        }
      }
    }

    // ---- the input line: the console with focus (a tap of the key, a click, "let me type") ----
    Item {
      id: inputBox
      visible: root.shape === "console"
      width: parent.width
      height: visible ? Tokens.px(56) : 0
      Rectangle {
        x: Tokens.px(18)
        y: Tokens.px(4)
        width: parent.width - Tokens.px(36)
        height: Tokens.px(40)
        radius: height / 2
        color: Tokens.islandTrack
        border.width: 1.5
        border.color: Tokens.islandGlow
        TextInput {
          id: input
          anchors.fill: parent
          anchors.leftMargin: Tokens.px(16)
          anchors.rightMargin: Tokens.px(16)
          verticalAlignment: TextInput.AlignVCenter
          color: Tokens.islandInk
          selectionColor: Tokens.islandGlowSoft
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.body.size
          focus: root.shape === "console"
          onAccepted: {
            if (text.trim().length) {
              root.action("say:" + text.trim().slice(0, 2000))
              text = ""
            }
          }
          Keys.onEscapePressed: root.action("close")
        }
        Text {
          visible: input.text.length === 0
          anchors.verticalCenter: parent.verticalCenter
          x: Tokens.px(16)
          text: "Ask, or hold Super Alt A to talk"
          color: Tokens.islandDim
          font.family: Type.sans
          font.pixelSize: Type.body.size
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
