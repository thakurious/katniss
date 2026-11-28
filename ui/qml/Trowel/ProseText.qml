import QtQuick
import "ProseModel.js" as PM

// Phase 17.D (component Prose): one run of inline text (contract 17.C/D/E §1, H), drawn as Qt rich text whose
// spans take the design tokens: strong 600, code mono 12 on surface-2, links accent-text without Qt's default
// blue, citations as small accent chips. Read-only and selectable (drag, then Ctrl C; in the reading zone the drag
// is ProseSelection's, across blocks). `caret` appends the streaming block caret; `caretOn` is its blink phase.
TextEdit {
  id: root
  property string html: ""
  property var style: Type.body
  property bool caret: false
  property bool caretOn: true
  // The reading zone (ExtPane) finds the texts whose links and citations are Tab stops by this.
  readonly property bool proseText: true
  // One selection across blocks (ProseSelection) walks these; what it copies: `copyPrefix` before the text when the
  // selection starts at its start (a list marker, a transcript line's time and speaker), table cells of one `cellRow`
  // a tab apart.
  readonly property bool proseSelectable: true
  readonly property string copyKind: "text"
  property string copyPrefix: ""
  property int cellRow: -1

  readOnly: true
  selectByMouse: true
  wrapMode: TextEdit.Wrap
  textFormat: TextEdit.RichText
  color: Tokens.text
  selectionColor: Tokens.accentSoft
  selectedTextColor: Tokens.text
  font.family: style.family
  font.pixelSize: style.size
  font.weight: style.weight
  font.letterSpacing: style.tracking * style.size
  font.features: style.family === Type.sans ? Type.features : ({})
  text: PM.rich(root.html, {
    "accentText": String(Tokens.accentText),
    "accentSoft": String(Tokens.accentSoft),
    "codeBg": String(Tokens.surface2),
    "mono": Type.mono,
    "codeSize": Type.code.size,
    "citeSize": Tokens.px(10),
    "lineHeight": root.style.lineHeight,
    "caret": root.caret,
    "caretOn": root.caretOn
  })

  HoverHandler {
    cursorShape: root.hoveredLink.length ? Qt.PointingHandCursor : Qt.IBeamCursor
  }
}
