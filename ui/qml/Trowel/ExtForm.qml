import QtQuick
import QtQuick.Controls
import "ExtModel.js" as ExtModel

// An extension's form preview (EXTENSIONS.md): text, multiline, date, choice and tags fields.
//   ↵ saves from any single-line field (Ctrl+↵ from the notes box, where ↵ is a new line),
//   Tab moves between fields, Esc gives the keys back to the list without discarding the draft.
// A date field takes `fri`, `tomorrow`, `+3d`, `next week`, `12 dec` or `2026-11-21`, shows the day it
// means, and opens a calendar on ↓ (arrows move the day, PgUp/PgDn the month, ↵ picks, t/m/w/x are
// today / tomorrow / next week / no date). A choice with more than eight options is searchable: type
// to filter, ↑↓ to choose, ↵ to take it. A tags field is a list of names: type to search the saved ones
// (↑↓, ↵ takes one, a name that isn't saved is offered as "Add …"), `,` adds what was typed, ⌫ on an empty
// box takes the last name off, and ↵ on an empty box saves the form.
FocusScope {
  id: root
  // {fields: [{id, label, kind, value?, options?, required?}], submit: {id, label}}
  property var form: ({})
  property string error: ""
  readonly property var fields: root.form.fields || []
  property var entered: ({})
  // The date field whose calendar is open, and the day the calendar's cursor is on.
  property string pickerFor: ""
  property string pickerDay: ""
  // The searchable choice that is open, and the highlighted row in its list.
  property string selectFor: ""
  property int selectAt: 0
  signal submit(string actionId, var values)
  signal escaped

  onFormChanged: {
    root.entered = ({})
    root.error = ""
    root.pickerFor = ""
    root.selectFor = ""
  }

  function todayIso() {
    return ExtModel.iso(new Date())
  }

  function set(id, value) {
    var e = root.entered
    e[id] = value
    root.entered = Object.assign({}, e)
  }

  // The names a tags field holds now.
  function tagsValue(field) {
    return ExtModel.tagsOf(field, root.entered)
  }

  function valueOf(field) {
    var id = field.id
    return root.entered[id] !== undefined ? String(root.entered[id]) : (field.value !== undefined ? String(field.value) : "")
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

  // ↵ saves, Esc leaves; the notes box keeps ↵ for new lines and saves on Ctrl+↵.
  function keys(event, multiline) {
    var ctrl = event.modifiers & Qt.ControlModifier
    var enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
    if (enter && (ctrl || !multiline)) {
      root.send()
      event.accepted = true
    } else if (event.key === Qt.Key_Escape) {
      root.escaped()
      event.accepted = true
    }
  }

  function openPicker(id, text) {
    var p = ExtModel.parseDate(text, new Date())
    root.selectFor = ""
    root.pickerDay = p ? p.iso : root.todayIso()
    root.pickerFor = id
  }

  // Keys while a calendar is open; true when handled.
  function pickerKey(event, setText) {
    var k = event.key
    var move = 0
    var months = 0
    if (k === Qt.Key_Left)
      move = -1
    else if (k === Qt.Key_Right)
      move = 1
    else if (k === Qt.Key_Up)
      move = -7
    else if (k === Qt.Key_Down)
      move = 7
    else if (k === Qt.Key_PageUp)
      months = -1
    else if (k === Qt.Key_PageDown)
      months = 1
    if (move !== 0 || months !== 0) {
      root.pickerDay = months !== 0 ? ExtModel.shiftMonth(root.pickerDay, months) : ExtModel.shiftDay(root.pickerDay, move)
      return true
    }
    if (k === Qt.Key_Return || k === Qt.Key_Enter) {
      setText(root.pickerDay)
      root.pickerFor = ""
      return true
    }
    if (k === Qt.Key_Escape) {
      root.pickerFor = ""
      return true
    }
    var quick = {
      "t": "today",
      "m": "tomorrow",
      "w": "next week"
    }[event.text]
    if (quick) {
      setText(ExtModel.parseDate(quick, new Date()).iso)
      root.pickerFor = ""
      return true
    }
    if (event.text === "x") {
      setText("")
      root.pickerFor = ""
      return true
    }
    return false
  }

  Flickable {
    anchors.fill: parent
    anchors.margins: 18
    contentHeight: col.implicitHeight
    clip: true
    Column {
      id: col
      width: parent.width
      spacing: 9

      Repeater {
        id: fieldList
        model: root.fields
        delegate: Column {
          id: cell
          required property var modelData
          required property int index
          width: col.width
          spacing: 4
          readonly property string kind: modelData.kind || "text"
          readonly property var options: modelData.options || []
          readonly property bool searchable: kind === "choice" && options.length > 8
          readonly property string value: root.valueOf(modelData)
          readonly property var tags: kind === "tags" ? root.tagsValue(modelData) : []
          function focusInput() {
            if (kind === "tags")
              tagInput.forceActiveFocus()
            else if (kind === "multiline")
              area.forceActiveFocus()
            else if (kind === "choice" && !searchable)
              choiceRow.forceActiveFocus()
            else
              line.forceActiveFocus()
          }
          Text {
            text: cell.modelData.label || cell.modelData.id
            color: Theme.secondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.captionSize
            font.weight: Font.Medium
          }

          // A list of names: chosen ones as capsules, then the box that searches the saved ones.
          Rectangle {
            id: tagBox
            visible: cell.kind === "tags"
            width: parent.width
            height: tagFlow.implicitHeight + 12
            radius: Theme.radiusM + 1
            color: Theme.keycapFill
            border.width: tagInput.activeFocus ? 2 : Theme.hairlineWidth()
            border.color: tagInput.activeFocus ? Theme.accent : Theme.hairline
            MouseArea {
              anchors.fill: parent
              onClicked: tagInput.forceActiveFocus()
            }
            Flow {
              id: tagFlow
              x: 8
              y: 6
              width: parent.width - 16
              spacing: 6
              Repeater {
                model: cell.tags
                delegate: Rectangle {
                  id: tagChip
                  required property string modelData
                  height: 24
                  width: chipLabel.implicitWidth + 32
                  radius: 12
                  color: Theme.selectedFill
                  Text {
                    id: chipLabel
                    x: 10
                    anchors.verticalCenter: parent.verticalCenter
                    text: tagChip.modelData
                    color: Theme.foreground
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.captionSize
                    font.weight: Font.Medium
                  }
                  Text {
                    anchors.right: parent.right
                    anchors.rightMargin: 9
                    anchors.verticalCenter: parent.verticalCenter
                    text: "×"
                    color: chipX.containsMouse ? Theme.urgentText : Theme.secondary
                    font.pixelSize: Theme.rowTitleSize
                    MouseArea {
                      id: chipX
                      anchors.fill: parent
                      anchors.margins: -5
                      hoverEnabled: true
                      cursorShape: Qt.PointingHandCursor
                      onClicked: {
                        root.set(cell.modelData.id, ExtModel.removeTag(cell.tags, tagChip.modelData))
                        tagInput.forceActiveFocus()
                      }
                    }
                  }
                }
              }
              TextField {
                id: tagInput
                width: 170
                height: 24
                leftPadding: 2
                topPadding: 0
                bottomPadding: 0
                placeholderText: cell.tags.length ? "Add another name" : "Type a name to search or add"
                color: Theme.foreground
                placeholderTextColor: Theme.secondary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.rowTitleSize
                background: null
                property int at: 0
                readonly property var shown: ExtModel.tagSuggestions(cell.options, tagInput.text, cell.tags, 6)
                function take(item) {
                  root.set(cell.modelData.id, ExtModel.addTag(cell.tags, item.name))
                  tagInput.text = ""
                  tagInput.at = 0
                }
                onTextEdited: tagInput.at = 0
                Keys.onPressed: function (event) {
                  var enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                  if (event.key === Qt.Key_Down) {
                    tagInput.at = Math.min(tagInput.at + 1, tagInput.shown.length - 1)
                    event.accepted = true
                  } else if (event.key === Qt.Key_Up) {
                    tagInput.at = Math.max(tagInput.at - 1, 0)
                    event.accepted = true
                  } else if (enter && tagInput.text.trim().length && tagInput.shown.length) {
                    tagInput.take(tagInput.shown[Math.min(tagInput.at, tagInput.shown.length - 1)])
                    event.accepted = true
                  } else if (event.text === ",") {
                    if (tagInput.text.trim().length)
                      root.set(cell.modelData.id, ExtModel.addTag(cell.tags, tagInput.text))
                    tagInput.text = ""
                    event.accepted = true
                  } else if (event.key === Qt.Key_Backspace && tagInput.text.length === 0 && cell.tags.length) {
                    root.set(cell.modelData.id, cell.tags.slice(0, cell.tags.length - 1))
                    event.accepted = true
                  } else {
                    // ↵ on an empty box saves; Esc gives the keys back.
                    root.keys(event, false)
                  }
                }
              }
            }
          }

          // The saved names that match what is typed.
          Column {
            id: tagList
            visible: cell.kind === "tags" && tagInput.activeFocus && tagInput.shown.length > 0
            width: parent.width
            spacing: 2
            Repeater {
              model: tagInput.shown
              delegate: Rectangle {
                id: tagRow
                required property var modelData
                required property int index
                width: tagList.width
                height: 28
                radius: 7
                color: index === tagInput.at ? Theme.selectedFill : (tagMouse.containsMouse ? Theme.hoverFill : "transparent")
                Text {
                  anchors.left: parent.left
                  anchors.leftMargin: 10
                  anchors.verticalCenter: parent.verticalCenter
                  text: tagRow.modelData.label
                  color: tagRow.modelData.isNew ? Theme.accentText : Theme.foreground
                  font.family: Theme.fontFamily
                  font.pixelSize: Theme.rowTitleSize
                }
                Text {
                  visible: index === tagInput.at
                  anchors.right: parent.right
                  anchors.rightMargin: 10
                  anchors.verticalCenter: parent.verticalCenter
                  text: "↵"
                  color: Theme.secondary
                  font.family: Theme.fontFamily
                  font.pixelSize: Theme.captionSize
                }
                MouseArea {
                  id: tagMouse
                  anchors.fill: parent
                  hoverEnabled: true
                  onClicked: {
                    tagInput.take(tagRow.modelData)
                    tagInput.forceActiveFocus()
                  }
                }
              }
            }
          }
          Text {
            visible: cell.kind === "tags" && !tagInput.activeFocus
            text: cell.options.length ? cell.options.length + " saved · type to search, new names are saved for next time" : "New names are saved for next time"
            color: Theme.secondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.groupSize
          }

          // Text, date and the searchable choice share one line edit.
          TextField {
            id: line
            visible: cell.kind === "text" || cell.kind === "date" || cell.searchable
            width: parent.width
            height: 30
            leftPadding: 11
            rightPadding: cell.kind === "date" || cell.searchable ? 34 : 11
            // A searchable choice shows its chosen label until it is typed into.
            text: cell.searchable ? (root.selectFor === cell.modelData.id ? line.text : ExtModel.optionLabel(cell.options, cell.value)) : cell.value
            placeholderText: cell.kind === "date" ? "fri, tomorrow, +3d, 12 dec or 2026-11-21" : (cell.searchable ? "Type to search" : "")
            color: Theme.foreground
            placeholderTextColor: Theme.secondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.rowTitleSize
            selectByMouse: true
            background: Rectangle {
              radius: Theme.radiusM + 1
              color: Theme.keycapFill
              border.width: line.activeFocus ? 2 : Theme.hairlineWidth()
              border.color: line.activeFocus ? Theme.accent : Theme.hairline
            }
            function setText(t) {
              line.text = t
              root.set(cell.modelData.id, t)
            }
            onActiveFocusChanged: {
              if (cell.searchable && activeFocus) {
                root.selectFor = cell.modelData.id
                root.selectAt = 0
                line.text = ""
              } else if (cell.searchable && root.selectFor === cell.modelData.id) {
                root.selectFor = ""
              }
            }
            onTextEdited: {
              if (cell.searchable) {
                root.selectAt = 0
                return
              }
              root.set(cell.modelData.id, text)
            }
            Keys.onPressed: function (event) {
              if (cell.kind === "date") {
                if (root.pickerFor === cell.modelData.id) {
                  if (root.pickerKey(event, line.setText)) {
                    event.accepted = true
                    return
                  }
                } else if (event.key === Qt.Key_Down) {
                  root.openPicker(cell.modelData.id, cell.value)
                  event.accepted = true
                  return
                }
              }
              if (cell.searchable) {
                var shown = ExtModel.filterOptions(cell.options, line.text, cell.value, 6)
                if (event.key === Qt.Key_Down) {
                  root.selectAt = Math.min(root.selectAt + 1, shown.length - 1)
                  event.accepted = true
                  return
                }
                if (event.key === Qt.Key_Up) {
                  root.selectAt = Math.max(root.selectAt - 1, 0)
                  event.accepted = true
                  return
                }
                if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                  if (shown.length) {
                    root.set(cell.modelData.id, shown[Math.min(root.selectAt, shown.length - 1)].id)
                    root.selectFor = ""
                    // Taking an option leaves the list; a second ↵ saves.
                    line.text = ExtModel.optionLabel(cell.options, shown[Math.min(root.selectAt, shown.length - 1)].id)
                    event.accepted = true
                    return
                  }
                }
              }
              root.keys(event, false)
            }
            // The calendar button.
            Item {
              visible: cell.kind === "date"
              anchors.right: parent.right
              anchors.rightMargin: 8
              anchors.verticalCenter: parent.verticalCenter
              width: 20
              height: 20
              KindIcon {
                anchors.centerIn: parent
                kind: "calendar"
                side: 15
                color: root.pickerFor === cell.modelData.id ? Theme.accentText : Theme.secondary
              }
              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: {
                  if (root.pickerFor === cell.modelData.id)
                    root.pickerFor = ""
                  else
                    root.openPicker(cell.modelData.id, cell.value)
                  line.forceActiveFocus()
                }
              }
            }
          }

          // The day a date field means.
          Text {
            visible: cell.kind === "date" && cell.value.length > 0 && root.pickerFor !== cell.modelData.id
            readonly property var parsed: ExtModel.parseDate(cell.value, new Date())
            text: parsed ? parsed.label + " · " + parsed.iso : "Not a date"
            color: parsed ? Theme.accentText : Theme.urgentText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.captionSize
          }

          // The calendar.
          Rectangle {
            id: calendar
            visible: cell.kind === "date" && root.pickerFor === cell.modelData.id
            width: Math.min(parent.width, 252)
            height: calendarColumn.implicitHeight + 20
            radius: Theme.radiusM + 4
            color: Theme.keycapFill
            border.width: Theme.hairlineWidth()
            border.color: Theme.hairline
            readonly property var grid: ExtModel.monthGrid(root.pickerDay, cell.value.length && ExtModel.parseDate(cell.value, new Date()) ? ExtModel.parseDate(cell.value, new Date()).iso : "", root.todayIso())
            Column {
              id: calendarColumn
              anchors.left: parent.left
              anchors.right: parent.right
              anchors.top: parent.top
              anchors.margins: 10
              spacing: 6
              Item {
                width: parent.width
                height: 22
                Text {
                  anchors.left: parent.left
                  anchors.verticalCenter: parent.verticalCenter
                  text: calendar.grid.title
                  color: Theme.foreground
                  font.family: Theme.fontFamily
                  font.pixelSize: Theme.rowTitleSize
                  font.weight: Font.DemiBold
                }
                Row {
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  spacing: 4
                  Repeater {
                    model: [-1, 1]
                    delegate: Rectangle {
                      required property int modelData
                      width: 22
                      height: 22
                      radius: 6
                      color: monthMouse.containsMouse ? Theme.hoverFill : "transparent"
                      Text {
                        anchors.centerIn: parent
                        text: modelData < 0 ? "‹" : "›"
                        color: Theme.secondary
                        font.pixelSize: Theme.rowTitleSize
                      }
                      MouseArea {
                        id: monthMouse
                        anchors.fill: parent
                        hoverEnabled: true
                        onClicked: root.pickerDay = ExtModel.shiftMonth(root.pickerDay, modelData)
                      }
                    }
                  }
                }
              }
              Row {
                width: parent.width
                Repeater {
                  model: ["M", "T", "W", "T", "F", "S", "S"]
                  delegate: Text {
                    required property string modelData
                    width: calendarColumn.width / 7
                    horizontalAlignment: Text.AlignHCenter
                    text: modelData
                    color: Theme.secondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.groupSize
                    font.weight: Font.Medium
                  }
                }
              }
              Repeater {
                model: calendar.grid.weeks
                delegate: Row {
                  id: weekRow
                  required property var modelData
                  width: calendarColumn.width
                  Repeater {
                    model: weekRow.modelData
                    delegate: Rectangle {
                      id: dayCell
                      required property var modelData
                      width: calendarColumn.width / 7
                      height: 26
                      radius: 7
                      readonly property bool cursor: modelData.iso === root.pickerDay
                      color: modelData.selected ? Theme.accent : (cursor ? Theme.selectedFill : (dayMouse.containsMouse ? Theme.hoverFill : "transparent"))
                      border.width: modelData.today && !modelData.selected ? 1 : 0
                      border.color: Theme.accent
                      Text {
                        anchors.centerIn: parent
                        text: dayCell.modelData.day
                        color: dayCell.modelData.selected ? Theme.background : (dayCell.modelData.other ? Theme.secondary : (dayCell.modelData.today ? Theme.accentText : Theme.foreground))
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.captionSize
                        font.weight: dayCell.modelData.selected ? Font.DemiBold : Font.Normal
                        font.features: {
                          "tnum": 1
                        }
                      }
                      MouseArea {
                        id: dayMouse
                        anchors.fill: parent
                        hoverEnabled: true
                        onClicked: {
                          line.setText(dayCell.modelData.iso)
                          root.pickerFor = ""
                          line.forceActiveFocus()
                        }
                      }
                    }
                  }
                }
              }
              Text {
                width: parent.width
                text: "↑↓←→ day · PgUp PgDn month · ↵ pick · t today · m tomorrow · w next week · x none"
                wrapMode: Text.WordWrap
                color: Theme.secondary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.groupSize
              }
            }
          }

          // The searchable choice's list.
          Column {
            id: selectList
            visible: cell.searchable && root.selectFor === cell.modelData.id
            width: parent.width
            spacing: 2
            readonly property var shown: ExtModel.filterOptions(cell.options, line.text, cell.value, 6)
            Repeater {
              model: selectList.shown
              delegate: Rectangle {
                id: optRow
                required property var modelData
                required property int index
                width: selectList.width
                height: 28
                radius: 7
                color: index === root.selectAt ? Theme.selectedFill : (optMouse.containsMouse ? Theme.hoverFill : "transparent")
                Text {
                  anchors.left: parent.left
                  anchors.leftMargin: 10
                  anchors.verticalCenter: parent.verticalCenter
                  text: optRow.modelData.label
                  color: Theme.foreground
                  font.family: Theme.fontFamily
                  font.pixelSize: Theme.rowTitleSize
                }
                Text {
                  visible: optRow.modelData.id === cell.value
                  anchors.right: parent.right
                  anchors.rightMargin: 10
                  anchors.verticalCenter: parent.verticalCenter
                  text: "✓"
                  color: Theme.accentText
                }
                MouseArea {
                  id: optMouse
                  anchors.fill: parent
                  hoverEnabled: true
                  onClicked: {
                    root.set(cell.modelData.id, optRow.modelData.id)
                    root.selectFor = ""
                    line.text = optRow.modelData.label
                    line.forceActiveFocus()
                  }
                }
              }
            }
            Text {
              visible: selectList.shown.length === 0
              leftPadding: 10
              text: "Nothing matches"
              color: Theme.secondary
              font.family: Theme.fontFamily
              font.pixelSize: Theme.captionSize
            }
          }

          // The notes box.
          ScrollView {
            visible: cell.kind === "multiline"
            width: parent.width
            height: 52
            TextArea {
              id: area
              text: cell.value
              wrapMode: TextEdit.Wrap
              color: Theme.foreground
              font.family: Theme.fontFamily
              font.pixelSize: Theme.rowTitleSize
              leftPadding: 11
              topPadding: 8
              background: Rectangle {
                radius: Theme.radiusM + 1
                color: Theme.keycapFill
                border.width: area.activeFocus ? 2 : Theme.hairlineWidth()
                border.color: area.activeFocus ? Theme.accent : Theme.hairline
              }
              onTextChanged: if (activeFocus)
                root.set(cell.modelData.id, text)
              Keys.onPressed: function (event) {
                root.keys(event, true)
              }
            }
          }

          // A choice with a few options: pills, ←/→ moves.
          Flow {
            id: choiceRow
            visible: cell.kind === "choice" && !cell.searchable
            width: parent.width
            spacing: 6
            activeFocusOnTab: true
            Keys.onPressed: function (event) {
              root.keys(event, false)
              var opts = cell.options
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
              model: cell.kind === "choice" && !cell.searchable ? cell.options : []
              delegate: Rectangle {
                id: opt
                required property var modelData
                readonly property string optId: String(modelData.id !== undefined ? modelData.id : modelData)
                implicitHeight: 26
                implicitWidth: optLabel.implicitWidth + 18
                radius: 13
                color: cell.value === optId ? Theme.selectedFill : Theme.keycapFill
                border.width: choiceRow.activeFocus && cell.value === optId ? 2 : 0
                border.color: Theme.accent
                Text {
                  id: optLabel
                  anchors.centerIn: parent
                  text: opt.modelData.label !== undefined ? opt.modelData.label : opt.optId
                  color: Theme.foreground
                  font.family: Theme.fontFamily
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
      }

      Text {
        visible: root.error.length > 0
        text: root.error
        color: Theme.urgentText
        font.family: Theme.fontFamily
        font.pixelSize: Theme.captionSize
      }

      Row {
        spacing: 12
        Rectangle {
          implicitHeight: 30
          implicitWidth: submitRow.implicitWidth + 24
          radius: Theme.radiusM + 1
          color: Theme.accent
          Row {
            id: submitRow
            anchors.centerIn: parent
            spacing: 8
            Text {
              anchors.verticalCenter: parent.verticalCenter
              text: (root.form.submit && root.form.submit.label) || "Save"
              color: Theme.background
              font.family: Theme.fontFamily
              font.pixelSize: Theme.rowTitleSize
              font.weight: Font.DemiBold
            }
            Text {
              anchors.verticalCenter: parent.verticalCenter
              text: "↵"
              color: Theme.alpha(Theme.background, 0.7)
              font.family: Theme.fontFamily
              font.pixelSize: Theme.rowTitleSize
            }
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.send()
          }
        }
        Text {
          anchors.verticalCenter: undefined
          height: 30
          verticalAlignment: Text.AlignVCenter
          text: "tab next field · esc back to the list"
          color: Theme.secondary
          font.family: Theme.fontFamily
          font.pixelSize: Theme.captionSize
        }
      }
    }
  }
}
