pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls

// Phase 17.B: the design system's SearchBar (component SearchBar, section Anatomy). 52 px: a back button when the
// view was pushed, the view's breadcrumb pill (icon + name), the query, one optional accessory (an activity word like
// "Indexing 42 %"), and the 2 px loading bar on the bottom hairline after 150 ms of loading.
Item {
  id: root
  property alias text: field.text
  property bool codeMode: false
  // The activity word on the right ("Indexing 42 %"): the search-bar accessory.
  property string countText: ""
  // Semantic search still running (kept for callers); any loading shows the bar.
  property bool hybridPending: false
  property bool loading: false
  // Her filament (A17.5): the Island's `voice` block while a view with `presence: "voice"` is open, and the levels.
  property var presence: null
  property real micLevel: 0
  property real speechLevel: 0
  property real micAt: 0
  property real speechAt: 0
  // The view the panel is inside ("Clipboard History"), shown as a pill before the text; `crumbIcon` is a Lucide name.
  property string crumb: ""
  property string crumbIcon: ""
  // A pushed view (Esc and ⌫ go back) shows the back button.
  property bool pushed: false
  // A form view hides the field: the crumb names the form and typing has nowhere to go.
  property bool fieldVisible: true
  property string placeholder: "Search apps, commands and files"
  // ext-ui-4: a view's own search accessory (a dropdown, a date, a status word) is parented here by the view
  // (ViewBase.searchAccessory); `accessoryWidth` is its width while it shows. It replaces the activity word.
  readonly property alias accessoryHost: accessoryHost
  property real accessoryWidth: 0
  signal accepted
  signal textEdited
  signal keyPressed(var event)
  signal backClicked
  implicitHeight: Tokens.searchBarHeight
  implicitWidth: Tokens.windowWidth

  function forceActiveFocus() {
    field.forceActiveFocus()
  }

  // Like Spotlight: the panel opens on the last query, selected, so typing replaces it.
  // `upstream/Sources/DigUpApp/SearchPanel.swift:106`.
  function selectAll() {
    field.selectAll()
  }

  // Ctrl+C copies the selected text, not the row, when the field has a selection.
  function hasSelectedText() {
    return String(field.selectedText || "").length > 0
  }

  function composing() {
    try {
      return String(field.preeditText || "").length > 0
    } catch (e) {
      return false
    }
  }

  // The panel's fill: a row scrolled just above the list can't show through (see ActionBar).
  Rectangle {
    anchors.fill: parent
    color: Tokens.window
  }

  Row {
    id: bar
    anchors.fill: parent
    anchors.leftMargin: Tokens.space4
    anchors.rightMargin: Tokens.space4
    spacing: 10

    Rectangle {
      id: back
      visible: root.pushed
      width: Tokens.px(24)
      height: width
      radius: Tokens.radiusSm
      anchors.verticalCenter: parent.verticalCenter
      color: backMouse.containsMouse ? Tokens.surface2 : Tokens.surface1
      Icon {
        anchors.centerIn: parent
        name: "chevron-left"
        color: Tokens.textSecondary
      }
      MouseArea {
        id: backMouse
        anchors.fill: parent
        hoverEnabled: true
        onClicked: root.backClicked()
      }
    }

    // Root search has no crumb: a magnifier (or the code-mode braces) leads the field instead.
    Icon {
      id: lead
      visible: root.crumb.length === 0
      anchors.verticalCenter: parent.verticalCenter
      name: root.codeMode ? "code" : "search"
      size: Tokens.rowIconSize
      color: Tokens.textSecondary
    }

    Rectangle {
      id: crumbPill
      visible: root.crumb.length > 0
      anchors.verticalCenter: parent.verticalCenter
      implicitWidth: crumbRow.implicitWidth + 16
      implicitHeight: Tokens.px(24)
      radius: Tokens.radiusSm
      color: Tokens.surface1
      Row {
        id: crumbRow
        anchors.centerIn: parent
        spacing: 6
        Icon {
          visible: root.crumbIcon.length > 0
          anchors.verticalCenter: parent.verticalCenter
          name: root.crumbIcon || "circle"
          size: Tokens.px(14)
          color: Tokens.textSecondary
        }
        Text {
          id: crumbLabel
          anchors.verticalCenter: parent.verticalCenter
          text: root.crumb
          color: Tokens.text
          Component.onCompleted: Type.apply(this, Type.label)
        }
      }
    }

    TextField {
      id: field
      visible: root.fieldVisible
      width: parent.width - (lead.visible ? lead.width + bar.spacing : 0) - (back.visible ? back.width + bar.spacing : 0) - (crumbPill.visible ? crumbPill.width + bar.spacing : 0) - (accessory.visible ? accessory.width + bar.spacing : 0) - (accessoryHost.visible ? accessoryHost.width + bar.spacing : 0)
      anchors.verticalCenter: parent.verticalCenter
      leftPadding: 0
      rightPadding: 0
      placeholderText: root.placeholder
      color: Tokens.text
      placeholderTextColor: Tokens.textTertiary
      selectionColor: Tokens.accentSoft
      selectedTextColor: Tokens.text
      background: Item {}
      font.family: Type.sans
      font.features: Type.features
      font.pixelSize: Type.query.size
      font.weight: Type.query.weight
      cursorDelegate: Rectangle {
        width: 1.5
        color: Tokens.accent
        visible: field.cursorVisible
      }
      onTextChanged: {
        if (!root.composing())
          root.textEdited()
      }
      onAccepted: root.accepted()
      Keys.onPressed: function (event) {
        root.keyPressed(event)
      }
    }

    // The search-bar accessory: one status word with its icon, right-aligned.
    Row {
      id: accessory
      visible: root.countText.length > 0 && root.accessoryWidth <= 0
      anchors.verticalCenter: parent.verticalCenter
      spacing: 6
      Icon {
        anchors.verticalCenter: parent.verticalCenter
        name: "refresh-cw"
        size: Tokens.px(14)
        color: Tokens.textTertiary
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        text: root.countText
        color: Tokens.textSecondary
        font.features: {
          "tnum": 1
        }
        Component.onCompleted: Type.apply(this, Type.caption)
      }
    }

    Item {
      id: accessoryHost
      visible: root.accessoryWidth > 0
      width: root.accessoryWidth
      height: parent.height
    }
  }

  // The hairline under the bar and, on it, the loading bar (after 150 ms, so quick answers never flash it).
  Rectangle {
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    height: 1
    color: Tokens.border
  }
  LoadingBar {
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    running: root.loading || root.hybridPending
  }
  VoiceFilament {
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    anchors.bottomMargin: -height / 2
    height: implicitHeight
    voice: root.presence
    micLevel: root.micLevel
    speechLevel: root.speechLevel
    micAt: root.micAt
    speechAt: root.speechAt
  }
}
