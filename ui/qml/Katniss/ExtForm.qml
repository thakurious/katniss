pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "ExtModel.js" as ExtModel

// An extension's form preview (EXTENSIONS.md; Phase 17.E: design system components TextField, Dropdown,
// SegmentedControl, DatePicker, TagsField, Toggle and screen ScreenJiraEdit). The preview's `title` and `description`
// head the form; each field has its label above (with "optional" when it is), the input, then what a date or a
// duration was understood as, the error, and the help. The form draws no button and no key hints: the action bar's
// primary is the submit ("Save ↵"; ExtensionView's footerKeys).
//   ↵ saves from any one-line field (Ctrl+↵ or Ctrl+S from anywhere, the notes box included, where ↵ is a new line),
//   Tab / Shift+Tab move between fields (wrapping), Esc closes an open popover, else gives the keys back to the list
//   without discarding the draft.
// Field kinds: text, multiline, number, duration ("1h 30m", "45m", "1.5h"), date, choice (up to five options: a
// segmented control, ← → change it; more: a dropdown, ↓ or Space opens it, ↑↓ ↵ pick, above eight options typing
// filters it), tags, toggle and checkbox (Space toggles). A date field takes `fri`, `tomorrow`, `+3d`, `next week`,
// `12 dec` or `2026-11-21`, shows the day it means, and opens a calendar on ↓ (arrows move the day, PgUp/PgDn the
// month, ↵ picks, t/m/w/x are today / tomorrow / next week / no date). A tags field is a list of names: type to search
// the saved ones (↓ lists them all; ↑↓, ↵ takes one, a name that isn't saved is offered as "Add …"), `,` adds what was
// typed, ⌫ on an empty box takes the last name off, and ↵ on an empty box saves the form.
// Protocol v5 (17.G): a `readonly` field shows its value as text; a field with `disabled: true` is drawn dimmed and takes
// no keys (Tab skips both, both submit their value as sent); a form with `dirty_guard: true` reports `guarded` once a
// value changed (the view asks "Discard your changes?" before leaving it); `layout: "page"` keeps the fields in a
// column of at most 520 px (a form that is a whole detail view).
FocusScope {
  id: root
  // {title?, description?, fields: [{id, label, kind, value?, options?, required?, optional?, help?, placeholder?,
  //  error?}], submit: {id, label}}
  property var form: ({})
  // "Fill in <field id>" after a submit that couldn't go (kept for callers); the field shows why under it.
  property string error: ""
  readonly property var fields: root.form.fields || []
  readonly property var rows: ExtModel.formRows(root.fields)
  property var entered: ({})
  // The date field whose calendar is open, and the day the calendar's cursor is on.
  property string pickerFor: ""
  property string pickerDay: ""
  // The dropdown that is open, its highlighted row, and what was typed to filter it.
  property string selectFor: ""
  property int selectAt: 0
  property string selectText: ""
  // The tags field whose suggestions show.
  property string tagsFor: ""
  // The field a submit stopped at, and why.
  property string errorFor: ""
  property string errorWhy: ""
  readonly property string submitLabel: (root.form.submit && root.form.submit.label) || "Save"
  readonly property bool dirty: ExtModel.isDirty(root.fields, root.entered)
  readonly property bool guarded: !!root.form.dirty_guard && root.dirty
  readonly property bool page: root.form.layout === "page"
  readonly property string popFor: root.pickerFor || root.selectFor || root.tagsFor
  // How far below the fields the open popover reaches (the scroller grows to show it).
  property real popReach: 0
  // Field index → its cell, in the order Tab walks them.
  property var cells: ({})
  signal submit(string actionId, var values)
  signal escaped
  // The keys a field doesn't take that mean the same everywhere (Ctrl W, Ctrl K): KeyRouter.zoneKey.
  property var globalKey: null

  onFormChanged: {
    root.entered = ({})
    root.error = ""
    root.errorFor = ""
    root.errorWhy = ""
    root.pickerFor = ""
    root.selectFor = ""
    root.tagsFor = ""
    flick.contentY = 0
  }

  function todayIso() {
    return ExtModel.iso(new Date())
  }

  function set(id, value) {
    var e = root.entered
    e[id] = value
    root.entered = Object.assign({}, e)
    if (root.errorFor === id) {
      root.errorFor = ""
      root.errorWhy = ""
      root.error = ""
    }
  }

  // The names a tags field holds now.
  function tagsValue(field) {
    return ExtModel.tagsOf(field, root.entered)
  }

  function valueOf(field) {
    var id = field.id
    var v = root.entered[id] !== undefined ? root.entered[id] : field.value
    return v !== undefined && v !== null ? String(v) : ""
  }

  function toggleOf(field) {
    var v = root.entered[field.id] !== undefined ? root.entered[field.id] : field.value
    return v === true || v === "true"
  }

  function send() {
    var r = ExtModel.formValues(root.fields, root.entered, new Date())
    if (r.missing.length) {
      root.error = "Fill in " + r.missing
      root.errorFor = r.missing
      root.errorWhy = r.why
      var c = root.cellById(r.missing)
      if (c)
        c.focusInput()
      return
    }
    root.error = ""
    root.errorFor = ""
    root.errorWhy = ""
    root.submit((root.form.submit && root.form.submit.id) || "save", r.values)
  }

  function cellById(id) {
    for (var i = 0; i < root.fields.length; i++)
      if (root.fields[i].id === id)
        return root.cells[i] || null
    return null
  }

  function focusAt(i) {
    var c = root.cells[i]
    if (c)
      c.focusInput()
  }

  function focusFirst() {
    for (var i = 0; i < root.fields.length; i++)
      if (ExtModel.focusable(root.fields[i]))
        return root.focusAt(i)
  }

  // Forgets what was typed (the user chose to discard it).
  function discard() {
    root.entered = ({})
    root.errorFor = ""
    root.errorWhy = ""
    root.error = ""
  }

  // Tab and Shift+Tab walk the fields that take keys and wrap; a popover closes on the way out.
  function step(index, dir) {
    var n = root.fields.length
    if (!n)
      return
    root.closePopovers()
    for (var k = 1; k <= n; k++) {
      var i = ((index + dir * k) % n + n) % n
      if (ExtModel.focusable(root.fields[i]))
        return root.focusAt(i)
    }
  }

  function closePopovers() {
    var open = root.popFor.length > 0
    root.pickerFor = ""
    root.selectFor = ""
    root.tagsFor = ""
    return open
  }

  // ↵ saves, Ctrl+↵ and Ctrl+S save from anywhere (the notes box keeps ↵ for new lines), Tab moves, Esc closes a
  // popover, else leaves.
  function keys(event, multiline, cell) {
    var ctrl = event.modifiers & Qt.ControlModifier
    var enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
    if ((enter && (ctrl || !multiline)) || (ctrl && event.key === Qt.Key_S)) {
      root.send()
      event.accepted = true
    } else if (event.key === Qt.Key_Escape) {
      if (!root.closePopovers())
        root.escaped()
      event.accepted = true
    } else if (cell && (event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) && !ctrl) {
      root.step(cell.fieldIndex, event.key === Qt.Key_Backtab || (event.modifiers & Qt.ShiftModifier) ? -1 : 1)
      event.accepted = true
    } else if (root.globalKey && root.globalKey(event)) {
      event.accepted = true
    }
  }

  function openPicker(id, text) {
    var p = ExtModel.parseDate(text, new Date())
    root.selectFor = ""
    root.pickerDay = p ? p.iso : root.todayIso()
    var c = root.cellById(id)
    if (c)
      c.focusInput()
    root.pickerFor = id
  }

  // Opens a dropdown's list (filtered by `typed` when it has more than eight options), or a tags field's saved
  // names (matching `typed`): what ↓ or typing does from the keyboard.
  function openSelect(id, typed) {
    var c = root.cellById(id)
    if (c)
      c.openList(typed || "")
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

  // Scrolls so `item` (a field, an open popover) is in view, with a little room.
  function ensureVisible(item) {
    if (!item || !item.visible)
      return
    var p = item.mapToItem(col, 0, 0)
    var top = p.y - 8
    var bottom = p.y + item.height + 8
    if (bottom > flick.contentY + flick.height)
      flick.contentY = Math.max(0, bottom - flick.height)
    if (top < flick.contentY)
      flick.contentY = Math.max(0, top)
  }

  // An open popover may hang below the last field: the scroller grows to hold it, then shows it.
  function reach(item) {
    if (item && item.visible) {
      root.popReach = item.mapToItem(col, 0, item.height).y + 8
      Qt.callLater(root.ensureVisible, item)
    } else if (!root.popFor.length) {
      root.popReach = 0
    }
  }

  // What the form draws now, for the offscreen checks (ui/harness/check.py calls logState).
  function describe() {
    var out = {
      "title": head.visible && headTitle.visible ? headTitle.text : "",
      "description": head.visible && headDesc.visible ? headDesc.text : "",
      "submit": root.submitLabel,
      "error": root.error,
      "fields": []
    }
    for (var i = 0; i < root.fields.length; i++)
      out.fields.push(root.cells[i] ? root.cells[i].report() : null)
    return out
  }
  function logState(what) {
    console.log("HARNESS " + what + " " + JSON.stringify(root.describe()))
  }

  Flickable {
    id: flick
    anchors.fill: parent
    anchors.leftMargin: 20
    anchors.rightMargin: 20
    anchors.topMargin: 16
    // The preview card ends 6 px above the pane's bottom: the fields scroll under its edge, never below it.
    anchors.bottomMargin: 6
    contentWidth: width
    contentHeight: Math.max(col.implicitHeight, root.popReach) + 12
    interactive: contentHeight > height
    boundsBehavior: Flickable.StopAtBounds
    clip: true
    // No layer here: a layered Flickable drew its content shifted up (the form opened with its title scrolled away).
    Behavior on contentY {
      enabled: !flick.moving
      NumberAnimation {
        duration: Motion.fast
        easing.type: Easing.OutCubic
      }
    }

    Column {
      id: col
      width: root.page ? Math.min(flick.width, Tokens.px(520)) : flick.width
      spacing: 14

      // The preview's title (heading 15/20) and description (caption, secondary).
      Column {
        id: head
        visible: headTitle.text.length > 0 || headDesc.text.length > 0
        width: parent.width
        spacing: 4
        Text {
          id: headTitle
          visible: text.length > 0
          width: parent.width
          text: root.form.title || ""
          wrapMode: Text.Wrap
          color: Tokens.text
          Component.onCompleted: Type.apply(this, Type.heading)
        }
        Text {
          id: headDesc
          visible: text.length > 0
          width: parent.width
          text: root.form.description || ""
          wrapMode: Text.Wrap
          color: Tokens.textSecondary
          Component.onCompleted: Type.apply(this, Type.caption)
        }
      }

      Repeater {
        id: fieldList
        model: root.rows
        // A row: one field, or number and duration fields side by side (10 px apart).
        delegate: Row {
          id: fieldRow
          required property var modelData
          width: col.width
          spacing: 10
          z: {
            for (var i = 0; i < modelData.length; i++)
              if (root.fields[modelData[i]] && root.fields[modelData[i]].id === root.popFor)
                return 10
            return 0
          }
          Repeater {
            model: fieldRow.modelData
            delegate: cellComponent
          }
        }
      }
    }
  }

  Component {
    id: cellComponent

    FocusScope {
      id: cell
      required property int modelData
      readonly property int fieldIndex: modelData
      readonly property var field: root.fields[fieldIndex] || ({})
      readonly property string fid: String(field.id)
      readonly property string mode: ExtModel.fieldMode(field)
      readonly property var options: ExtModel.uniqueOptions(field.options || field.suggestions || [])
      readonly property string value: root.valueOf(field)
      readonly property int current: ExtModel.optionIndex(cell.options, cell.value)
      readonly property var tags: mode === "tags" ? root.tagsValue(field) : []
      readonly property bool isLine: mode === "text" || mode === "date" || mode === "number" || mode === "duration"
      readonly property bool isToggle: mode === "toggle" || mode === "checkbox"
      readonly property bool isReadonly: mode === "readonly"
      readonly property bool disabled: field.disabled === true
      enabled: !cell.disabled
      // How many fields share this row.
      readonly property int siblings: {
        for (var i = 0; i < root.rows.length; i++)
          if (root.rows[i].indexOf(cell.fieldIndex) >= 0)
            return root.rows[i].length
        return 1
      }
      // What a date or a duration was understood as, or why it can't be read.
      readonly property var understood: {
        if (cell.mode === "date" && cell.value.length) {
          var d = ExtModel.parseDate(cell.value, new Date())
          return d ? {
            "ok": true,
            "text": d.label
          } : {
            "ok": false,
            "text": "Not a date: try fri, +3d or 12 dec"
          }
        }
        if (cell.mode === "duration" && cell.value.trim().length) {
          var m = ExtModel.parseDuration(cell.value)
          // "16h" needs no "16 h" under it; "1.5h" shows "1 h 30 min".
          return m ? {
            "ok": true,
            "text": m.text === cell.value.trim() ? "" : m.label
          } : {
            "ok": false,
            "text": "Not a duration: like 1h 30m, 45m or 1.5h"
          }
        }
        return null
      }
      readonly property string errorText: root.errorFor === fid && root.errorWhy.length ? root.errorWhy : (field.error ? String(field.error) : "")
      readonly property bool invalid: errorText.length > 0
      // The dropdown's rows: filtered by what was typed, the current value checked.
      readonly property var menuItems: {
        if (cell.mode !== "dropdown")
          return []
        var cur = cell.current >= 0 ? cell.options[cell.current].id : null
        return ExtModel.filterOptions(cell.options, root.selectFor === cell.fid ? root.selectText : "", undefined, 1000).map(function (o) {
          return {
            "id": o.id,
            "label": o.label,
            "checked": o.id === cur
          }
        })
      }
      readonly property bool searchable: cell.options.length > 8

      width: (col.width - 10 * (siblings - 1)) / siblings
      height: body.implicitHeight
      onActiveFocusChanged: if (activeFocus)
        Qt.callLater(root.ensureVisible, cell)

      Component.onCompleted: {
        var c = root.cells
        c[cell.fieldIndex] = cell
        root.cells = c
      }
      Component.onDestruction: {
        if (root.cells[cell.fieldIndex] === cell)
          delete root.cells[cell.fieldIndex]
      }

      function focusInput() {
        if (cell.isReadonly || cell.disabled)
          return
        if (mode === "tags")
          tagInput.forceActiveFocus()
        else if (mode === "multiline")
          area.forceActiveFocus()
        else if (mode === "segmented")
          seg.forceActiveFocus()
        else if (mode === "dropdown")
          trigger.forceActiveFocus()
        else if (isToggle)
          toggle.forceActiveFocus()
        else
          line.forceActiveFocus()
      }

      function shown() {
        if (cell.isReadonly)
          return readonlyText.text
        if (cell.isLine)
          return line.text
        if (cell.mode === "multiline")
          return area.text
        if (cell.mode === "segmented")
          return seg.shownLabel
        if (cell.mode === "dropdown")
          return triggerText.text
        if (cell.mode === "tags")
          return cell.tags.join(", ")
        return toggle.checked
      }
      function report() {
        return {
          "id": cell.fid,
          "mode": cell.mode,
          "label": labelText.visible ? labelText.text : "",
          "optional": optionalText.visible,
          "shown": cell.shown(),
          "understood": understoodText.visible ? understoodText.text : "",
          "error": errorRow.visible ? errorLabel.text : "",
          "help": helpText.visible ? helpText.text : "",
          "options": cell.mode === "segmented" || cell.mode === "dropdown" ? cell.options.map(function (o) {
            return o.label
          }) : [],
          "popover": cell.mode === "date" ? calendar.visible : (cell.mode === "dropdown" ? menu.visible : (cell.mode === "tags" ? tagMenu.visible : false)),
          "focused": cell.activeFocus,
          "disabled": cell.disabled
        }
      }

      function pickOption(i) {
        var items = cell.menuItems
        if (i < 0 || i >= items.length)
          return
        root.set(cell.fid, items[i].id)
        root.selectFor = ""
        trigger.forceActiveFocus()
      }
      function openList(typed) {
        cell.focusInput()
        if (cell.mode === "dropdown") {
          cell.openMenu(cell.searchable ? typed : "")
        } else if (cell.mode === "tags") {
          tagInput.text = typed
          tagInput.at = 0
          tagInput.hidden = false
          tagInput.browse = true
        }
      }
      function openMenu(typed) {
        root.pickerFor = ""
        root.selectText = typed || ""
        root.selectFor = cell.fid
        var items = cell.menuItems
        var at = 0
        for (var i = 0; i < items.length; i++)
          if (items[i].checked)
            at = i
        root.selectAt = typed ? 0 : at
      }

      Column {
        id: body
        width: parent.width
        spacing: 6
        opacity: cell.disabled ? 0.5 : 1

        // The label, and "optional" after it when the field is.
        Row {
          visible: !cell.isToggle
          spacing: 6
          Text {
            id: labelText
            text: cell.field.label || cell.fid
            color: Tokens.textSecondary
            Component.onCompleted: Type.apply(this, Type.label)
          }
          Text {
            id: optionalText
            visible: !!cell.field.optional
            text: "optional"
            color: Tokens.textTertiary
            Component.onCompleted: {
              Type.apply(this, Type.caption)
            }
          }
        }

        // A readonly value: plain text in body, wrapping.
        Text {
          id: readonlyText
          visible: cell.isReadonly
          width: parent.width
          text: cell.value
          textFormat: Text.PlainText
          wrapMode: Text.WrapAtWordBoundaryOrAnywhere
          color: Tokens.text
          font.family: Type.body.family
          font.pixelSize: Type.body.size
          font.features: Type.features
          lineHeightMode: Text.FixedHeight
          lineHeight: Type.body.lineHeight
        }

        // Text, number, duration and date share one line edit.
        TextField {
          id: line
          visible: cell.isLine
          width: parent.width
          height: Tokens.controlHeight
          leftPadding: 10
          rightPadding: cell.mode === "date" ? 34 : 10
          topPadding: 0
          bottomPadding: 0
          verticalAlignment: TextInput.AlignVCenter
          text: cell.value
          placeholderText: cell.field.placeholder || (cell.mode === "date" ? "fri, tomorrow, +3d or 12 dec" : (cell.mode === "duration" ? "1h 30m" : ""))
          color: Tokens.text
          placeholderTextColor: Tokens.textTertiary
          selectionColor: Tokens.accentSoft
          selectedTextColor: Tokens.text
          font.family: Type.sans
          font.features: Type.features
          font.pixelSize: Type.body.size
          inputMethodHints: cell.mode === "number" ? Qt.ImhFormattedNumbersOnly : Qt.ImhNone
          selectByMouse: true
          background: BoxField {
            focused: line.activeFocus
            invalid: cell.invalid
          }
          function setText(t) {
            line.text = t
            root.set(cell.fid, t)
          }
          onTextEdited: root.set(cell.fid, text)
          onActiveFocusChanged: if (!activeFocus && root.pickerFor === cell.fid)
            root.pickerFor = ""
          Keys.onPressed: function (event) {
            if (cell.mode === "date") {
              if (root.pickerFor === cell.fid) {
                if (root.pickerKey(event, line.setText)) {
                  event.accepted = true
                  return
                }
              } else if (event.key === Qt.Key_Down) {
                root.openPicker(cell.fid, cell.value)
                event.accepted = true
                return
              }
            }
            root.keys(event, false, cell)
          }
          // The calendar button.
          Item {
            visible: cell.mode === "date"
            anchors.right: parent.right
            anchors.rightMargin: 8
            anchors.verticalCenter: parent.verticalCenter
            width: 20
            height: 20
            Icon {
              anchors.centerIn: parent
              name: "calendar"
              color: root.pickerFor === cell.fid ? Tokens.accentText : Tokens.textTertiary
            }
            MouseArea {
              anchors.fill: parent
              cursorShape: Qt.PointingHandCursor
              onClicked: {
                if (root.pickerFor === cell.fid)
                  root.pickerFor = ""
                else
                  root.openPicker(cell.fid, cell.value)
              }
            }
          }
        }

        // The notes box: 76 px, grows to eight lines, then scrolls.
        Item {
          id: areaBox
          visible: cell.mode === "multiline"
          width: parent.width
          height: visible ? Math.min(Math.max(Tokens.px(76), area.implicitHeight), 8 * areaMetrics.lineSpacing + 12) : 0
          FontMetrics {
            id: areaMetrics
            font: area.font
          }
          BoxField {
            anchors.fill: parent
            focused: area.activeFocus
            invalid: cell.invalid
          }
          ScrollView {
            anchors.fill: parent
            anchors.margins: 1
            clip: true
            TextArea {
              id: area
              text: cell.value
              wrapMode: TextEdit.Wrap
              placeholderText: cell.field.placeholder || ""
              color: Tokens.text
              placeholderTextColor: Tokens.textTertiary
              selectionColor: Tokens.accentSoft
              selectedTextColor: Tokens.text
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: Type.body.size
              leftPadding: 9
              rightPadding: 9
              topPadding: 5
              bottomPadding: 5
              selectByMouse: true
              background: null
              onTextChanged: if (activeFocus)
                root.set(cell.fid, text)
              Keys.onPressed: function (event) {
                root.keys(event, true, cell)
              }
            }
          }
        }

        // Two to five options: a segmented control showing the current value; ← → change it.
        SegmentedField {
          id: seg
          visible: cell.mode === "segmented"
          width: parent.width
          options: cell.mode === "segmented" ? cell.options : []
          current: cell.current
          onPicked: function (i) {
            root.set(cell.fid, cell.options[i].id)
          }
          Keys.onPressed: function (event) {
            var n = cell.options.length
            if (event.key === Qt.Key_Right || event.key === Qt.Key_Left) {
              var at = cell.current
              var next = event.key === Qt.Key_Right ? (at < 0 ? 0 : Math.min(at + 1, n - 1)) : (at < 0 ? 0 : Math.max(at - 1, 0))
              if (n && next !== at)
                root.set(cell.fid, cell.options[next].id)
              event.accepted = true
              return
            }
            root.keys(event, false, cell)
          }
        }

        // More options: a dropdown trigger (the current value and a chevron).
        Item {
          id: trigger
          visible: cell.mode === "dropdown"
          width: parent.width
          height: visible ? Tokens.controlHeight : 0
          activeFocusOnTab: visible
          readonly property bool open: root.selectFor === cell.fid
          BoxField {
            anchors.fill: parent
            focused: trigger.activeFocus || trigger.open
            invalid: cell.invalid
          }
          Text {
            id: triggerText
            x: 10
            width: parent.width - 44
            anchors.verticalCenter: parent.verticalCenter
            text: cell.current >= 0 ? cell.options[cell.current].label : (cell.field.placeholder || "Choose")
            elide: Text.ElideRight
            color: cell.current >= 0 ? Tokens.text : Tokens.textTertiary
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: Type.body.size
          }
          Icon {
            anchors.right: parent.right
            anchors.rightMargin: 10
            anchors.verticalCenter: parent.verticalCenter
            name: trigger.open ? "chevron-up" : "chevron-down"
            color: Tokens.textTertiary
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: {
              trigger.forceActiveFocus()
              if (trigger.open)
                root.selectFor = ""
              else
                cell.openMenu("")
            }
          }
          onActiveFocusChanged: if (!activeFocus && trigger.open)
            root.selectFor = ""
          Keys.onPressed: function (event) {
            var ctrl = event.modifiers & Qt.ControlModifier
            var typed = !ctrl && event.text.length === 1 && event.text >= " " && event.key !== Qt.Key_Space
            var enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
            if (trigger.open) {
              var n = cell.menuItems.length
              if (event.key === Qt.Key_Down)
                root.selectAt = Math.min(root.selectAt + 1, n - 1)
              else if (event.key === Qt.Key_Up)
                root.selectAt = Math.max(root.selectAt - 1, 0)
              else if (enter && !ctrl)
                cell.pickOption(Math.min(root.selectAt, n - 1))
              else if (event.key === Qt.Key_Escape)
                root.selectFor = ""
              else if (event.key === Qt.Key_Backspace && cell.searchable) {
                root.selectText = root.selectText.slice(0, -1)
                root.selectAt = 0
              } else if (typed && cell.searchable) {
                root.selectText += event.text
                root.selectAt = 0
              } else if (event.key === Qt.Key_Space)
                cell.pickOption(Math.min(root.selectAt, n - 1))
              else {
                root.keys(event, false, cell)
                return
              }
              event.accepted = true
              return
            }
            if (event.key === Qt.Key_Down || event.key === Qt.Key_Space) {
              cell.openMenu("")
              event.accepted = true
            } else if (typed && cell.searchable) {
              cell.openMenu(event.text)
              event.accepted = true
            } else {
              root.keys(event, false, cell)
            }
          }
        }

        // A list of names: neutral tags with × inside the box, then the box that searches the saved ones.
        Item {
          id: tagBox
          visible: cell.mode === "tags"
          width: parent.width
          height: visible ? Math.max(Tokens.controlHeight, tagFlow.implicitHeight + 8) : 0
          BoxField {
            anchors.fill: parent
            focused: tagInput.activeFocus
            invalid: cell.invalid
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.IBeamCursor
            onClicked: tagInput.forceActiveFocus()
          }
          Flow {
            id: tagFlow
            x: 6
            y: 4
            width: parent.width - 12
            spacing: 4
            Repeater {
              model: cell.tags
              delegate: Rectangle {
                id: tag
                required property string modelData
                height: Tokens.px(22)
                width: tagLabel.implicitWidth + 6 + 4 + Tokens.px(12) + 6
                radius: Tokens.radiusXs
                color: Tokens.surface2
                Text {
                  id: tagLabel
                  x: 6
                  anchors.verticalCenter: parent.verticalCenter
                  text: tag.modelData
                  color: Tokens.text
                  font.family: Type.sans
                  font.features: Type.features
                  font.pixelSize: Type.label.size
                  font.weight: Font.Medium
                }
                Icon {
                  anchors.right: parent.right
                  anchors.rightMargin: 5
                  anchors.verticalCenter: parent.verticalCenter
                  name: "x"
                  size: Tokens.px(12)
                  color: tagX.containsMouse ? Tokens.danger : Tokens.textSecondary
                  MouseArea {
                    id: tagX
                    anchors.fill: parent
                    anchors.margins: -4
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: {
                      root.set(cell.fid, ExtModel.removeTag(cell.tags, tag.modelData))
                      tagInput.forceActiveFocus()
                    }
                  }
                }
              }
            }
            TextField {
              id: tagInput
              width: Math.max(Tokens.px(120), Math.min(tagFlow.width, implicitWidth))
              height: Tokens.px(22)
              leftPadding: 4
              rightPadding: 4
              topPadding: 0
              bottomPadding: 0
              verticalAlignment: TextInput.AlignVCenter
              placeholderText: cell.tags.length ? "" : (cell.field.placeholder || "Type a name")
              color: Tokens.text
              placeholderTextColor: Tokens.textTertiary
              selectionColor: Tokens.accentSoft
              selectedTextColor: Tokens.text
              font.family: Type.sans
              font.features: Type.features
              font.pixelSize: Type.body.size
              background: null
              property int at: 0
              // ↓ on an empty box lists the saved names; Esc hides the list until the next keystroke.
              property bool browse: false
              property bool hidden: false
              readonly property var shown: ExtModel.tagSuggestions(cell.options, tagInput.text, cell.tags, 6)
              readonly property bool listing: activeFocus && !hidden && (text.trim().length > 0 || browse) && shown.length > 0
              onListingChanged: {
                if (listing)
                  root.tagsFor = cell.fid
                else if (root.tagsFor === cell.fid)
                  root.tagsFor = ""
              }
              onActiveFocusChanged: if (!activeFocus) {
                browse = false
                hidden = false
              }
              function take(item) {
                root.set(cell.fid, ExtModel.addTag(cell.tags, item.name))
                tagInput.text = ""
                tagInput.at = 0
                tagInput.browse = false
              }
              onTextEdited: {
                tagInput.at = 0
                tagInput.hidden = false
              }
              Keys.onPressed: function (event) {
                var enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                var ctrl = event.modifiers & Qt.ControlModifier
                if (event.key === Qt.Key_Down) {
                  if (!tagInput.listing) {
                    tagInput.browse = true
                    tagInput.hidden = false
                  } else
                    tagInput.at = Math.min(tagInput.at + 1, tagInput.shown.length - 1)
                  event.accepted = true
                } else if (event.key === Qt.Key_Up) {
                  tagInput.at = Math.max(tagInput.at - 1, 0)
                  event.accepted = true
                } else if (enter && !ctrl && tagInput.listing) {
                  tagInput.take(tagInput.shown[Math.min(tagInput.at, tagInput.shown.length - 1)])
                  event.accepted = true
                } else if (event.text === ",") {
                  if (tagInput.text.trim().length)
                    root.set(cell.fid, ExtModel.addTag(cell.tags, tagInput.text))
                  tagInput.text = ""
                  event.accepted = true
                } else if (event.key === Qt.Key_Backspace && tagInput.text.length === 0 && cell.tags.length) {
                  root.set(cell.fid, cell.tags.slice(0, cell.tags.length - 1))
                  event.accepted = true
                } else if (event.key === Qt.Key_Escape && tagInput.listing) {
                  tagInput.hidden = true
                  tagInput.browse = false
                  event.accepted = true
                } else {
                  // ↵ on an empty box saves; Esc gives the keys back.
                  root.keys(event, false, cell)
                }
              }
            }
          }
        }

        // Toggle and checkbox: the label sits beside the control; Space toggles.
        ToggleField {
          id: toggle
          visible: cell.isToggle
          width: parent.width
          checkbox: cell.mode === "checkbox"
          checked: root.toggleOf(cell.field)
          label: cell.field.label || cell.fid
          onToggled: root.set(cell.fid, !toggle.checked)
          Keys.onPressed: function (event) {
            if (event.key === Qt.Key_Space) {
              root.set(cell.fid, !toggle.checked)
              event.accepted = true
              return
            }
            root.keys(event, false, cell)
          }
        }

        // What a date or a duration was understood as ("Fri 27 Nov", "1 h 30 min").
        Text {
          id: understoodText
          visible: cell.understood !== null && cell.understood.ok && cell.understood.text.length > 0 && !cell.invalid
          text: cell.understood ? cell.understood.text : ""
          color: Tokens.textSecondary
          Component.onCompleted: Type.apply(this, Type.caption)
        }

        // The error: a submit that stopped here, the extension's `error`, or text that isn't a date or a duration.
        Row {
          id: errorRow
          visible: errorLabel.text.length > 0
          width: parent.width
          spacing: 6
          Icon {
            id: errorIcon
            anchors.verticalCenter: parent.verticalCenter
            name: "circle-alert"
            size: Tokens.px(14)
            color: Tokens.danger
          }
          Text {
            id: errorLabel
            width: parent.width - errorIcon.width - 6
            text: cell.invalid ? cell.errorText : (cell.understood && !cell.understood.ok ? cell.understood.text : "")
            wrapMode: Text.Wrap
            color: Tokens.danger
            Component.onCompleted: Type.apply(this, Type.caption)
          }
        }

        Text {
          id: helpText
          visible: text.length > 0
          width: parent.width
          text: cell.field.help ? String(cell.field.help) : ""
          wrapMode: Text.Wrap
          color: Tokens.textSecondary
          Component.onCompleted: Type.apply(this, Type.caption)
        }
      }

      // The popovers hang under the input, over the fields below (the row is raised while one is open).
      CalendarField {
        id: calendar
        visible: cell.mode === "date" && root.pickerFor === cell.fid
        y: line.y + line.height + 4
        grid: visible ? ExtModel.monthGrid(root.pickerDay, cell.understood && cell.understood.ok ? ExtModel.parseDate(cell.value, new Date()).iso : "", root.todayIso()) : ({
            "title": "",
            "weeks": []
          })
        cursor: root.pickerDay
        onVisibleChanged: root.reach(calendar)
        onHeightChanged: if (visible)
          root.reach(calendar)
        onPicked: function (iso) {
          line.setText(iso)
          root.pickerFor = ""
          line.forceActiveFocus()
        }
        onMonth: function (step) {
          root.pickerDay = ExtModel.shiftMonth(root.pickerDay, step)
          line.forceActiveFocus()
        }
      }

      MenuField {
        id: menu
        visible: trigger.open
        y: trigger.y + trigger.height + 4
        width: parent.width
        items: cell.menuItems
        at: root.selectAt
        filterable: cell.searchable
        filterText: root.selectText
        filterHint: "Filter " + String(cell.field.label || "options").toLowerCase()
        onVisibleChanged: root.reach(menu)
        onHeightChanged: if (visible)
          root.reach(menu)
        onPicked: function (i) {
          cell.pickOption(i)
        }
      }

      MenuField {
        id: tagMenu
        visible: tagInput.listing
        y: tagBox.y + tagBox.height + 4
        width: Math.min(parent.width, Tokens.px(280))
        items: tagInput.shown
        at: tagInput.at
        atKey: "↵"
        onVisibleChanged: root.reach(tagMenu)
        onHeightChanged: if (visible)
          root.reach(tagMenu)
        onPicked: function (i) {
          tagInput.take(tagInput.shown[i])
          tagInput.forceActiveFocus()
        }
      }
    }
  }
}
