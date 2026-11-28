import QtQuick
import "Katniss"

// panel-app's search window (the panel's search in a window of its own), on the design system's tokens. Ctrl Y opens
// Quick Look on the selection (Space types, design system → Keyboard); Quick Look's ← / → walk the results here.
Item {
  id: root
  required property var client
  property alias queryText: query.text
  readonly property alias session: session
  signal quickLookRequested

  // The selectable results, for Quick Look's "3 of 12".
  readonly property var resultIds: {
    var out = []
    var m = root.client.rows
    for (var i = 0; m && i < m.count; i++)
      if (m.get(i).rowType === "row")
        out.push(m.get(i).rowId)
    return out
  }

  // Quick Look's ← / →: the previous / next result, and its preview.
  function lookStep(by) {
    session.moveSelection(by)
    if (session.selectedRow && session.selectedRow.segment_id)
      root.client.quickLook(session.selectedRow.segment_id)
  }
  width: 1040
  height: 700

  SearchSession {
    id: session
    client: root.client
  }

  Connections {
    target: root.client
    function onSearchArrived(g, meaning) {
      session.onSearchArrived(meaning)
    }
    function onPreviewArrived(msg) {
      session.preview = msg
    }
  }

  Column {
    anchors.fill: parent
    spacing: 0

    QueryField {
      id: query
      width: parent.width
      codeMode: session.codeMode
      hybridPending: session.phase === "words"
      onTextEdited: session.setQuery(text)
      onKeyPressed: function (event) {
        var ctrl = event.modifiers & Qt.ControlModifier
        if (event.key === Qt.Key_Down) {
          session.moveSelection(1)
          event.accepted = true
        } else if (event.key === Qt.Key_Up) {
          session.moveSelection(-1)
          event.accepted = true
        } else if (event.key === Qt.Key_Tab) {
          session.toggleCode()
          event.accepted = true
        } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && ctrl) {
          client.revealRow(session.selectedRow)
          event.accepted = true
        } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
          client.openRow(session.selectedRow)
          event.accepted = true
        } else if (ctrl && event.key === Qt.Key_Y) {
          if (session.selectedRow && session.selectedRow.segment_id)
            client.quickLook(session.selectedRow.segment_id)
          root.quickLookRequested()
          event.accepted = true
        } else if (ctrl && event.key === Qt.Key_C && session.navigated) {
          client.copyPath(session.selectedRow)
          event.accepted = true
        }
      }
    }

    FilterBar {
      id: filters
      width: parent.width
      // The query's strong results per kind, as upstream's kind buttons
      // (`SearchWindow.swift:208`), not the index totals.
      counts: client.counts
      // Dim kinds with no result once the query's file counts are known (also on the Code
      // tab, which keeps them); a query typed on the Code tab only knows the Code count.
      dimEmpty: Object.keys(client.counts || {}).some(function (k) {
        return k !== "code"
      })
      showCode: !!(client.config && client.config.code_roots && client.config.code_roots.length)
      onPicked: function (kind) {
        client.kinds = filters.kindsFor(kind)
        session.codeTab = kind === "code"
        if (session.query.length)
          session.setQuery(session.query)
      }
    }

    Rectangle {
      width: parent.width
      height: 1
      color: Tokens.border
    }

    Item {
      width: parent.width
      height: parent.height - query.height - filters.height - 1 - statusBar.height

      Column {
        visible: session.phase === "empty"
        anchors.centerIn: parent
        width: Math.min(560, parent.width - 40)
        spacing: 8
        Text {
          width: parent.width
          horizontalAlignment: Text.AlignHCenter
          text: "Describe it. Dig it up."
          color: Tokens.text
          Component.onCompleted: Type.apply(this, Type.titleLg)
        }
        Text {
          width: parent.width
          horizontalAlignment: Text.AlignHCenter
          wrapMode: Text.WordWrap
          text: "Type what you remember in the search field above: what's in it, what it looks or sounds like, or words from it."
          color: Tokens.textSecondary
          Component.onCompleted: Type.apply(this, Type.body)
        }
        Text {
          width: parent.width
          horizontalAlignment: Text.AlignHCenter
          text: "Try"
          color: Tokens.textSecondary
          topPadding: 18
          Component.onCompleted: Type.apply(this, Type.section)
        }
        Flow {
          width: parent.width
          spacing: 8
          Repeater {
            model: ["a screenshot of an error message", "receipt", "whiteboard notes", "someone laughing", "a dog on the beach", "slides about the budget"]
            delegate: Chip {
              required property string modelData
              label: modelData
              onActivated: {
                query.text = modelData
                session.setQuery(modelData)
              }
            }
          }
        }
      }

      Row {
        visible: session.phase !== "empty"
        anchors.fill: parent

        ListView {
          id: results
          width: parent.width - 325
          height: parent.height
          model: client.rows
          clip: true
          reuseItems: true
          cacheBuffer: 240

          // Keep the selected row in view as the arrows move it (upstream ScrollViewReader
          // scrollTo): the smallest scroll, with a group's header when its first row is picked.
          function reveal(rowId) {
            for (var i = 0; i < count; i++) {
              if (model.get(i).rowId !== rowId)
                continue
              if (i > 0 && model.get(i - 1).rowType === "header")
                positionViewAtIndex(i - 1, ListView.Contain)
              positionViewAtIndex(i, ListView.Contain)
              return
            }
          }

          Connections {
            target: session
            function onSelectionChanged() {
              var id = session.selection
              Qt.callLater(function () {
                results.reveal(id)
              })
            }
          }
          delegate: Item {
            width: ListView.view.width
            height: model.rowType === "row" ? (session.codeMode ? 46 : 176) : (model.rowType === "header" ? 28 : 26)
            GroupHeader {
              visible: model.rowType === "header"
              title: model.title
              width: parent.width
            }
            WeakerFold {
              visible: model.rowType === "fold"
              width: parent.width
              count: model.count
              expanded: client.showWeaker
              selected: session.selection === model.rowId
              onToggled: {
                client.showWeaker = !client.showWeaker
                session.selection = client.weakerId
                session.navigated = true
              }
            }
            ResultRow {
              visible: model.rowType === "row"
              width: parent.width
              row: model
              selected: session.selection === model.rowId
              onClicked: {
                session.selection = model.rowId
                session.navigated = true
                session.pickSelected()
              }
              onOpened: client.openRow(model)
            }
          }
        }

        Rectangle {
          width: 1
          height: parent.height
          color: Tokens.border
        }

        PreviewPane {
          width: 324
          height: parent.height
          preview: session.preview
          row: session.selectedRow
          query: session.query
        }
      }
    }

    Rectangle {
      id: statusBar
      width: parent.width
      height: Tokens.px(32)
      color: Tokens.window
      Rectangle {
        width: parent.width
        height: 1
        color: Tokens.border
      }
      Text {
        anchors.verticalCenter: parent.verticalCenter
        anchors.left: parent.left
        anchors.leftMargin: Tokens.space4
        text: client.bannerText.length ? client.bannerText : (client.connected ? (client.state || "Ready") : "Katniss's index isn't running")
        color: Tokens.textSecondary
        Component.onCompleted: Type.apply(this, Type.caption)
      }
    }
  }
}
