import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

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
    // Focus only when asked (A21.7): the console with its input line takes it on demand; Esc gives it back.
    WlrLayershell.keyboardFocus: view.consoleFocus ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None
    anchors.top: true
    margins.top: root.barHeight + 6
    // A fixed surface the size of the largest state: resizing a layer surface every spring frame
    // costs a configure round trip each time.
    implicitWidth: view.implicitWidth
    implicitHeight: view.implicitHeight
    mask: Region {
      item: view.pillItem
      Region {
        item: view.bubbleItem
      }
    }

    IslandView {
      id: view
      anchors.fill: parent
      activities: root.client.island || []
      micLevel: root.client.micLevel
      speechLevel: root.client.speechLevel
      micAt: root.client.micAt
      speechAt: root.client.speechAt
      onAction: function (activityId, actionId) {
        var b = root.buttonOf(activityId, actionId)
        root.client.islandAction(activityId, actionId)
        if (b && b.opens && b.opens.ext && b.opens.view_id)
          root.openView(b.opens)
        else if (actionId === "open" && view.voice && !view.consoled)
          // A click on her face: the whole conversation in the Assistant view (A17.5).
          root.openView({"ext": "katniss", "view_id": "assistant", "params": {"conversation": view.voice.conversation}})
      }
    }
  }
}
