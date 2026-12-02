import QtQuick

// The way back through the panel's views (PHASE11-PLAN 11.1/11.2). A frame is a view the user came
// from: Esc or ⌫ on an empty field pops it. A view opened directly (a key binding, the bar, Ctrl+,
// from another view) starts with no frames, so Esc closes the panel; a view opened from the Island keeps the launcher home as
// its one frame.
QtObject {
  id: root
  property var frames: []
  readonly property int depth: root.frames.length

  function push(frame) {
    root.frames = root.frames.concat([frame])
  }

  function pop() {
    var f = root.frames.length ? root.frames[root.frames.length - 1] : null
    root.frames = root.frames.slice(0, -1)
    return f
  }

  function top() {
    return root.frames.length ? root.frames[root.frames.length - 1] : null
  }

  function clear() {
    root.frames = []
  }
}
