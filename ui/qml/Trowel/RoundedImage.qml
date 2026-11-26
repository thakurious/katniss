import QtQuick
import Quickshell.Widgets

// An image with rounded corners (Phase 17.Q): row thumbnails at `radiusXs`, grid cells, previews and image blocks at
// `radiusMd`. The corners are cut per image by Quickshell's ClippingRectangle (a shader over this one item), never by a
// layer on a list or a Flickable (that draws the list's content shifted offscreen). `fit: false` crops the image to
// fill the item; `fit: true` fits it inside, and only the picture's own rectangle is rounded (aligned by
// `horizontalAlignment` / `verticalAlignment`, centred by default). A square theme (radius 0) gets square corners.
//
// Qt's software scene graph (the offscreen harness, `QT_QUICK_BACKEND=software`) runs no shaders, so there the image is
// drawn as before, square, rather than not at all.
Item {
  id: root
  property url source: ""
  property real radius: Tokens.radiusMd
  property bool fit: false
  property bool asynchronous: true
  property bool cache: true
  property size sourceSize: Qt.size(Math.max(1, Math.round(root.width)), Math.max(1, Math.round(root.height)))
  property int horizontalAlignment: Image.AlignHCenter
  property int verticalAlignment: Image.AlignVCenter
  readonly property alias status: img.status
  readonly property alias implicitImageWidth: img.implicitWidth
  readonly property alias implicitImageHeight: img.implicitHeight
  // The picture's rectangle inside the item (all of it when cropping).
  readonly property real paintedWidth: frame.width
  readonly property real paintedHeight: frame.height
  readonly property real paintedX: frame.x
  readonly property real paintedY: frame.y
  readonly property real ratio: img.implicitHeight > 0 ? img.implicitWidth / img.implicitHeight : 1
  // Whether the corners can be cut here (not on the software scene graph).
  readonly property bool rounds: root.GraphicsInfo.api !== GraphicsInfo.Software

  // Where the picture goes: the rounded frame, or a plain item of the same geometry.
  ClippingRectangle {
    id: frame
    visible: root.rounds && img.status === Image.Ready
    width: root.fit ? Math.round(Math.min(root.width, root.height * root.ratio)) : root.width
    height: root.fit ? Math.round(Math.min(root.height, root.width / root.ratio)) : root.height
    x: !root.fit ? 0 : (root.horizontalAlignment === Image.AlignLeft ? 0 : (root.horizontalAlignment === Image.AlignRight ? root.width - width : Math.round((root.width - width) / 2)))
    y: !root.fit ? 0 : (root.verticalAlignment === Image.AlignTop ? 0 : (root.verticalAlignment === Image.AlignBottom ? root.height - height : Math.round((root.height - height) / 2)))
    radius: Math.min(root.radius, width / 2, height / 2)
    color: "transparent"
  }
  Item {
    id: square
    visible: !root.rounds && img.status === Image.Ready
    x: frame.x
    y: frame.y
    width: frame.width
    height: frame.height
  }

  Image {
    id: img
    parent: root.rounds ? frame.contentItem : square
    anchors.fill: parent
    source: root.source
    sourceSize: root.sourceSize
    asynchronous: root.asynchronous
    cache: root.cache
    smooth: root.smooth
    fillMode: root.fit ? Image.Stretch : Image.PreserveAspectCrop
  }
}
