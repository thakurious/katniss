import QtQuick

// Phase 17.F: a view's empty state with its own icon (component EmptyState), where ViewBase's would draw the generic
// one. The view sets `showEmpty: false` and puts this in `overlayData`; it reads the view's `emptyTitle` and
// `emptyDetail` and shows when the list is empty.
EmptyState {
  id: root
  property var host: null
  visible: !!root.host && root.host.model !== null && root.host.model.count === 0 && !root.host.calcShown && root.host.emptyTitle.length > 0
  anchors.centerIn: parent
  width: parent ? parent.width - 48 : 0
  title: root.host ? root.host.emptyTitle : ""
  detail: root.host ? root.host.emptyDetail : ""
}
