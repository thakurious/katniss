import QtQuick
import Quickshell
import Quickshell.Io
import "SettingsModel.js" as SettingsModel

// The Settings view's detail card (DECISIONS D26; design system: Agents and integrations). The selected setting's title in
// `titleLg`, its description as body text, then its editor: the shortcut recorder, a toggle row, a segmented control,
// an editable list (rows with remove, "Add folder…"), action rows (an irreversible one asks with a ConfirmSheet), and
// read-only properties. The list hands it the keyboard with → or ↵ (`enter`); then ↑/↓ move the cursor, ↵/Space act,
// ←/→ change a choice or a switch, ⌫ twice removes an entry, Esc goes back to the list (`done`). Adding to a list
// opens a field: Tab completes a folder, ↓ walks the suggestions, ↵ adds, Ctrl+O opens the folder picker, Esc cancels.
FocusScope {
  id: root
  property var entry: null
  required property var store
  // `function (spec, onConfirm)`: the panel's ConfirmSheet. Without it a dangerous action asks for a second ↵.
  property var confirm: null
  // The panel's action bar reads these while the editor has the focus.
  readonly property var hints: root.hintsFor()

  property int cursor: 0
  property bool adding: false
  property bool recording: false
  property string armed: ""
  property string error: ""
  property var completions: []

  readonly property bool focused: root.activeFocus
  readonly property var ctx: root.store.ctx
  readonly property var current: root.entry ? SettingsModel.value(root.entry, root.ctx) : undefined
  readonly property var items: root.itemsFor()
  readonly property int fieldIndex: {
    for (var i = 0; i < root.items.length; i++)
      if (root.items[i].kind === "field")
        return i
    return -1
  }
  readonly property var options: root.entry && root.entry.type === "choice" ? SettingsModel.optionsFor(root.entry, root.ctx) : []
  readonly property int optionIndex: {
    for (var i = 0; i < root.options.length; i++)
      if (root.options[i].value === root.current)
        return i
    return -1
  }
  readonly property var cursorItem: root.items[root.cursor] || ({})

  signal done
  signal toast(string text)

  onEntryChanged: root.reset()

  function reset() {
    root.adding = false
    root.recording = false
    root.armed = ""
    root.error = ""
    root.completions = []
    root.cursor = 0
    flick.contentY = 0
  }

  // Called by the view (→ or ↵ on the row): take the keyboard.
  function enter() {
    root.cursor = Math.max(0, Math.min(root.cursor, root.items.length - 1))
    root.focusEditor()
    if (root.entry && root.entry.type === "list" && root.items.length === 1 && root.items[0].kind === "add")
      root.startAdd()
  }

  function itemsFor() {
    var e = root.entry
    if (!e)
      return []
    var out = []
    if (e.type === "toggle")
      return [{
          "kind": "toggle"
        }]
    if (e.type === "hotkey")
      return [{
          "kind": "hotkey"
        }]
    if (e.type === "choice")
      return [{
          "kind": "choice"
        }]
    if (e.type === "list") {
      var list = root.current || []
      for (var j = 0; j < list.length; j++)
        out.push({
          "kind": "entry",
          "value": list[j],
          "label": root.prettyItem(list[j]),
          "problem": root.problemFor(list[j])
        })
      if (e.noAdd)
        return out
      out.push({
        "kind": root.adding ? "field" : "add"
      })
      if (root.adding)
        for (var k = 0; k < root.suggestions().length; k++)
          out.push({
            "kind": "suggest",
            "value": root.suggestions()[k],
            "label": root.prettyItem(root.suggestions()[k])
          })
      return out
    }
    var acts = SettingsModel.actionsFor(e, root.ctx)
    for (var a = 0; a < acts.length; a++)
      out.push({
        "kind": "button",
        "id": acts[a].id,
        "label": acts[a].label,
        "danger": !!acts[a].danger,
        "confirm": acts[a].confirm || null
      })
    return out
  }

  // What ↵ does in the editor now (the action bar shows it), then Esc.
  function hintsFor() {
    var e = root.entry
    if (!e)
      return []
    if (root.recording)
      return [["↵", "Record"], ["esc", "Cancel"]]
    if (root.adding && root.cursorItem.kind === "field")
      return [["↵", "Add"], ["esc", "Cancel"]]
    var it = root.cursorItem
    var h = []
    if (it.kind === "choice")
      h = [["↵", "Done"]]
    else if (it.kind === "toggle")
      h = [["↵", root.current ? "Turn off" : "Turn on"]]
    else if (it.kind === "hotkey")
      h = [["↵", "Record shortcut"]]
    else if (it.kind === "entry")
      h = e.mode === "folder" ? [["↵", "Open folder"]] : []
    else if (it.kind === "add")
      h = [["↵", root.addLabel()]]
    else if (it.kind === "suggest")
      h = [["↵", "Add"]]
    else if (it.kind === "button")
      h = [["↵", root.armed === it.id ? "Confirm" : it.label]]
    return h.concat([["esc", "Back"]])
  }

  function actionIcon(it) {
    if (it.danger)
      return "trash-2"
    if (it.id === "model_download" || it.id === "clip_import")
      return "download"
    if (String(it.id).indexOf("open_") === 0)
      return "folder-open"
    if (it.id === "doctor")
      return "refresh-cw"
    return "chevron-right"
  }

  // The keyboard goes to the editor: the segmented control holds it for a choice (its focus ring shows; the keys it
  // leaves reach this scope), the scope itself otherwise.
  function focusEditor() {
    if (root.entry && root.entry.type === "choice")
      segmented.forceActiveFocus()
    else
      root.forceActiveFocus()
  }

  function addLabel() {
    if (!root.entry)
      return "Add…"
    return root.entry.mode === "folder" ? "Add folder…" : (root.entry.mode === "ext" ? "Add file type…" : "Add app…")
  }

  function prettyItem(v) {
    if (!root.entry)
      return String(v)
    if (root.entry.mode === "folder")
      return root.store.pretty(v)
    if (root.entry.mode === "ext")
      return "." + v
    return String(v)
  }

  function problemFor(v) {
    if (!root.entry || root.entry.id !== "roots")
      return ""
    var st = root.store.status || {}
    if ((st.missing_roots || []).indexOf(v) >= 0)
      return "Missing. Katniss picks it up again when it's back."
    if ((st.unreadable_roots || []).indexOf(v) >= 0)
      return "Can't be read. Check its permissions."
    return ""
  }

  // Under the field: folder completions, or apps open right now that match what's typed.
  function suggestions() {
    var e = root.entry
    if (!e || !root.adding)
      return []
    var q = String(field.text || "").toLowerCase()
    var pool = e.mode === "folder" ? root.completions : (e.mode === "app" ? root.store.runningApps : [])
    return pool.filter(function (s) {
      if (root.has(s))
        return false
      return e.mode === "folder" || !q.length || String(s).toLowerCase().indexOf(q) >= 0
    }).slice(0, 8)
  }

  function moveCursor(step) {
    var n = root.items.length
    if (!n)
      return
    root.armed = ""
    root.cursor = Math.max(0, Math.min(n - 1, root.cursor + step))
    var it = root.items[root.cursor]
    if (it && it.kind === "field")
      field.forceActiveFocus()
    else
      root.focusEditor()
    root.revealCursor()
  }

  function cellAt(i) {
    if (root.fieldIndex < 0 || i < root.fieldIndex)
      return repA.itemAt(i)
    if (i === root.fieldIndex)
      return fieldCell
    return repB.itemAt(i - root.fieldIndex - 1)
  }

  function revealCursor() {
    Qt.callLater(function () {
      var d = root.cellAt(root.cursor)
      if (!d)
        return
      var y = d.mapToItem(flick.contentItem, 0, 0).y
      if (y < flick.contentY + 8)
        flick.contentY = Math.max(0, y - 8)
      else if (y + d.height > flick.contentY + flick.height - 8)
        flick.contentY = Math.min(flick.contentHeight - flick.height, y + d.height - flick.height + 8)
    })
  }

  // A choice by index, from the segmented control or ←/→.
  function choose(i) {
    if (!root.entry || i < 0 || i >= root.options.length)
      return
    if (root.options[i].value !== root.current)
      root.store.set(root.entry, root.options[i].value)
  }

  // An action that cannot be undone: the ConfirmSheet (the keys go back to the list first, where the sheet reads
  // them), else a second ↵ within 3 s.
  function runAction(it) {
    if (it.confirm && root.confirm) {
      root.armed = ""
      root.done()
      root.confirm(it.confirm, function () {
        root.store.run(it.id)
      })
      return
    }
    if (it.danger && root.armed !== it.id) {
      root.armed = it.id
      disarm.restart()
      return
    }
    root.armed = ""
    root.store.run(it.id)
  }

  function activate(it) {
    var e = root.entry
    if (!it || !e)
      return
    if (it.kind === "toggle")
      root.store.toggle(e)
    else if (it.kind === "hotkey") {
      root.store.hotkeyConflict = ""
      root.recording = true
    } else if (it.kind === "choice")
      root.done()
    else if (it.kind === "entry") {
      if (e.mode === "folder")
        root.store.client.sendRouted("open", {
          "path": root.store.expand(String(it.value))
        })
    } else if (it.kind === "add")
      root.startAdd()
    else if (it.kind === "field")
      root.submit(field.text)
    else if (it.kind === "suggest")
      root.submit(it.value)
    else if (it.kind === "button")
      root.runAction(it)
  }

  // ⌫ on an entry: the first press arms it, the second within 3 s removes it (a toast says so).
  function removeAt(i) {
    var it = root.items[i]
    if (!it || it.kind !== "entry")
      return
    var key = "rm:" + it.value
    if (root.armed !== key) {
      root.armed = key
      disarm.restart()
      return
    }
    root.armed = ""
    var next = (root.current || []).filter(function (x) {
      return x !== it.value
    })
    root.store.set(root.entry, next)
    root.toast("Removed " + it.label)
    root.cursor = Math.max(0, Math.min(i, next.length))
  }

  function startAdd() {
    root.error = ""
    root.completions = []
    field.text = root.entry.mode === "folder" ? "~/" : ""
    root.adding = true
    Qt.callLater(function () {
      for (var i = 0; i < root.items.length; i++)
        if (root.items[i].kind === "field")
          root.cursor = i
      field.forceActiveFocus()
      if (root.entry.mode === "folder")
        root.complete(false)
    })
  }

  function stopAdd() {
    root.adding = false
    root.error = ""
    root.completions = []
    for (var i = 0; i < root.items.length; i++)
      if (root.items[i].kind === "add")
        root.cursor = i
    root.forceActiveFocus()
  }

  // A folder written as ~/x and as /home/me/x is the same folder.
  function has(v) {
    var norm = function (x) {
      return (root.entry && root.entry.mode === "folder" ? root.store.expand(String(x)).replace(/\/+$/, "") : String(x)).toLowerCase()
    }
    return (root.current || []).some(function (x) {
      return norm(x) === norm(v)
    })
  }

  function submit(text) {
    var e = root.entry
    var v = String(text || "").replace(/^\s+|\s+$/g, "")
    if (e.mode === "folder") {
      v = root.store.expand(v)
      if (v.length > 1)
        v = v.replace(/\/+$/, "")
    } else if (e.mode === "ext")
      v = v.replace(/^\*?\./, "").toLowerCase()
    if (!v.length)
      return
    if (root.has(v)) {
      root.error = "Already in the list"
      return
    }
    if (e.mode === "ext" && !/^[a-z0-9][a-z0-9_+-]{0,15}$/.test(v)) {
      root.error = "Type an extension, like log"
      return
    }
    if (e.mode === "folder") {
      check.candidate = v
      check.command = ["test", "-d", v]
      check.running = true
      return
    }
    root.commit(v)
  }

  function commit(v) {
    var n = (root.current || []).length + 1
    root.store.set(root.entry, (root.current || []).concat([v]))
    root.toast("Added " + root.prettyItem(v))
    root.stopAdd()
    // The config reply lands after this: keep the cursor on "Add…", one past the new entry.
    root.cursor = n
  }

  // Tab: complete the folder path as far as it is unambiguous; the matches become suggestions.
  function complete(fill) {
    completer.fill = fill
    // Hidden folders only when the name typed starts with a dot, as in a shell.
    completer.command = ["bash", "-c", "compgen -d -- \"$1\" | { case \"${1##*/}\" in .*) cat ;; *) grep -v '/\\.[^/]*$' ;; esac; } | LC_ALL=C sort | head -n 40", "katniss-panel", root.store.expand(field.text)]
    completer.running = true
  }

  Keys.onPressed: function (event) {
    var e = root.entry
    if (!e)
      return
    var ctrl = event.modifiers & Qt.ControlModifier
    var it = root.cursorItem
    if (root.recording) {
      if (event.key === Qt.Key_Escape) {
        root.recording = false
      } else {
        var chord = recorder.chordOf(event)
        if (!chord.length)
          return
        root.recording = false
        root.store.setHotkey(chord)
      }
      event.accepted = true
      return
    }
    if (event.key === Qt.Key_Escape || event.key === Qt.Key_Backtab) {
      root.done()
    } else if (event.key === Qt.Key_Down || (ctrl && event.key === Qt.Key_N)) {
      root.moveCursor(1)
    } else if (event.key === Qt.Key_Up || (ctrl && event.key === Qt.Key_P)) {
      root.moveCursor(-1)
    } else if (event.key === Qt.Key_Home || event.key === Qt.Key_End) {
      root.moveCursor(event.key === Qt.Key_Home ? -1000 : 1000)
    } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) {
      root.activate(it)
    } else if (event.key === Qt.Key_Left || event.key === Qt.Key_Right) {
      var step = event.key === Qt.Key_Left ? -1 : 1
      if (e.type === "choice") {
        root.choose(Math.max(0, Math.min(root.options.length - 1, root.optionIndex + step)))
      } else if (e.type === "toggle") {
        if (root.current !== (step > 0))
          root.store.set(e, step > 0)
      } else if (step < 0) {
        root.done()
      }
    } else if ((event.key === Qt.Key_Delete || event.key === Qt.Key_Backspace) && it.kind === "entry") {
      root.removeAt(root.cursor)
    } else if (event.key === Qt.Key_Tab && it.kind === "suggest" && e.mode === "folder") {
      field.text = root.store.pretty(it.value) + "/"
      root.moveCursor(-1000)
      root.startAdd()
      field.text = root.store.pretty(it.value) + "/"
    } else if (ctrl && event.key === Qt.Key_O && e.mode === "folder") {
      picker.running = true
    } else {
      return
    }
    event.accepted = true
  }

  Timer {
    id: disarm
    interval: 3000
    onTriggered: root.armed = ""
  }

  // The card's focus ring while the editor has the keyboard (the card itself is ViewBase's).
  Rectangle {
    visible: root.focused && !!root.entry
    anchors.fill: parent
    anchors.margins: 6
    anchors.leftMargin: 4
    radius: Tokens.radiusMd
    color: "transparent"
    border.width: 2
    border.color: Tokens.focus
    z: 2
  }

  Flickable {
    id: flick
    anchors.fill: parent
    anchors.margins: 6
    anchors.leftMargin: 4
    contentHeight: col.implicitHeight + 40
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    visible: !!root.entry

    Column {
      id: col
      x: 20
      y: 20
      width: Math.min(flick.width - 40, Tokens.px(560))
      spacing: 0

      Text {
        width: col.width
        text: root.entry ? root.entry.title : ""
        wrapMode: Text.WordWrap
        color: Tokens.text
        Component.onCompleted: Type.apply(this, Type.titleLg)
      }
      Item {
        width: 1
        height: 6
      }
      // The description: body text, at most 64 characters a line.
      Text {
        width: Math.min(col.width, Tokens.px(64 * 7))
        wrapMode: Text.Wrap
        text: root.entry ? root.entry.detail : ""
        color: Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.body)
      }
      Item {
        width: 1
        height: Tokens.space5
      }

      // ---- the editor ----

      // Shortcut
      HotkeyRecorder {
        id: recorder
        visible: !!root.entry && root.entry.type === "hotkey"
        width: col.width
        external: true
        chord: String(root.current || "")
        recording: root.recording
        focused: root.focused && root.cursorItem.kind === "hotkey"
        conflict: root.store.hotkeyConflict
        onCaptureRequested: {
          root.cursor = 0
          root.forceActiveFocus()
          root.activate({
            "kind": "hotkey"
          })
        }
      }

      // Toggle row: the setting's name and the switch, on the field fill.
      Rectangle {
        visible: !!root.entry && root.entry.type === "toggle"
        width: col.width
        height: Tokens.px(40)
        radius: Tokens.radiusSm
        color: toggleMouse.containsMouse ? Tokens.surface2 : Tokens.window
        border.width: 1
        border.color: root.focused ? Tokens.focus : Tokens.borderStrong
        Text {
          anchors.left: parent.left
          anchors.leftMargin: 12
          anchors.right: toggle.left
          anchors.rightMargin: 12
          anchors.verticalCenter: parent.verticalCenter
          elide: Text.ElideRight
          text: root.current ? "On" : "Off"
          color: Tokens.text
          Component.onCompleted: Type.apply(this, Type.body)
        }
        ToggleSwitch {
          id: toggle
          anchors.right: parent.right
          anchors.rightMargin: 12
          anchors.verticalCenter: parent.verticalCenter
          checked: !!root.current
        }
        MouseArea {
          id: toggleMouse
          anchors.fill: parent
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onClicked: {
            root.cursor = 0
            root.forceActiveFocus()
            root.store.toggle(root.entry)
          }
        }
      }

      // Choice: a segmented control; ←/→ move it, a click picks.
      SegmentedField {
        id: segmented
        visible: !!root.entry && root.entry.type === "choice"
        width: col.width
        activeFocusOnTab: false
        options: root.options.map(function (o, i) {
          return {
            "id": String(i),
            "label": o.label
          }
        })
        current: root.optionIndex
        onPicked: function (i) {
          root.cursor = 0
          root.focusEditor()
          root.choose(i)
        }
      }

      // Read-only properties of an info entry: label, value (a tone dot when the line has a level).
      Column {
        visible: lineRep.count > 0
        width: col.width
        spacing: Tokens.space2
        Repeater {
          id: lineRep
          model: root.entry && root.entry.type === "info" ? SettingsModel.infoLines(root.entry, root.ctx) : []
          delegate: Item {
            id: line
            required property var modelData
            width: col.width
            height: Math.max(lineLabel.implicitHeight, lineValue.implicitHeight)
            Text {
              id: lineLabel
              width: Tokens.px(120)
              elide: Text.ElideRight
              text: line.modelData.label
              color: Tokens.textSecondary
              font.family: Type.sans
              font.pixelSize: Type.label.size
              font.weight: Type.label.weight
              font.features: Type.features
              lineHeightMode: Text.FixedHeight
              lineHeight: Type.body.lineHeight
            }
            Rectangle {
              id: levelDot
              visible: !!line.modelData.level
              x: lineLabel.width + 8
              y: (Type.body.lineHeight - height) / 2
              width: 6
              height: 6
              radius: height / 2
              color: line.modelData.level === "OK" ? Tokens.success : (line.modelData.level === "WARN" ? Tokens.warning : Tokens.danger)
            }
            Text {
              id: lineValue
              x: lineLabel.width + 8 + (levelDot.visible ? 14 : 0)
              width: line.width - x
              wrapMode: Text.Wrap
              text: line.modelData.value
              color: Tokens.text
              Component.onCompleted: Type.apply(this, Type.body)
            }
          }
        }
      }
      Text {
        visible: !!root.entry && root.entry.id === "health" && lineRep.count === 0
        text: "Checking…"
        color: Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.body)
      }
      Item {
        visible: lineRep.count > 0 && root.entry && root.entry.type === "info" && root.items.length > 0
        width: col.width
        height: Tokens.space5
        Rectangle {
          anchors.verticalCenter: parent.verticalCenter
          width: parent.width
          height: 1
          color: Tokens.border
        }
      }

      Text {
        visible: !!root.entry && root.entry.type === "list" && (root.current || []).length === 0 && !root.adding
        width: col.width
        wrapMode: Text.Wrap
        bottomPadding: Tokens.space2
        text: root.entry ? (root.entry.empty || "") : ""
        color: Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.body)
      }

      // List entries, "Add…", the add field, suggestions and action rows: every item the cursor can reach. The field
      // is not a delegate: the items change as you type (suggestions), and a rebuilt delegate would drop its focus.
      Column {
        visible: !!root.entry && (root.entry.type === "list" || root.entry.type === "action" || root.entry.type === "info")
        x: -6
        width: col.width + 12
        spacing: 0
        Repeater {
          id: repA
          model: root.items.slice(0, root.fieldIndex < 0 ? root.items.length : root.fieldIndex)
          delegate: Cell {
            offset: 0
          }
        }
        Item {
          id: fieldCell
          visible: root.adding
          width: parent.width
          height: visible ? fieldBox.implicitHeight + 12 : 0
          Column {
            id: fieldBox
            x: 6
            y: 6
            width: parent.width - 12
            spacing: 6
            Item {
              width: parent.width
              height: Tokens.controlHeight
              // 3 px accentSoft halo outside a focused field.
              Rectangle {
                visible: field.activeFocus
                anchors.fill: parent
                anchors.margins: -3
                radius: Tokens.radiusSm + 3
                color: "transparent"
                border.width: 3
                border.color: Tokens.accentSoft
              }
              Rectangle {
                anchors.fill: parent
                radius: Tokens.radiusSm
                color: Tokens.window
                border.width: 1
                border.color: root.error.length ? Tokens.danger : (field.activeFocus ? Tokens.focus : Tokens.borderStrong)
              }
              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.IBeamCursor
                onClicked: {
                  root.cursor = root.fieldIndex
                  field.forceActiveFocus()
                }
              }
              TextInput {
                id: field
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: 10
                anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                color: Tokens.text
                selectionColor: Tokens.accentSoft
                selectedTextColor: Tokens.text
                cursorDelegate: Rectangle {
                  width: 1.5
                  color: Tokens.accent
                  visible: field.cursorVisible
                }
                font.family: root.entry && root.entry.mode === "folder" ? Type.mono : Type.sans
                font.pixelSize: Type.body.size
                clip: true
                onTextEdited: {
                  root.error = ""
                  if (root.entry && root.entry.mode === "folder")
                    completeTimer.restart()
                }
                onActiveFocusChanged: {
                  if (activeFocus && root.fieldIndex >= 0)
                    root.cursor = root.fieldIndex
                }
                Text {
                  visible: !field.text.length
                  text: root.entry && root.entry.mode === "ext" ? "log" : (root.entry && root.entry.mode === "app" ? "org.keepassxc.KeePassXC" : "~/")
                  color: Tokens.textTertiary
                  font: field.font
                }
                Keys.onPressed: function (event) {
                  if (event.key === Qt.Key_Escape) {
                    root.stopAdd()
                  } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    root.submit(field.text)
                  } else if (event.key === Qt.Key_Tab) {
                    if (root.entry && root.entry.mode === "folder")
                      root.complete(true)
                  } else if (event.key === Qt.Key_Down) {
                    root.moveCursor(1)
                  } else if (event.key === Qt.Key_Up) {
                    root.moveCursor(-1)
                  } else if (event.key === Qt.Key_O && (event.modifiers & Qt.ControlModifier) && root.entry && root.entry.mode === "folder") {
                    picker.running = true
                  } else {
                    return
                  }
                  event.accepted = true
                }
              }
            }
            // Help under the field, or the error in its place.
            Text {
              width: parent.width
              wrapMode: Text.Wrap
              text: {
                if (root.error.length)
                  return root.error
                if (!root.entry)
                  return ""
                if (root.entry.mode === "folder")
                  return "Tab completes the path, ↓ shows the matches, Ctrl O opens the folder picker."
                if (root.entry.mode === "app")
                  return "An app's window class, or ↓ for an app that's open now."
                return "A file extension, like log."
              }
              color: root.error.length ? Tokens.danger : Tokens.textSecondary
              Component.onCompleted: Type.apply(this, Type.caption)
            }
          }
        }
        Repeater {
          id: repB
          model: root.fieldIndex < 0 ? [] : root.items.slice(root.fieldIndex + 1)
          delegate: Cell {
            offset: root.fieldIndex + 1
          }
        }
      }
    }
  }

  // One reachable line of the editor: a list entry (icon, value, remove), "Add…", a suggestion or an action. 36 px,
  // `selected` under the cursor, `surface2` on hover.
  component Cell: Item {
    id: cell
    required property var modelData
    required property int index
    property int offset: 0
    readonly property int at: cell.index + cell.offset
    readonly property bool here: root.focused && root.cursor === cell.at
    readonly property bool arming: root.armed === "rm:" + cell.modelData.value
    readonly property bool confirming: cell.modelData.kind === "button" && root.armed === cell.modelData.id
    readonly property string kind: cell.modelData.kind
    readonly property bool tall: cell.kind === "entry" && (cell.arming || !!cell.modelData.problem)
    width: parent ? parent.width : 0
    height: cell.tall ? Tokens.richRowHeight : Tokens.rowHeight

    Rectangle {
      anchors.fill: parent
      radius: Tokens.radiusMd
      color: cell.here ? Tokens.selected : (mouse.containsMouse ? Tokens.surface2 : "transparent")
    }

    MouseArea {
      id: mouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: {
        root.cursor = cell.at
        root.forceActiveFocus()
        root.activate(cell.modelData)
      }
    }

    Icon {
      id: cellIcon
      x: 10
      anchors.verticalCenter: parent.verticalCenter
      name: {
        if (cell.kind === "add")
          return "plus"
        if (cell.kind === "button")
          return root.actionIcon(cell.modelData)
        if (root.entry && root.entry.mode === "folder")
          return "folder"
        if (root.entry && root.entry.mode === "ext")
          return "file"
        return "app-window"
      }
      color: cell.kind === "add" ? Tokens.accentText : (cell.modelData.danger ? Tokens.danger : (cell.here ? Tokens.text : Tokens.textSecondary))
    }

    Column {
      anchors.left: cellIcon.right
      anchors.leftMargin: 10
      anchors.right: removeBtn.visible ? removeBtn.left : parent.right
      anchors.rightMargin: 10
      anchors.verticalCenter: parent.verticalCenter
      spacing: 0
      Text {
        width: parent.width
        elide: Text.ElideMiddle
        text: {
          if (cell.kind === "add")
            return root.addLabel()
          if (cell.confirming)
            return "Press ↵ again to " + cell.modelData.label.replace(/…$/, "").toLowerCase()
          return cell.modelData.label || ""
        }
        color: cell.kind === "add" ? Tokens.accentText : (cell.modelData.danger ? Tokens.danger : (cell.kind === "suggest" ? Tokens.textSecondary : Tokens.text))
        font.family: cell.kind === "entry" && root.entry && root.entry.mode !== "folder" ? Type.mono : Type.sans
        font.pixelSize: Type.rowTitle.size
        font.weight: cell.kind === "suggest" ? Font.Normal : Type.rowTitle.weight
        font.features: Type.features
      }
      Text {
        visible: cell.tall
        width: parent.width
        elide: Text.ElideRight
        text: cell.arming ? "Press ⌫ again to remove it" : (cell.modelData.problem || "")
        color: cell.arming ? Tokens.danger : Tokens.warning
        Component.onCompleted: Type.apply(this, Type.caption)
      }
    }

    // Remove: an × that shows on hover or under the cursor (⌫ does the same from the keyboard).
    Rectangle {
      id: removeBtn
      visible: cell.kind === "entry" && (mouse.containsMouse || cell.here || cell.arming)
      anchors.right: parent.right
      anchors.rightMargin: 8
      anchors.verticalCenter: parent.verticalCenter
      width: Tokens.px(24)
      height: width
      radius: Tokens.radiusSm
      color: removeMouse.containsMouse ? Tokens.dangerSoft : "transparent"
      Icon {
        anchors.centerIn: parent
        name: "x"
        size: Tokens.px(14)
        color: removeMouse.containsMouse || cell.arming ? Tokens.danger : Tokens.textSecondary
      }
      MouseArea {
        id: removeMouse
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: {
          root.cursor = cell.at
          root.forceActiveFocus()
          root.removeAt(cell.at)
        }
      }
    }
  }

  Timer {
    id: completeTimer
    interval: 120
    onTriggered: root.complete(false)
  }

  Process {
    id: check
    property string candidate: ""
    onExited: function (code) {
      if (code === 0)
        root.commit(check.candidate)
      else
        root.error = "No folder at " + root.store.pretty(check.candidate)
    }
  }

  Process {
    id: completer
    property bool fill: false
    stdout: StdioCollector {
      onStreamFinished: {
        var list = String(text).split("\n").filter(function (l) {
          return l.length > 0
        })
        root.completions = list
        if (!completer.fill)
          return
        if (!list.length) {
          root.error = "No folder starts with that"
          return
        }
        var common = list[0]
        for (var i = 1; i < list.length; i++) {
          var j = 0
          while (j < common.length && j < list[i].length && common[j] === list[i][j])
            j++
          common = common.slice(0, j)
        }
        field.text = root.store.pretty(common) + (list.length === 1 ? "/" : "")
        if (list.length === 1)
          root.complete(false)
      }
    }
  }

  Process {
    id: picker
    command: ["katniss-panel", "portal-pick-folder"]
    stdout: SplitParser {
      onRead: function (line) {
        var p = String(line).replace(/^\s+|\s+$/g, "")
        if (!p.length)
          return
        if (root.has(p)) {
          root.toast(root.store.pretty(p) + " is already in the list")
          return
        }
        root.adding = true
        root.commit(p)
      }
    }
  }

  // Nothing selected.
  Text {
    visible: !root.entry
    anchors.centerIn: parent
    text: "Pick a setting"
    color: Tokens.textSecondary
    Component.onCompleted: Type.apply(this, Type.body)
  }
}
