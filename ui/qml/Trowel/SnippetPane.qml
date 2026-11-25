pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "DeskModel.js" as DeskModel
import "Fmt.js" as Fmt

// The Snippets detail (05-views-trowel → Snippets): the name, the text with its `{placeholders}` as `accentSoft` tags,
// Properties (Keyword, Used, Last used), and a field for each `{argument:…}` (↵ in a field moves to the next one, then
// pastes). The daemon fills the placeholders when it pastes (P-D33).
Item {
  id: root
  property var snippet: null
  property var values: ({})
  property real now: Date.now() / 1000
  readonly property var args: (root.snippet && root.snippet.arguments) ? root.snippet.arguments : []
  readonly property bool editing: fields.activeIndex >= 0
  signal submit(var args)
  signal escaped

  // Focus the first empty field; false when every argument has a value.
  function focusArguments() {
    for (var i = 0; i < root.args.length; i++)
      if (!String(root.values[root.args[i]] || "").length) {
        fields.focusAt(i)
        return true
      }
    return false
  }

  function complete() {
    for (var i = 0; i < root.args.length; i++)
      if (!String(root.values[root.args[i]] || "").length)
        return false
    return true
  }

  function next(i) {
    if (i + 1 < root.args.length)
      fields.focusAt(i + 1)
    else if (root.complete())
      root.submit(root.values)
  }

  onSnippetChanged: root.values = ({})

  // The body as rich text: placeholders on the accent's soft fill, everything else escaped and kept as typed.
  function bodyHtml(body) {
    var tag = "background-color:" + Tokens.accentSoft + ";color:" + Tokens.accentText
    return DeskModel.parts(body).map(function (p) {
      var t = Fmt.escapeHtml(p.text)
      return p.place ? "<span style=\"" + tag + "\">&#8202;" + t + "&#8202;</span>" : t
    }).join("").replace(/\n/g, "<br>")
  }

  DetailFrame {
    anchors.fill: parent
    visible: root.snippet !== null
    swapKey: root.snippet ? root.snippet.id : null

    DetailHead {
      width: parent.width
      title: root.snippet ? root.snippet.name : ""
    }

    // The text, in a code block (`.tw-codeblock`): `window` fill, a 1 px border, mono 12/18.
    Rectangle {
      width: parent.width
      height: body.implicitHeight + Tokens.px(20)
      radius: Tokens.radiusSm
      color: Tokens.window
      border.width: 1
      border.color: Tokens.border
      Text {
        id: body
        x: Tokens.px(12)
        y: Tokens.px(10)
        width: parent.width - Tokens.px(24)
        textFormat: Text.RichText
        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
        text: root.bodyHtml(root.snippet ? root.snippet.body : "")
        color: Tokens.text
        font.family: Type.code.family
        font.pixelSize: Type.code.size
        lineHeightMode: Text.FixedHeight
        lineHeight: Type.code.lineHeight
      }
    }

    PropGrid {
      width: parent.width
      items: {
        var s = root.snippet || {}
        return [{
            "label": "Keyword",
            "value": s.keyword || "",
            "mono": true
          }, {
            "label": "Used",
            "value": Fmt.times(s.uses)
          }, {
            "label": "Last used",
            "value": s.last_used ? Fmt.dayTime(s.last_used, root.now) : ""
          }]
      }
    }

    // The blanks (`{argument:name}`): a short form in the detail, labels above the fields, ↵ pastes.
    Column {
      id: fields
      width: parent.width
      spacing: Tokens.px(14)
      visible: root.args.length > 0
      property int activeIndex: -1
      // The argument fields by index (each registers itself).
      property var inputs: []

      function focusAt(i) {
        if (fields.inputs[i])
          fields.inputs[i].forceActiveFocus()
      }

      Rectangle {
        width: parent.width
        height: 1
        color: Tokens.border
      }

      Repeater {
        model: root.args
        delegate: Column {
          id: argCell
          required property string modelData
          required property int index
          width: fields.width
          spacing: Tokens.px(6)
          Text {
            text: argCell.modelData
            color: Tokens.textSecondary
            font.family: Type.label.family
            font.pixelSize: Type.label.size
            font.weight: Type.label.weight
            font.features: Type.features
          }
          TextField {
            id: f
            width: parent.width
            height: Tokens.controlHeight
            leftPadding: 10
            rightPadding: 10
            topPadding: 0
            bottomPadding: 0
            verticalAlignment: TextInput.AlignVCenter
            color: Tokens.text
            placeholderTextColor: Tokens.textTertiary
            selectionColor: Tokens.accentSoft
            selectedTextColor: Tokens.text
            font.family: Type.sans
            font.features: Type.features
            font.pixelSize: Type.body.size
            selectByMouse: true
            background: BoxField {
              focused: f.activeFocus
            }
            Component.onCompleted: {
              var list = fields.inputs.slice()
              list[argCell.index] = f
              fields.inputs = list
            }
            onActiveFocusChanged: fields.activeIndex = activeFocus ? argCell.index : (fields.activeIndex === argCell.index ? -1 : fields.activeIndex)
            onTextEdited: {
              var v = root.values
              v[argCell.modelData] = text
              root.values = v
            }
            Keys.onReturnPressed: root.next(argCell.index)
            Keys.onEnterPressed: root.next(argCell.index)
            Keys.onTabPressed: root.next(argCell.index)
            Keys.onEscapePressed: root.escaped()
          }
        }
      }

      Text {
        width: parent.width
        wrapMode: Text.WordWrap
        text: "Fill in the blanks; ↵ on the last one pastes it."
        color: Tokens.textSecondary
        font.family: Type.caption.family
        font.pixelSize: Type.caption.size
        font.features: Type.features
      }
    }
  }

  EmptyState {
    visible: root.snippet === null
    anchors.centerIn: parent
    width: parent.width - 48
    icon: "braces"
    title: "No snippets yet"
    detail: "Ctrl Shift N saves text you type often. {date}, {clipboard} and {argument:name} are filled in when it pastes."
  }
}
