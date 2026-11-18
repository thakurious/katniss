import QtQuick
import QtQuick.Controls
import "ExtModel.js" as ExtModel

// An extension's form preview (EXTENSIONS.md): text, multiline, date and choice fields. Tab moves
// between them, Ctrl+↵ submits, Esc gives the keys back to the list without discarding the draft.
// A date field takes `fri`, `tomorrow`, `+3d` or `2026-11-21` and shows the day it means.
Item {
  id: root
  // {fields: [{id, label, kind, value?, options?, required?}], submit: {id, label}}
  property var form: ({})
  property string error: ""
  readonly property var fields: root.form.fields || []
  property var entered: ({})
  signal submit(string actionId, var values)
  signal escaped

  onFormChanged: {
    root.entered = ({})
    root.error = ""
  }

  function set(id, value) {
    var e = root.entered
    e[id] = value
    root.entered = e
    root.entered = Object.assign({}, e)
  }

  function send() {
    var r = ExtModel.formValues(root.fields, root.entered, new Date())
    if (r.missing.length) {
      root.error = "Fill in " + r.missing
      return
    }
    root.error = ""
    root.submit((root.form.submit && root.form.submit.id) || "save", r.values)
  }

  function focusFirst() {
    if (fieldList.count > 0 && fieldList.itemAt(0))
      fieldList.itemAt(0).focusInput()
  }

  function keys(event) {
    var ctrl = event.modifiers & Qt.ControlModifier
    if (ctrl && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
      root.send()
      event.accepted = true
    } else if (event.key === Qt.Key_Escape) {
      root.escaped()
      event.accepted = true
    }
  }

  Flickable {
    anchors.fill: parent
    anchors.margins: 18
    contentHeight: col.implicitHeight
    clip: true
    Column {
      id: col
      width: parent.width
      spacing: 12

      Repeater {
        id: fieldList
        model: root.fields
        delegate: Column {
          id: cell
          required property var modelData
          required property int index
          width: col.width
          spacing: 3
          function focusInput() {
            input.forceActiveFocus()
          }
          readonly property string value: root.entered[modelData.id] !== undefined ? root.entered[modelData.id] : (modelData.value !== undefined ? String(modelData.value) : "")
          Text {
            text: cell.modelData.label || cell.modelData.id
            color: Theme.secondary
            font.pixelSize: Theme.captionSize
          }
          // One input item per kind; the others stay out of the way.
          Item {
            id: input
            width: parent.width
            height: kind === "multiline" ? 90 : (kind === "choice" ? choiceRow.height : 30)
            readonly property string kind: cell.modelData.kind || "text"
            function forceActiveFocus() {
              if (kind === "multiline")
                area.forceActiveFocus()
              else if (kind !== "choice")
                line.forceActiveFocus()
              else
                choiceRow.forceActiveFocus()
            }
            TextField {
              id: line
              visible: input.kind === "text" || input.kind === "date"
              width: parent.width
              text: cell.value
              placeholderText: input.kind === "date" ? "fri, tomorrow, +3d or 2026-11-21" : ""
              color: Theme.foreground
              font.family: Theme.fontFamily
              background: Rectangle {
                radius: 6
                color: Theme.keycapFill
                border.width: line.activeFocus ? 2 : 1
                border.color: line.activeFocus ? Theme.accent : Theme.hairline
              }
              onTextEdited: root.set(cell.modelData.id, text)
              Keys.onPressed: function (event) {
                root.keys(event)
              }
            }
            ScrollView {
              visible: input.kind === "multiline"
              width: parent.width
              height: 90
              TextArea {
                id: area
                text: cell.value
                wrapMode: TextEdit.Wrap
                color: Theme.foreground
                font.family: Theme.fontFamily
                background: Rectangle {
                  radius: 6
                  color: Theme.keycapFill
                  border.width: area.activeFocus ? 2 : 1
                  border.color: area.activeFocus ? Theme.accent : Theme.hairline
                }
                onTextChanged: if (activeFocus) root.set(cell.modelData.id, text)
                Keys.onPressed: function (event) {
                  root.keys(event)
                }
              }
            }
            Flow {
              id: choiceRow
              visible: input.kind === "choice"
              width: parent.width
              spacing: 6
              activeFocusOnTab: true
              Keys.onPressed: function (event) {
                root.keys(event)
                var opts = cell.modelData.options || []
                var at = -1
                for (var i = 0; i < opts.length; i++)
                  if (String(opts[i].id !== undefined ? opts[i].id : opts[i]) === cell.value)
                    at = i
                if (event.key === Qt.Key_Right && at < opts.length - 1)
                  root.set(cell.modelData.id, String(opts[at + 1].id !== undefined ? opts[at + 1].id : opts[at + 1]))
                else if (event.key === Qt.Key_Left && at > 0)
                  root.set(cell.modelData.id, String(opts[at - 1].id !== undefined ? opts[at - 1].id : opts[at - 1]))
              }
              Repeater {
                model: cell.modelData.options || []
                delegate: Rectangle {
                  id: opt
                  required property var modelData
                  readonly property string optId: String(modelData.id !== undefined ? modelData.id : modelData)
                  implicitHeight: 24
                  implicitWidth: optLabel.implicitWidth + 16
                  radius: 12
                  color: cell.value === optId ? Theme.selectedFill : Theme.keycapFill
                  border.width: choiceRow.activeFocus && cell.value === optId ? 2 : 0
                  border.color: Theme.accent
                  Text {
                    id: optLabel
                    anchors.centerIn: parent
                    text: opt.modelData.label !== undefined ? opt.modelData.label : opt.optId
                    color: Theme.foreground
                    font.pixelSize: Theme.captionSize
                  }
                  MouseArea {
                    anchors.fill: parent
                    onClicked: {
                      root.set(cell.modelData.id, opt.optId)
                      choiceRow.forceActiveFocus()
                    }
                  }
                }
              }
            }
          }
          // The day a date field means.
          Text {
            visible: input.kind === "date" && cell.value.length > 0
            readonly property var parsed: ExtModel.parseDate(cell.value, new Date())
            text: parsed ? parsed.label + " · " + parsed.iso : "Not a date"
            color: parsed ? Theme.secondary : Theme.urgentText
            font.pixelSize: Theme.captionSize
          }
        }
      }

      Text {
        visible: root.error.length > 0
        text: root.error
        color: Theme.urgentText
        font.pixelSize: Theme.captionSize
      }

      Rectangle {
        implicitHeight: 28
        implicitWidth: submitLabel.implicitWidth + 28
        radius: 8
        color: Theme.selectedFill
        Text {
          id: submitLabel
          anchors.centerIn: parent
          text: (root.form.submit && root.form.submit.label) || "Save"
          color: Theme.foreground
          font.family: Theme.fontFamily
          font.pixelSize: Theme.rowTitleSize
        }
        MouseArea {
          anchors.fill: parent
          onClicked: root.send()
        }
      }
      Text {
        text: "ctrl ↵ saves · tab next field · esc back to the list"
        color: Theme.secondary
        font.pixelSize: Theme.captionSize
      }
    }
  }
}
