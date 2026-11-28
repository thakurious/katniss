import QtQuick

// Phase 17.B (component Toast): feedback in the action bar's status slot, not floating over content. Styles:
// progress (spinner, stays until replaced), success (check, 2 s), failure (cross, 6 s), neutral (2 s). One button
// (Undo, Ctrl+Z) keeps it 6 s and sends the extension `ext_action` with row_id "toast". A later toast replaces it; one
// with the same `toastId` (protocol v5 `ext_toast.toast_id`) while it shows updates it in place: only the words and the
// icon change (progress → success), the toast itself never blinks.
Item {
  id: root
  readonly property alias text: label.text
  property var action: null
  property string ext: ""
  property string style: "neutral"
  readonly property bool hasAction: root.action !== null && root.shown
  property bool shown: false
  // Protocol v5: the extension's id for this toast, and whether the last show updated the visible one in place.
  property string toastId: ""
  property bool inPlace: false
  signal actionTriggered(string ext, string actionId)
  visible: opacity > 0
  opacity: shown ? 1 : 0
  implicitWidth: row.implicitWidth
  implicitHeight: Tokens.px(20)

  Behavior on opacity {
    NumberAnimation {
      duration: root.shown ? Motion.base : Motion.fast
      easing.type: Easing.Bezier
      easing.bezierCurve: root.shown ? Motion.easeOut : Motion.easeIn
    }
  }

  // Built-in toasts carry no style: it is read from the words (an extension may send `style`).
  function guessStyle(text) {
    var t = String(text || "")
    if (/^(Couldn['’]t|Can['’]t|Not |Katniss won['’]t|Failed|No )/.test(t))
      return "failure"
    if (/(…|\.\.\.)$/.test(t))
      return "progress"
    if (/^(Copied|Pinned|Unpinned|Removed|Deleted|Saved|Exported|Imported|Turned|Marked|Added|Sent|Done|Restarting|History cleared|Capturing|Paused|Grouped|Every)/.test(t))
      return "success"
    return "neutral"
  }

  function show(text, action, ext, style, ttlMs, id) {
    var same = root.shown && !!id && id === root.toastId
    root.inPlace = same
    root.toastId = id || ""
    // The same toast only crossfades its words.
    if (same)
      swap.restart()
    label.text = text
    root.action = action && action.id && action.label ? action : null
    root.ext = ext || ""
    root.style = style && /^(progress|success|failure|neutral)$/.test(style) ? style : root.guessStyle(text)
    var hold = ttlMs > 0 ? ttlMs : (root.style === "progress" ? 0 : (root.action || root.style === "failure" ? 6000 : 2000))
    root.shown = true
    holdTimer.stop()
    if (hold > 0) {
      holdTimer.interval = hold
      holdTimer.start()
    }
  }
  function hide() {
    root.shown = false
    root.action = null
  }
  // The key a toast's button claims (Ctrl+Z); true when it ran.
  function triggerKey(name) {
    if (!root.hasAction || !root.action.keys || root.action.keys !== name)
      return false
    root.run()
    return true
  }
  function run() {
    if (!root.action)
      return
    root.actionTriggered(root.ext, root.action.id)
    root.hide()
  }

  Row {
    id: row
    anchors.verticalCenter: parent.verticalCenter
    spacing: 8

    Item {
      width: Tokens.iconSize
      height: Tokens.iconSize
      anchors.verticalCenter: parent.verticalCenter
      Spinner {
        anchors.centerIn: parent
        visible: root.style === "progress"
        running: visible && root.shown
      }
      Icon {
        anchors.centerIn: parent
        visible: root.style !== "progress"
        name: root.style === "success" ? "check" : (root.style === "failure" ? "x" : "info")
        color: root.style === "success" ? Tokens.success : (root.style === "failure" ? Tokens.danger : Tokens.textSecondary)
      }
    }
    Text {
      id: label
      anchors.verticalCenter: parent.verticalCenter
      width: Math.min(implicitWidth, root.parent ? root.parent.width * 0.6 : implicitWidth)
      elide: Text.ElideRight
      color: Tokens.text
      Component.onCompleted: Type.apply(this, Type.label)
    }
    Row {
      id: actionRow
      visible: root.action !== null
      anchors.verticalCenter: parent.verticalCenter
      spacing: 6
      Keycap {
        visible: root.action !== null && !!root.action.keys
        anchors.verticalCenter: parent.verticalCenter
        label: root.action && root.action.keys === "ctrl+z" ? "ctrl Z" : ""
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: root.action ? root.action.label : ""
        color: Tokens.accentText
        Component.onCompleted: Type.apply(this, Type.label)
      }
    }
  }
  MouseArea {
    anchors.fill: row
    enabled: root.action !== null
    cursorShape: Qt.PointingHandCursor
    onClicked: root.run()
  }
  // The in-place update: the words dip and come back (60 ms), the icon swaps under it.
  SequentialAnimation {
    id: swap
    NumberAnimation {
      target: label
      property: "opacity"
      from: 0.35
      to: 1
      duration: Motion.reduceMotion ? 0 : Motion.fast
    }
  }
  Timer {
    id: holdTimer
    onTriggered: root.hide()
  }
}
