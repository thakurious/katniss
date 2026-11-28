import QtQuick
import QtQuick.Controls
import Quickshell
import Quickshell.Io

// First-run wizard. Port of upstream/Sources/DigUpApp/Onboarding.swift (five steps: Welcome, Folders, Code, Shortcut,
// Ready). Product name Katniss (DECISIONS D17). Phase 17.F: drawn in the panel's window with the panel's tokens.
Item {
  id: root
  required property var client
  property int step: {
    var s = Quickshell.env("KATNISS_PANEL_ONBOARDING_STEP")
    var n = s ? parseInt(s) : 0
    return (n >= 0 && n <= 4) ? n : 0
  }
  property var folderRows: []
  property var skippedFolders: []
  property var estimates: ({})
  property bool skipOpen: false
  property bool searchCode: false
  property var codeRows: []
  property string skippedTypesText: ""
  property string folderNote: ""
  property bool launchAtLogin: true
  property bool indexOnBattery: false
  property var modelInfo: ({})
  property bool dirsReady: false

  readonly property var steps: ["welcome", "folders", "code", "shortcut", "ready"]
  readonly property int stepCount: steps.length
  readonly property bool foldersEmpty: selectedRoots().length === 0
  readonly property string continueTitle: {
    if (step === 0)
      return "Get Started"
    if (step === stepCount - 1)
      return "Done"
    return "Continue"
  }

  signal finished
  // DigUp OnboardingView.size is 680×600. Hosts `anchors.fill` this item;
  // do not also bind width/height (that fights the host and crushes the layout).
  implicitWidth: 680
  implicitHeight: 600
  focus: true
  clip: true

  // ↵ Next; ⌫, ← or Esc Back (Esc on the first and last steps leaves it to the panel, which closes). Esc is taken
  // before the panel's own Escape shortcut only when it steps back.
  readonly property bool canGoBack: root.step > 0 && root.step < root.stepCount - 1
  Keys.onShortcutOverride: function (event) {
    if (event.key === Qt.Key_Escape && root.canGoBack)
      event.accepted = true
  }
  Keys.onPressed: function (event) {
    if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
      root.next()
      event.accepted = true
    } else if ((event.key === Qt.Key_Escape || event.key === Qt.Key_Backspace || event.key === Qt.Key_Left) && root.canGoBack) {
      root.back()
      event.accepted = true
    }
  }

  Component.onCompleted: {
    loadCandidates()
    root.forceActiveFocus()
    if (client && client.modelStatus)
      client.modelStatus()
    if (root.step === 1)
      Qt.callLater(requestEstimates)
  }

  Connections {
    target: root.client
    function onLineEvent(msg) {
      if (!msg)
        return
      if (msg.event === "estimate" && msg.per_path)
        root.applyEstimates(msg.per_path)
      else if (msg.per_path && msg.ok === true)
        root.applyEstimates(msg.per_path)
      if (msg.present !== undefined && msg.bytes !== undefined)
        root.modelInfo = msg
    }
    function onConfigArrived(cfg) {
      if (cfg && cfg.index_on_battery !== undefined)
        root.indexOnBattery = !!cfg.index_on_battery
    }
  }

  function next() {
    if (step === 1 && foldersEmpty)
      return
    if (step === 0 && client && client.modelDownload)
      client.modelDownload("start")
    if (step === 1)
      applyFolders()
    if (step === 2)
      applyCode()
    if (step === steps.length - 1) {
      finish()
      return
    }
    step += 1
    if (step === 1)
      Qt.callLater(requestEstimates)
  }

  function back() {
    if (step > 0 && step < stepCount - 1)
      step -= 1
  }

  function finish() {
    if (client && client.configSet) {
      client.configSet({
          "onboarded": true,
          "index_on_battery": root.indexOnBattery
        })
    }
    autostart.command = ["katniss-panel", "autostart", root.launchAtLogin ? "on" : "off"]
    autostart.running = true
    root.finished()
  }

  function applyFolders() {
    if (!client || !client.configSet)
      return
    var types = skippedTypesText.split(/[,\s]+/).filter(function (s) {
      return s.length > 0
    })
    // Indexing starts now (file names first; meaning once the model is in),
    // while the rest of the wizard is still open. `upstream/Sources/DigUpApp/Onboarding.swift:142`
    // Linux: helper/sync are gated on `onboarded` (engine.rs), so flip it here.
    client.configSet({
        "roots": selectedRoots(),
        "excluded_folders": skippedFolders.slice(),
        "excluded_types": types,
        "onboarded": true
      })
  }

  function applyCode() {
    if (!client || !client.configSet)
      return
    client.configSet({
        "code_roots": root.searchCode ? selectedCodeRoots() : []
      })
  }

  function expand(p) {
    var s = String(p || "")
    if (s === "~")
      return Theme.home
    if (s.indexOf("~/") === 0)
      return Theme.home + s.slice(1)
    return s
  }

  function loadCandidates() {
    var override = Quickshell.env("KATNISS_PANEL_ONBOARDING_LOCATIONS")
    if (override && override.length) {
      setFolderRows(override.split(":").filter(function (s) {
        return s.length > 0
      }))
      dirsReady = true
      return
    }
    dirsProc.running = true
  }

  function setFolderRows(paths) {
    var rows = []
    var seen = {}
    for (var i = 0; i < paths.length; i++) {
      var p = expand(paths[i])
      if (!p.length || seen[p])
        continue
      seen[p] = true
      rows.push({
                 "path": p,
                 "checked": true
               })
    }
    folderRows = rows
    if (root.step === 1)
      Qt.callLater(requestEstimates)
  }

  function selectedRoots() {
    var out = []
    for (var i = 0; i < folderRows.length; i++) {
      if (folderRows[i].checked)
        out.push(folderRows[i].path)
    }
    return out
  }

  function selectedCodeRoots() {
    var out = []
    for (var i = 0; i < codeRows.length; i++) {
      if (codeRows[i].checked)
        out.push(codeRows[i].path)
    }
    return out
  }

  function folderIndex(path) {
    for (var i = 0; i < folderRows.length; i++) {
      if (folderRows[i].path === path)
        return i
    }
    return -1
  }

  function toggleFolder(path) {
    var next = []
    for (var i = 0; i < folderRows.length; i++) {
      var row = folderRows[i]
      next.push({
                  "path": row.path,
                  "checked": row.path === path ? !row.checked : row.checked
                })
    }
    folderRows = next
  }

  function addFolder(path) {
    path = expand(path)
    if (!path.length)
      return
    folderNote = ""
    var idx = folderIndex(path)
    if (idx >= 0) {
      if (!folderRows[idx].checked)
        toggleFolder(path)
      else
        folderNote = "“" + basename(path) + "” is already in the list."
      return
    }
    for (var s = 0; s < skippedFolders.length; s++) {
      if (skippedFolders[s] === path) {
        unskipFolder(path)
        break
      }
    }
    var next = folderRows.slice()
    next.push({
                "path": path,
                "checked": true
              })
    folderRows = next
    requestEstimates()
  }

  function skipFolder(path) {
    path = expand(path)
    if (!path.length)
      return
    folderNote = ""
    var idx = folderIndex(path)
    if (idx >= 0) {
      if (folderRows[idx].checked)
        toggleFolder(path)
      return
    }
    for (var i = 0; i < skippedFolders.length; i++) {
      if (skippedFolders[i] === path)
        return
    }
    var skips = skippedFolders.slice()
    skips.push(path)
    skippedFolders = skips
    skipOpen = true
  }

  function unskipFolder(path) {
    var next = []
    for (var i = 0; i < skippedFolders.length; i++) {
      if (skippedFolders[i] !== path)
        next.push(skippedFolders[i])
    }
    skippedFolders = next
  }

  function toggleCodeFolder(path) {
    var next = []
    for (var i = 0; i < codeRows.length; i++) {
      var row = codeRows[i]
      next.push({
                  "path": row.path,
                  "checked": row.path === path ? !row.checked : row.checked
                })
    }
    codeRows = next
  }

  function addCodeFolder(path) {
    path = expand(path)
    if (!path.length)
      return
    for (var i = 0; i < codeRows.length; i++) {
      if (codeRows[i].path === path) {
        if (!codeRows[i].checked)
          toggleCodeFolder(path)
        return
      }
    }
    var next = codeRows.slice()
    next.push({
                "path": path,
                "checked": true
              })
    codeRows = next
  }

  function basename(p) {
    var s = String(p || "").replace(/\/+$/, "")
    var i = s.lastIndexOf("/")
    return i >= 0 ? s.slice(i + 1) : s
  }

  function requestEstimates() {
    if (!client || !client.estimate)
      return
    var paths = []
    for (var i = 0; i < folderRows.length; i++)
      paths.push(folderRows[i].path)
    if (paths.length)
      client.estimate(paths, false)
  }

  function applyEstimates(rows) {
    var next = Object.assign({}, estimates)
    for (var i = 0; i < rows.length; i++) {
      var row = rows[i]
      if (row && row.path)
        next[row.path] = row
    }
    estimates = next
  }

  function estimateLine(path) {
    var e = estimates[path]
    if (!e)
      return ""
    if (e.skips && e.skips.length && (!e.files || e.files === 0))
      return e.skips[0]
    var n = e.files || 0
    var secs = e.est_seconds || 0
    var kinds = kindPhrase(e.by_kind)
    var left = kinds.length ? kinds : (n === 1 ? "1 file" : n + " files")
    if (n === 0)
      return "Nothing to search here yet"
    return left + " · " + roughDuration(secs)
  }

  function kindPhrase(by) {
    if (!by)
      return ""
    var order = ["screenshot", "image", "pdf", "doc", "audio", "video"]
    var labels = {
      "screenshot": "screenshots",
      "image": "photos",
      "pdf": "PDFs",
      "doc": "documents",
      "audio": "audio",
      "video": "videos"
    }
    var parts = []
    for (var i = 0; i < order.length; i++) {
      var n = by[order[i]] || 0
      if (n > 0)
        parts.push(n + " " + labels[order[i]])
    }
    return parts.slice(0, 3).join(", ")
  }

  function roughDuration(seconds) {
    if (seconds < 1)
      return "under a second"
    if (seconds < 90)
      return "about " + Math.max(1, Math.round(seconds)) + " s"
    if (seconds < 3600)
      return "about " + Math.max(1, Math.round(seconds / 60)) + " min"
    return "about " + (seconds / 3600).toFixed(1) + " h"
  }

  function foldersSummary() {
    if (foldersEmpty)
      return "Choose at least one folder"
    var total = 0
    var pending = false
    for (var i = 0; i < folderRows.length; i++) {
      if (!folderRows[i].checked)
        continue
      var e = estimates[folderRows[i].path]
      if (!e)
        pending = true
      else
        total += e.est_seconds || 0
    }
    if (pending)
      return "Looking at your folders…"
    return "First pass: " + roughDuration(total)
  }

  function downloadLabel() {
    if (modelInfo.present)
      return "Model ready"
    if (modelInfo.downloading)
      return modelInfo.total > 0 ? "Downloading the model · " + Math.floor(100 * modelInfo.bytes / modelInfo.total) + " %" : "Downloading the model…"
    if (modelInfo.error)
      return "The model's download failed"
    return "Model not downloaded"
  }

  // ---- Phase 17.F: the panel's own tokens (design system: Katniss views → Onboarding). Five steps in the panel's
  // window; the body scrolls; the bottom band is the action bar: step dots and the step's status on the left (the
  // model download as a real progress bar), Back and the `accent` primary button with ↵ on the right.

  readonly property real modelProgress: modelInfo.total > 0 ? Math.max(0, Math.min(1, modelInfo.bytes / modelInfo.total)) : 0
  readonly property bool modelFailed: !!modelInfo.error && !modelInfo.downloading && !modelInfo.present
  readonly property int columnWidth: Math.min(Tokens.px(560), root.width - Tokens.px(64))

  // Opaque fill so the search field cannot show through.
  Rectangle {
    anchors.fill: parent
    color: Tokens.window
  }

  Item {
    id: body
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    anchors.bottom: footer.top

    // Welcome
    Flickable {
      id: welcomeFlick
      visible: root.step === 0
      anchors.fill: parent
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      contentWidth: width
      contentHeight: welcomeCol.implicitHeight + Tokens.px(48)
      ScrollBar.vertical: StepScrollBar {}

      Column {
        id: welcomeCol
        width: root.columnWidth
        x: (parent.width - width) / 2
        y: Tokens.px(32)
        spacing: 0

        Rectangle {
          width: Tokens.px(40)
          height: width
          radius: Tokens.radiusLg
          color: Tokens.surface2
          Icon {
            anchors.centerIn: parent
            name: "search"
            size: Tokens.rowIconSize
            color: Tokens.text
          }
        }
        StepTitle {
          width: parent.width
          topPadding: Tokens.space4
          title: "Katniss"
          subtitle: "Describe it. Dig it up."
        }
        Column {
          width: parent.width
          topPadding: Tokens.space5
          spacing: Tokens.space2
          FeatureRow {
            width: parent.width
            icon: "image"
            title: "Screenshots and photos"
            example: "“that payment error”, “the zebra”, “whiteboard from Tuesday”"
          }
          FeatureRow {
            width: parent.width
            icon: "file-text"
            title: "PDFs and documents"
            example: "“the clause about pets in the lease”, “flight receipt”"
          }
          FeatureRow {
            width: parent.width
            icon: "audio-lines"
            title: "Moments inside audio and video"
            example: "“where they talk about sleep”, “the part with the drums”"
          }
        }
        Item {
          width: 1
          height: Tokens.space5
        }
        PaneCallout {
          width: parent.width
          tone: "neutral"
          icon: "lock"
          text: "Everything is indexed and searched on this computer. Katniss downloads its model (865 MB) once; after that it works offline, and nothing you index leaves this machine."
        }
      }
    }

    // Folders. Only the list and the skip section scroll (`upstream/Sources/DigUpApp/Onboarding.swift:434`), so more
    // folders overflow instead of stretching the step.
    Item {
      visible: root.step === 1
      width: root.columnWidth
      x: (parent.width - width) / 2
      anchors.top: parent.top
      anchors.bottom: parent.bottom
      anchors.topMargin: Tokens.px(24)

      StepTitle {
        id: foldersTitle
        anchors.top: parent.top
        width: parent.width
        title: "What should Katniss search?"
        subtitle: "Pick folders, or add any other folder on this computer. You can change this anytime in Settings."
      }

      Flickable {
        id: foldersFlick
        anchors.top: foldersTitle.bottom
        anchors.topMargin: Tokens.space3
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Tokens.space2
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        contentWidth: width
        contentHeight: foldersList.implicitHeight
        ScrollBar.vertical: StepScrollBar {}

        Column {
          id: foldersList
          width: foldersFlick.width
          spacing: 0

          Repeater {
            model: root.folderRows
            delegate: FolderRow {
              required property var modelData
              width: parent.width
              path: modelData.path
              checked: modelData.checked
              busy: root.estimates[modelData.path] === undefined
              estimate: root.estimateLine(modelData.path)
              onToggled: root.toggleFolder(modelData.path)
            }
          }
          AddRow {
            width: parent.width
            label: "Add Folder…"
            onClicked: {
              picker.mode = "add"
              picker.running = true
            }
          }
          Text {
            visible: root.folderNote.length > 0
            width: parent.width
            leftPadding: 10
            text: root.folderNote
            color: Tokens.textSecondary
            wrapMode: Text.Wrap
            Component.onCompleted: Type.apply(this, Type.caption)
          }

          // Skip some folders or file types: a disclosure.
          Item {
            width: parent.width
            height: Tokens.rowHeight
            Row {
              x: 10
              anchors.verticalCenter: parent.verticalCenter
              spacing: 10
              Icon {
                anchors.verticalCenter: parent.verticalCenter
                name: root.skipOpen ? "chevron-down" : "chevron-right"
              }
              Text {
                anchors.verticalCenter: parent.verticalCenter
                text: "Skip some folders or file types"
                color: Tokens.textSecondary
                font.family: Type.sans
                font.pixelSize: Type.rowTitle.size
                font.weight: Type.rowTitle.weight
                font.features: Type.features
              }
            }
            MouseArea {
              anchors.fill: parent
              cursorShape: Qt.PointingHandCursor
              onClicked: root.skipOpen = !root.skipOpen
            }
          }

          Column {
            visible: root.skipOpen
            width: parent.width
            spacing: 0
            Repeater {
              model: root.skippedFolders
              delegate: Item {
                id: skipRow
                required property var modelData
                width: parent.width
                height: Tokens.rowHeight
                Icon {
                  id: skipIcon
                  x: 10
                  anchors.verticalCenter: parent.verticalCenter
                  name: "eye-off"
                }
                Text {
                  anchors.left: skipIcon.right
                  anchors.leftMargin: 10
                  anchors.right: unskip.left
                  anchors.rightMargin: 8
                  anchors.verticalCenter: parent.verticalCenter
                  text: skipRow.modelData
                  color: Tokens.text
                  elide: Text.ElideMiddle
                  Component.onCompleted: Type.apply(this, Type.code)
                }
                Icon {
                  id: unskip
                  anchors.right: parent.right
                  anchors.rightMargin: 10
                  anchors.verticalCenter: parent.verticalCenter
                  name: "x"
                  size: Tokens.px(14)
                  MouseArea {
                    anchors.fill: parent
                    anchors.margins: -6
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.unskipFolder(skipRow.modelData)
                  }
                }
              }
            }
            AddRow {
              width: parent.width
              label: "Skip a Folder…"
              onClicked: {
                picker.mode = "skip"
                picker.running = true
              }
            }
            Column {
              width: parent.width
              leftPadding: 10
              topPadding: Tokens.space2
              spacing: 6
              Text {
                text: "File types to skip"
                color: Tokens.textSecondary
                Component.onCompleted: Type.apply(this, Type.label)
              }
              Item {
                width: parent.width - 10
                height: Tokens.controlHeight
                Rectangle {
                  visible: typesField.activeFocus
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
                  border.color: typesField.activeFocus ? Tokens.focus : Tokens.borderStrong
                }
                TextInput {
                  id: typesField
                  anchors.left: parent.left
                  anchors.right: parent.right
                  anchors.leftMargin: 10
                  anchors.rightMargin: 10
                  anchors.verticalCenter: parent.verticalCenter
                  text: root.skippedTypesText
                  color: Tokens.text
                  selectionColor: Tokens.accentSoft
                  selectedTextColor: Tokens.text
                  font.family: Type.sans
                  font.pixelSize: Type.body.size
                  clip: true
                  onTextChanged: root.skippedTypesText = text
                }
                Text {
                  visible: typesField.text.length === 0
                  anchors.left: parent.left
                  anchors.leftMargin: 10
                  anchors.verticalCenter: parent.verticalCenter
                  text: "heic, txt"
                  color: Tokens.textTertiary
                  Component.onCompleted: Type.apply(this, Type.body)
                }
              }
              Text {
                width: parent.width - 10
                wrapMode: Text.Wrap
                text: "Code, keys, certificates, hidden folders and caches are always skipped."
                color: Tokens.textSecondary
                Component.onCompleted: Type.apply(this, Type.caption)
              }
            }
          }
          Text {
            width: parent.width
            leftPadding: 10
            topPadding: Tokens.space2
            wrapMode: Text.Wrap
            text: "Katniss only reads files: it never changes, moves or uploads them. Git repositories add their screenshots here; turn on code search next to index source."
            color: Tokens.textSecondary
            Component.onCompleted: Type.apply(this, Type.caption)
          }
        }
      }
    }

    // Code
    Item {
      visible: root.step === 2
      width: root.columnWidth
      x: (parent.width - width) / 2
      anchors.top: parent.top
      anchors.bottom: parent.bottom
      anchors.topMargin: Tokens.px(24)

      StepTitle {
        id: codeTitle
        anchors.top: parent.top
        width: parent.width
        title: "Search your code too?"
        subtitle: "Katniss can find code by what it does: type code: in the search, as in “code: retry with backoff”. It gets an index of its own and never shows up in other searches. You can turn it on later in Settings."
      }

      SwitchRow {
        id: codeSwitch
        anchors.top: codeTitle.bottom
        anchors.topMargin: Tokens.space4
        width: parent.width
        title: "Search my code"
        detail: "Off unless you turn it on."
        checked: root.searchCode
        onToggled: function (on) {
          root.searchCode = on
          if (on && root.codeRows.length === 0 && root.folderRows.length > 0) {
            var seed = []
            for (var i = 0; i < root.folderRows.length; i++) {
              if (root.folderRows[i].checked)
                seed.push({
                  "path": root.folderRows[i].path,
                  "checked": true
                })
            }
            root.codeRows = seed
          }
        }
      }

      Flickable {
        id: codeFlick
        visible: root.searchCode
        anchors.top: codeSwitch.bottom
        anchors.topMargin: Tokens.space2
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Tokens.space2
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        contentWidth: width
        contentHeight: codeList.implicitHeight
        ScrollBar.vertical: StepScrollBar {}

        Column {
          id: codeList
          width: codeFlick.width
          spacing: 0
          Repeater {
            model: root.codeRows
            delegate: FolderRow {
              required property var modelData
              width: parent.width
              path: modelData.path
              checked: modelData.checked
              estimate: "Code in this folder"
              onToggled: root.toggleCodeFolder(modelData.path)
            }
          }
          AddRow {
            width: parent.width
            label: "Add Folder…"
            onClicked: {
              picker.mode = "code"
              picker.running = true
            }
          }
          Text {
            width: parent.width
            leftPadding: 10
            topPadding: Tokens.space2
            wrapMode: Text.Wrap
            text: "Code search reads source files, notebooks and a repository's own docs. It skips what git ignores, vendored code, data files, and anything that looks like a key."
            color: Tokens.textSecondary
            Component.onCompleted: Type.apply(this, Type.caption)
          }
        }
      }
    }

    // Shortcut
    Flickable {
      id: shortcutFlick
      visible: root.step === 3
      anchors.fill: parent
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      contentWidth: width
      contentHeight: shortcutCol.implicitHeight + Tokens.px(48)
      ScrollBar.vertical: StepScrollBar {}
      Column {
        id: shortcutCol
        width: root.columnWidth
        x: (parent.width - width) / 2
        y: Tokens.px(24)
        spacing: 0

        StepTitle {
          width: parent.width
          title: "Open Katniss from anywhere"
          subtitle: "Press the shortcut in any app, describe what you're looking for, and press ↵. Click the shortcut to change it."
        }
        Item {
          width: 1
          height: Tokens.space4
        }
        HotkeyRecorder {
          width: Math.min(parent.width, Tokens.px(320))
          chord: (root.client && root.client.config && root.client.config.hotkey) ? root.client.config.hotkey : "SUPER + D"
          onCaptured: function (chord) {
            if (root.client && root.client.setHotkey)
              root.client.setHotkey(chord)
          }
          onRecordingChanged: if (!recording)
            root.forceActiveFocus()
        }
        Item {
          width: 1
          height: Tokens.space5
        }
        Text {
          text: "In the search"
          color: Tokens.textSecondary
          bottomPadding: Tokens.space2
          Component.onCompleted: Type.apply(this, Type.section)
        }
        Column {
          width: parent.width
          spacing: Tokens.space2
          KeyTip {
            caps: "↵"
            text: "Open the result"
          }
          KeyTip {
            caps: "ctrl ↵"
            text: "Show it in the file manager"
          }
          KeyTip {
            caps: "ctrl Y"
            text: "Quick Look"
          }
          KeyTip {
            caps: "ctrl K"
            text: "Everything else you can do with it"
          }
          KeyTip {
            caps: "esc"
            text: "Close"
          }
        }
      }
    }

    // Ready
    Flickable {
      id: readyFlick
      visible: root.step === 4
      anchors.fill: parent
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      contentWidth: width
      contentHeight: readyCol.implicitHeight + Tokens.px(48)
      ScrollBar.vertical: StepScrollBar {}
      Column {
        id: readyCol
        width: root.columnWidth
        x: (parent.width - width) / 2
        y: Tokens.px(24)
        spacing: 0

        Rectangle {
          width: Tokens.px(40)
          height: width
          radius: Tokens.radiusLg
          color: Tokens.successSoft
          Icon {
            anchors.centerIn: parent
            name: "check"
            size: Tokens.rowIconSize
            color: Tokens.success
          }
        }
        StepTitle {
          width: parent.width
          topPadding: Tokens.space4
          title: "You're all set"
          subtitle: root.modelInfo.present ? ("Katniss is ready to read your folders" + (root.foldersEmpty ? "." : ", newest files first. You can search right away; results fill in as it goes.")) : "Katniss starts reading your folders once the model has downloaded. Until then, search finds files by name."
        }
        Item {
          width: 1
          height: Tokens.space4
        }
        Column {
          width: parent.width
          spacing: Tokens.space2
          SwitchRow {
            width: parent.width
            title: "Open Katniss when you log in"
            detail: "So the shortcut always works."
            checked: root.launchAtLogin
            onToggled: function (on) {
              root.launchAtLogin = on
            }
          }
          SwitchRow {
            width: parent.width
            title: "Index on battery power"
            detail: "When it's off, a folder's first pass waits for a charger. New files always go in right away."
            checked: root.indexOnBattery
            onToggled: function (on) {
              root.indexOnBattery = on
            }
          }
        }
        Text {
          width: parent.width
          topPadding: Tokens.space4
          wrapMode: Text.Wrap
          text: "Katniss lives in the status bar, which shows how indexing is going."
          color: Tokens.textSecondary
          Component.onCompleted: Type.apply(this, Type.caption)
        }
      }
    }

    // The download failed (no network, a full disk): say so on every step after Welcome, with Try again.
    Rectangle {
      id: failure
      visible: root.step > 0 && root.modelFailed
      anchors.bottom: parent.bottom
      anchors.bottomMargin: Tokens.space3
      width: root.columnWidth
      x: (parent.width - width) / 2
      height: failRow.implicitHeight + Tokens.px(20)
      radius: Tokens.radiusSm
      color: Tokens.dangerSoft
      Icon {
        id: failIcon
        x: 12
        y: 12
        name: "circle-x"
        color: Tokens.danger
      }
      Item {
        id: failRow
        anchors.left: failIcon.right
        anchors.leftMargin: 10
        anchors.right: parent.right
        anchors.rightMargin: 10
        anchors.verticalCenter: parent.verticalCenter
        implicitHeight: Math.max(failText.implicitHeight, retryButton.height)
        Text {
          id: failText
          anchors.left: parent.left
          anchors.right: retryButton.left
          anchors.rightMargin: 12
          anchors.verticalCenter: parent.verticalCenter
          wrapMode: Text.Wrap
          text: "Couldn't download the model: " + String(root.modelInfo.error || "") + ". Search finds files by name until it's in."
          color: Tokens.text
          Component.onCompleted: Type.apply(this, Type.body)
        }
        StepButton {
          id: retryButton
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          label: "Try again"
          onClicked: root.client.modelDownload("start")
        }
      }
    }
  }

  // The bottom band, as the panel's action bar: step dots and status left, Back and the primary right.
  Item {
    id: footer
    z: 2
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    height: Tokens.actionBarHeight

    Rectangle {
      anchors.fill: parent
      color: Tokens.window
    }
    Rectangle {
      anchors.top: parent.top
      width: parent.width
      height: 1
      color: Tokens.border
    }

    Row {
      id: dots
      anchors.verticalCenter: parent.verticalCenter
      anchors.left: parent.left
      anchors.leftMargin: Tokens.space4
      spacing: 6
      Repeater {
        model: root.stepCount
        delegate: Rectangle {
          required property int index
          width: index === root.step ? 16 : 6
          height: 6
          radius: height / 2
          color: index === root.step ? Tokens.text : Tokens.borderStrong
          Behavior on width {
            NumberAnimation {
              duration: Motion.fast
              easing.type: Easing.Bezier
              easing.bezierCurve: Motion.easeStandard
            }
          }
        }
      }
    }

    Row {
      id: stateRow
      visible: root.step > 0
      anchors.verticalCenter: parent.verticalCenter
      anchors.left: dots.right
      anchors.leftMargin: Tokens.space4
      spacing: Tokens.space2
      // The model's download: a real bar while it runs.
      Rectangle {
        visible: root.step !== 1 && !!root.modelInfo.downloading
        anchors.verticalCenter: parent.verticalCenter
        width: Tokens.px(96)
        height: 4
        radius: height / 2
        color: Tokens.surface2
        Rectangle {
          width: parent.width * root.modelProgress
          height: parent.height
          radius: height / 2
          color: Tokens.accent
          Behavior on width {
            NumberAnimation {
              duration: Motion.base
            }
          }
        }
      }
      Text {
        id: stateLabel
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, footer.width - dots.width - buttons.width - Tokens.px(96) - 80)
        text: root.step === 1 ? root.foldersSummary() : root.downloadLabel()
        color: root.step !== 1 && root.modelFailed ? Tokens.danger : Tokens.textSecondary
        elide: Text.ElideRight
        Component.onCompleted: Type.apply(this, Type.caption)
      }
    }

    Row {
      id: buttons
      anchors.verticalCenter: parent.verticalCenter
      anchors.right: parent.right
      anchors.rightMargin: 6
      spacing: 4
      BarButton {
        visible: root.step > 0 && root.step < root.stepCount - 1
        label: "Back"
        keys: "esc"
        secondary: true
        onClicked: root.back()
      }
      Rectangle {
        visible: root.step > 0 && root.step < root.stepCount - 1
        anchors.verticalCenter: parent.verticalCenter
        width: 1
        height: Tokens.px(16)
        color: Tokens.border
      }
      BarButton {
        label: root.continueTitle
        keys: "↵"
        primary: true
        enabled: !(root.step === 1 && root.foldersEmpty)
        onClicked: root.next()
      }
    }
  }

  // An action bar button (`.tw-actionbar .btn`): 28 px, the label and its keycap. The step's primary is the screen's
  // one `accent` fill.
  component BarButton: Rectangle {
    id: bb
    property string label: ""
    property string keys: ""
    property bool primary: false
    property bool secondary: false
    signal clicked
    anchors.verticalCenter: parent ? parent.verticalCenter : undefined
    height: Tokens.px(28)
    width: bbRow.implicitWidth + 16
    radius: Tokens.radiusSm
    opacity: enabled ? 1 : 0.5
    color: bb.primary ? Tokens.accent : (bbMouse.containsMouse ? Tokens.surface2 : "transparent")
    readonly property color ink: bb.primary ? Tokens.textOnAccent : (bb.secondary ? Tokens.textSecondary : Tokens.text)
    Row {
      id: bbRow
      anchors.centerIn: parent
      spacing: 8
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: bb.label
        color: bb.ink
        font.family: Type.sans
        font.pixelSize: Type.label.size
        font.weight: bb.primary ? Font.DemiBold : Font.Medium
        font.features: Type.features
      }
      Keycap {
        anchors.verticalCenter: parent.verticalCenter
        label: bb.keys
        ink: bb.ink
        onFill: bb.primary
      }
    }
    MouseArea {
      id: bbMouse
      anchors.fill: parent
      hoverEnabled: true
      enabled: bb.enabled
      cursorShape: Qt.PointingHandCursor
      onClicked: bb.clicked()
    }
  }

  // A secondary button (component Button): 30 px, `surface2` with a `borderStrong` edge, 12 px semibold.
  component StepButton: Rectangle {
    id: sbtn
    property string label: ""
    signal clicked
    height: Tokens.controlHeight
    width: sbtnText.implicitWidth + 24
    radius: Tokens.radiusSm
    color: sbtnMouse.containsMouse ? Tokens.selected : Tokens.surface2
    border.width: 1
    border.color: Tokens.borderStrong
    Text {
      id: sbtnText
      anchors.centerIn: parent
      text: sbtn.label
      color: Tokens.text
      font.family: Type.sans
      font.pixelSize: Type.label.size
      font.weight: Font.DemiBold
      font.features: Type.features
    }
    MouseArea {
      id: sbtnMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: sbtn.clicked()
    }
  }

  // "Add folder…": a row with a plus, in `accentText`.
  component AddRow: Item {
    id: add
    property string label: ""
    signal clicked
    height: Tokens.rowHeight
    Rectangle {
      anchors.fill: parent
      radius: Tokens.radiusMd
      color: addMouse.containsMouse ? Tokens.surface2 : "transparent"
    }
    Icon {
      id: addIcon
      x: 10
      anchors.verticalCenter: parent.verticalCenter
      name: "plus"
      color: Tokens.accentText
    }
    Text {
      anchors.left: addIcon.right
      anchors.leftMargin: 10
      anchors.verticalCenter: parent.verticalCenter
      text: add.label
      color: Tokens.accentText
      font.family: Type.sans
      font.pixelSize: Type.rowTitle.size
      font.weight: Type.rowTitle.weight
      font.features: Type.features
    }
    MouseArea {
      id: addMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: add.clicked()
    }
  }

  component StepScrollBar: ScrollBar {
    id: bar
    policy: ScrollBar.AsNeeded
    visible: bar.size < 1
    implicitWidth: Tokens.px(8)
    padding: 2
    contentItem: Rectangle {
      implicitWidth: Tokens.px(4)
      radius: width / 2
      color: Tokens.borderStrong
      opacity: bar.active || bar.hovered ? 1 : 0.45
    }
    background: Item {}
  }

  component FeatureRow: Item {
    id: feat
    property string icon: "file-text"
    property string title: ""
    property string example: ""
    height: Tokens.px(48)

    Rectangle {
      id: featTile
      width: Tokens.px(32)
      height: width
      radius: Tokens.radiusMd
      color: Tokens.surface1
      anchors.verticalCenter: parent.verticalCenter
      Icon {
        anchors.centerIn: parent
        name: feat.icon
        color: Tokens.textSecondary
      }
    }
    Column {
      anchors.left: featTile.right
      anchors.leftMargin: Tokens.space3
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      spacing: 0
      Text {
        width: parent.width
        text: feat.title
        color: Tokens.text
        elide: Text.ElideRight
        font.family: Type.sans
        font.pixelSize: Type.rowTitle.size
        font.weight: Type.rowTitle.weight
        font.features: Type.features
        lineHeightMode: Text.FixedHeight
        lineHeight: Type.rowTitle.lineHeight
      }
      Text {
        width: parent.width
        text: feat.example
        color: Tokens.textSecondary
        elide: Text.ElideRight
        Component.onCompleted: Type.apply(this, Type.caption)
      }
    }
  }

  component StepTitle: Column {
    property string title: ""
    property string subtitle: ""
    spacing: 6
    Text {
      width: parent.width
      text: parent.title
      color: Tokens.text
      wrapMode: Text.Wrap
      Component.onCompleted: Type.apply(this, Type.titleLg)
    }
    Text {
      width: Math.min(parent.width, Tokens.px(64 * 7))
      text: parent.subtitle
      color: Tokens.textSecondary
      wrapMode: Text.Wrap
      Component.onCompleted: Type.apply(this, Type.body)
    }
  }

  // A setting that applies at once: its name and help, the Toggle on the right, on a `surface1` row.
  component SwitchRow: Rectangle {
    id: sw
    property string title: ""
    property string detail: ""
    property bool checked: false
    signal toggled(bool on)
    implicitHeight: Math.max(Tokens.px(48), swCol.implicitHeight + 20)
    radius: Tokens.radiusMd
    color: swMouse.containsMouse ? Tokens.surface2 : Tokens.surface1

    Column {
      id: swCol
      anchors.left: parent.left
      anchors.leftMargin: Tokens.space3
      anchors.right: knob.left
      anchors.rightMargin: Tokens.space4
      anchors.verticalCenter: parent.verticalCenter
      spacing: 2
      Text {
        width: parent.width
        text: sw.title
        color: Tokens.text
        wrapMode: Text.Wrap
        font.family: Type.sans
        font.pixelSize: Type.rowTitle.size
        font.weight: Type.rowTitle.weight
        font.features: Type.features
      }
      Text {
        width: parent.width
        text: sw.detail
        color: Tokens.textSecondary
        wrapMode: Text.Wrap
        Component.onCompleted: Type.apply(this, Type.caption)
      }
    }
    ToggleSwitch {
      id: knob
      anchors.right: parent.right
      anchors.rightMargin: Tokens.space3
      anchors.verticalCenter: parent.verticalCenter
      checked: sw.checked
    }
    MouseArea {
      id: swMouse
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: sw.toggled(!sw.checked)
    }
  }

  // A key and what it does.
  component KeyTip: Row {
    property string caps: ""
    property string text: ""
    spacing: Tokens.space3
    Item {
      width: Tokens.px(72)
      height: Tokens.keycapHeight
      Keycap {
        label: parent.parent.caps
      }
    }
    Text {
      anchors.verticalCenter: parent.verticalCenter
      text: parent.text
      color: Tokens.text
      Component.onCompleted: Type.apply(this, Type.body)
    }
  }

  Process {
    id: dirsProc
    property var acc: []
    command: ["sh", "-c", "for k in DESKTOP DOCUMENTS DOWNLOAD PICTURES VIDEOS MUSIC; do p=$(xdg-user-dir \"$k\" 2>/dev/null) || continue; [ -n \"$p\" ] && [ -d \"$p\" ] && printf '%s\\n' \"$p\"; done"]
    running: false
    stdout: SplitParser {
      onRead: function (line) {
        var p = String(line).replace(/^\s+|\s+$/g, "")
        if (!p.length)
          return
        var next = dirsProc.acc.slice()
        next.push(p)
        dirsProc.acc = next
      }
    }
    onExited: {
      var paths = dirsProc.acc.slice()
      dirsProc.acc = []
      if (paths.length === 0) {
        paths = [Theme.home + "/Desktop", Theme.home + "/Documents", Theme.home + "/Downloads", Theme.home + "/Pictures", Theme.home + "/Videos", Theme.home + "/Music"]
      }
      root.setFolderRows(paths)
      root.dirsReady = true
    }
  }

  Process {
    id: picker
    property string mode: "add"
    command: ["katniss-panel", "portal-pick-folder"]
    running: false
    stdout: SplitParser {
      onRead: function (line) {
        var p = String(line).replace(/^\s+|\s+$/g, "")
        if (!p.length)
          return
        if (picker.mode === "skip")
          root.skipFolder(p)
        else if (picker.mode === "code")
          root.addCodeFolder(p)
        else
          root.addFolder(p)
      }
    }
  }

  Process {
    id: autostart
    running: false
  }
}
