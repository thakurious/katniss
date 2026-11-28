import QtQuick
import "KeyLockModel.js" as KeyLockModel

// The Lock Keyboard detail (05-views-panel → Lock keyboard): what ↵ locks and for how long, an info callout saying
// what stops working and how to unlock early, and how to ask for another duration.
Item {
  id: root
  property var row: null

  DetailFrame {
    anchors.fill: parent
    visible: !!root.row
    swapKey: root.row ? root.row.rowId : ""

    DetailHead {
      width: parent.width
      title: root.row ? "Lock for " + KeyLockModel.label(root.row.seconds) : ""
      subtitle: "Every keyboard, so you can wipe it"
    }

    PaneCallout {
      width: parent.width
      tone: "info"
      title: "Every key is ignored until the countdown ends"
      text: "Shortcuts stop too, Katniss's included. The countdown shows at the top of the screen; click Unlock there to end it early. The mouse, touchpad and power button keep working."
    }

    Text {
      width: parent.width
      wrapMode: Text.Wrap
      text: "Type a duration that isn't listed, like 45 or 3m (up to 30 minutes)."
      color: Tokens.textSecondary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: Type.features
    }
  }
}
