import QtQuick

// A row list that keeps the panel's selection in view (upstream ScrollViewReader scrollTo): the
// smallest scroll, with a group's header when its first row is picked.
ListView {
  id: root
  required property var panel
  clip: true
  cacheBuffer: 240

  function reveal(rowId) {
    for (var i = 0; i < root.count; i++) {
      if (root.model.get(i).rowId !== rowId)
        continue
      if (i > 0 && root.model.get(i - 1).rowType === "header")
        root.positionViewAtIndex(i - 1, ListView.Contain)
      root.positionViewAtIndex(i, ListView.Contain)
      return
    }
  }

  Connections {
    target: root.panel
    function onSelectionChanged() {
      if (!root.visible)
        return
      var id = root.panel.selection
      Qt.callLater(function () {
        root.reveal(id)
      })
    }
  }
}
