pragma ComponentBehavior: Bound
import QtQuick
import "SettingsModel.js" as SettingsModel

// Settings (DECISIONS D26; design system: Agents and integrations): the list holds the settings, the detail card edits one.
// ↵ on a switch flips it from the list; ↵ or → (on an empty query) hands the keys to the editor, Esc brings them
// back. Tab never moves into the card. An action that cannot be undone asks with the panel's ConfirmSheet.
ViewBase {
  id: view
  // The setting's editor has the keys (its own map: ↑↓, ←/→, ↵ / Space, Esc).
  focusZone: detail.focused ? "form" : "query"
  viewId: "settings"
  crumb: "Settings"
  placeholder: "Search settings"
  emptyTitle: "No settings match"
  emptyDetail: "Try a word like folders, clipboard or shortcut."
  model: settingsRows
  listView: settingsList
  debugList: "settingsList"
  readonly property alias store: settingsStore
  readonly property alias detail: detail
  readonly property var selected: view.panel.selectedType === "setting" ? view.panel.selectedRow.entry : null
  statusText: {
    var n = 0
    for (var k = 0; k < settingsRows.count; k++)
      if (settingsRows.get(k).rowType === "setting")
        n++
    return n === 1 ? "1 setting" : n + " settings"
  }
  footerKeys: {
    if (detail.activeFocus)
      return detail.hints
    var e = view.selected
    var what = e ? SettingsModel.primary(e, settingsStore.ctx) : ""
    var h = []
    if (what === "toggle")
      h = [["↵", settingsStore.value(e) ? "Turn off" : "Turn on"]]
    else if (what === "action") {
      var act = SettingsModel.actionsFor(e, settingsStore.ctx)[0]
      h = [["↵", detail.armed === act.id ? "Confirm" : act.label]]
    } else if (e)
      h = [["↵", "Edit"]]
    return h.concat([["esc", view.panel.backKey[1]]])
  }

  ListModel {
    id: settingsRows
  }

  SettingsState {
    id: settingsStore
    client: view.client
    onToast: function (text) {
      view.panel.toast.show(text)
    }
  }

  function enter(params) {
    settingsStore.refresh()
    view.sync()
  }

  function refresh() {
    settingsStore.refresh()
  }

  function queryEdited() {
    view.sync()
  }

  // The list for the query; the selection stays on its setting while it still matches.
  function sync() {
    var rows = SettingsModel.rows(view.query.text)
    settingsRows.clear()
    for (var i = 0; i < rows.length; i++)
      settingsRows.append(rows[i])
    view.panel.settle()
  }

  function pick() {
    var sel = view.panel.selection
    var e = sel.indexOf("set:") === 0 ? SettingsModel.byId(sel.slice(4)) : null
    view.panel.selectedRow = e ? {
        "rowType": "setting",
        "rowId": sel,
        "entry": e
      } : null
  }

  // ↵ on a setting row: flip a switch, run a single action (asking first when it cannot be undone), or hand the keys
  // to the editor.
  function primary() {
    var e = view.selected
    if (!e)
      return
    var what = SettingsModel.primary(e, settingsStore.ctx)
    if (what === "toggle")
      settingsStore.toggle(e)
    else if (what === "action") {
      var act = SettingsModel.actionsFor(e, settingsStore.ctx)[0]
      if (act.confirm) {
        detail.armed = ""
        view.panel.confirm(act.confirm, function () {
          settingsStore.run(act.id)
        })
        return
      }
      if (act.danger && detail.armed !== act.id) {
        detail.armed = act.id
        view.panel.toast.show("Press ↵ again to " + act.label.toLowerCase())
        return
      }
      detail.armed = ""
      settingsStore.run(act.id)
      if (act.id === "doctor")
        view.panel.toast.show("Checking…")
    } else
      detail.enter()
  }

  // Keys the query field passes on: → on an empty query hands the keys to the editor (design system: Keyboard, Settings).
  // Tab does not (there are no scopes here, and Tab never moves into the card).
  // → on an empty query or Ctrl+→ (design system → Keyboard: Tab no longer moves into the pane): the setting's editor
  // takes the keys.
  function focusDetail(ctrl) {
    if (view.selected)
      detail.enter()
    return true
  }


  // The hotkey as the row shows it: "SUPER + D" → "Super D".
  function prettyChord(chord) {
    return String(chord || "").split("+").map(function (k) {
      k = k.replace(/^\s+|\s+$/g, "")
      return k.length > 1 ? k.charAt(0) + k.slice(1).toLowerCase() : k
    }).filter(function (k) {
      return k.length
    }).join(" ")
  }

  // ←/→ on a choice or switch row (kept for scripts and the harness; the list's ← → keys no longer call it).
  function step(by) {
    var e = view.selected
    if (!e)
      return false
    if (e.type === "choice") {
      var v = SettingsModel.stepChoice(e, settingsStore.ctx, by)
      if (v !== settingsStore.value(e))
        settingsStore.set(e, v)
      return true
    }
    if (e.type === "toggle") {
      if (settingsStore.value(e) !== (by > 0))
        settingsStore.set(e, by > 0)
      return true
    }
    return false
  }

  listData: [
    SelectList {
      id: settingsList
      anchors.fill: parent
      panel: view.panel
      model: settingsRows
      delegate: Item {
        id: setCell
        required property string rowType
        required property string rowId
        required property string title
        width: settingsList.width
        height: rowType === "header" ? Tokens.sectionHeight : Tokens.rowHeight
        GroupHeader {
          visible: setCell.rowType === "header"
          title: SettingsModel.sectionLabel(setCell.title)
          width: parent.width
        }
        SettingRow {
          readonly property var setting: setCell.rowType === "setting" ? SettingsModel.byId(setCell.rowId.slice(4)) : null
          visible: setCell.rowType === "setting"
          width: parent.width
          entry: setting
          accessory: setting ? (setting.type === "hotkey" ? view.prettyChord(settingsStore.value(setting)) : SettingsModel.accessory(setting, settingsStore.ctx)) : ""
          selected: view.panel.selection === setCell.rowId
          onClicked: view.panel.choose(setCell.rowId, true)
          onOpened: view.primary()
        }
      }
    }
  ]

  SettingDetail {
    id: detail
    anchors.fill: parent
    entry: view.selected
    store: settingsStore
    confirm: function (spec, fn) {
      view.panel.confirm(spec, fn)
    }
    onDone: view.query.forceActiveFocus()
    onToast: function (text) {
      view.panel.toast.show(text)
    }
  }
}
