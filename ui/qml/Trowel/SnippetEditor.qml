import QtQuick
import QtQuick.Controls

// New / Edit snippet (05-views-trowel → Snippets, Form): the `form` layout. Full width, a field column of at most
// 520 px with labels above the fields: Name, Keyword (optional, mono), Text (several lines, mono) with the placeholder
// help as its field help. The submit is the action bar's primary (↵ in a one-line field, Ctrl ↵ anywhere, or a click
// on "Save"); the form draws no button. Tab moves between the fields, Esc goes back. The daemon checks the fields
// and says what's wrong (`error`).
Item {
  id: root
  property int snippetId: 0
  property string error: ""
  readonly property bool busy: nameField.activeFocus || keywordField.activeFocus || bodyArea.activeFocus
  signal save(var snippet)
  signal cancel

  function load(s) {
    root.snippetId = s && s.id ? s.id : 0
    nameField.text = s && s.name ? s.name : ""
    keywordField.text = s && s.keyword ? s.keyword : ""
    bodyArea.text = s && s.body ? s.body : ""
    root.error = ""
    nameField.forceActiveFocus()
  }

  function submit() {
    root.save({
      "id": root.snippetId,
      "name": nameField.text,
      "keyword": keywordField.text,
      "body": bodyArea.text
    })
  }

  // `line`: a one-line field, where a plain ↵ saves too.
  // The keys a field doesn't take that mean the same everywhere (Ctrl W, Ctrl K): KeyRouter.zoneKey.
  property var globalKey: null
  function keys(event, line) {
    var ctrl = event.modifiers & Qt.ControlModifier
    var enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
    if ((enter && (ctrl || line)) || (ctrl && event.key === Qt.Key_S)) {
      root.submit()
      event.accepted = true
    } else if (event.key === Qt.Key_Escape) {
      root.cancel()
      event.accepted = true
    } else if (root.globalKey && root.globalKey(event)) {
      event.accepted = true
    }
  }

  component FieldLabel: Row {
    property string text: ""
    property bool optional: false
    spacing: 6
    Text {
      text: parent.text
      color: Tokens.textSecondary
      font.family: Type.label.family
      font.pixelSize: Type.label.size
      font.weight: Type.label.weight
      font.features: Type.features
    }
    Text {
      visible: parent.optional
      text: "optional"
      color: Tokens.textTertiary
      font.family: Type.caption.family
      font.pixelSize: Type.caption.size
      font.features: Type.features
    }
  }

  component FieldHelp: Text {
    wrapMode: Text.WordWrap
    color: Tokens.textSecondary
    font.family: Type.caption.family
    font.pixelSize: Type.caption.size
    font.features: Type.features
    lineHeightMode: Text.FixedHeight
    lineHeight: Type.caption.lineHeight
  }

  Column {
    id: col
    x: Tokens.px(28)
    y: Tokens.px(20)
    width: Math.min(Tokens.px(520), root.width - Tokens.px(56))
    height: root.height - y - Tokens.px(20)
    spacing: Tokens.px(14)

    // The form's head (`.tw-form-head`): the title in 15/20 semibold, one line under it.
    Column {
      width: parent.width
      spacing: Tokens.px(4)
      Text {
        text: root.snippetId ? "Edit snippet" : "New snippet"
        color: Tokens.text
        font.family: Type.heading.family
        font.pixelSize: Type.heading.size
        font.weight: Type.heading.weight
        font.features: Type.features
      }
      FieldHelp {
        width: parent.width
        text: "Paste it from Snippets, or type its keyword in the search."
      }
    }

    PaneCallout {
      width: parent.width
      visible: root.error.length > 0
      tone: "danger"
      text: root.error
    }

    Column {
      width: parent.width
      spacing: Tokens.px(6)
      FieldLabel {
        text: "Name"
      }
      TextField {
        id: nameField
        width: parent.width
        height: Tokens.controlHeight
        leftPadding: 10
        rightPadding: 10
        topPadding: 0
        bottomPadding: 0
        verticalAlignment: TextInput.AlignVCenter
        placeholderText: "Email signature"
        color: Tokens.text
        placeholderTextColor: Tokens.textTertiary
        selectionColor: Tokens.accentSoft
        selectedTextColor: Tokens.text
        font.family: Type.sans
        font.features: Type.features
        font.pixelSize: Type.body.size
        selectByMouse: true
        background: BoxField {
          focused: nameField.activeFocus
        }
        KeyNavigation.tab: keywordField
        Keys.onPressed: function (event) {
          root.keys(event, true)
        }
      }
    }

    Column {
      width: parent.width
      spacing: Tokens.px(6)
      FieldLabel {
        text: "Keyword"
        optional: true
      }
      TextField {
        id: keywordField
        width: Math.min(parent.width, Tokens.px(220))
        height: Tokens.controlHeight
        leftPadding: 10
        rightPadding: 10
        topPadding: 0
        bottomPadding: 0
        verticalAlignment: TextInput.AlignVCenter
        placeholderText: ";sig"
        color: Tokens.text
        placeholderTextColor: Tokens.textTertiary
        selectionColor: Tokens.accentSoft
        selectedTextColor: Tokens.text
        font.family: Type.mono
        font.pixelSize: Type.code.size
        selectByMouse: true
        background: BoxField {
          focused: keywordField.activeFocus
        }
        KeyNavigation.tab: bodyArea
        KeyNavigation.backtab: nameField
        Keys.onPressed: function (event) {
          root.keys(event, true)
        }
      }
    }

    Column {
      id: textField
      width: parent.width
      spacing: Tokens.px(6)
      FieldLabel {
        id: textLabel
        text: "Text"
      }
      // The text box takes what the column has left, at least 76 px; it scrolls past that.
      Item {
        width: parent.width
        height: Math.max(Tokens.px(76), col.height - textField.y - textLabel.height - help.height - Tokens.px(12))
        BoxField {
          anchors.fill: parent
          focused: bodyArea.activeFocus
        }
        ScrollView {
          anchors.fill: parent
          anchors.margins: 1
          clip: true
          TextArea {
            id: bodyArea
            wrapMode: TextEdit.Wrap
            placeholderText: "Best regards"
            color: Tokens.text
            placeholderTextColor: Tokens.textTertiary
            selectionColor: Tokens.accentSoft
            selectedTextColor: Tokens.text
            font.family: Type.mono
            font.pixelSize: Type.code.size
            leftPadding: 9
            rightPadding: 9
            topPadding: 6
            bottomPadding: 6
            selectByMouse: true
            background: null
            KeyNavigation.backtab: keywordField
            KeyNavigation.tab: nameField
            Keys.onPressed: function (event) {
              root.keys(event, false)
            }
          }
        }
      }
      FieldHelp {
        id: help
        width: parent.width
        text: "{clipboard}, {date}, {time}, {date:%d %b} and {argument:name} are filled in when it pastes. Ctrl ↵ saves from here."
      }
    }
  }
}
