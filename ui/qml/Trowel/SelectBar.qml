import QtQuick

// Phase 17.C: the design system marks selection with the neutral `selected` fill only (no accent rail). Kept as an
// empty item so older callers still load.
Item {
  property bool on: false
  width: 0
  height: 0
  visible: false
}
