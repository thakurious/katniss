import QtQuick
import Quickshell
import "Katniss"
import "Katniss/LucidePaths.js" as Lucide

// Token specimen (Phase 17): every colour token on the panel, the type scale and every icon, saved as one
// picture so a theme's derivation can be looked at. Offscreen only.
ShellRoot {
  id: shell
  readonly property string out: Quickshell.env("HARNESS_OUT")
  readonly property var colorNames: ["window", "surface1", "surface2", "selected", "raised", "border", "borderStrong", "text", "textSecondary", "textTertiary", "accent", "accentText", "accentSoft", "textOnAccent", "focus", "success", "successSoft", "warning", "warningSoft", "danger", "dangerSoft", "info", "infoSoft"]
  readonly property var styles: ["query", "titleLg", "heading", "subheading", "rowTitle", "body", "label", "caption", "section", "keycap", "code", "numeric", "numericLg"]

  FloatingWindow {
    id: win
    visible: true
    color: Theme.background
    implicitWidth: 1500
    implicitHeight: 1180

    Rectangle {
      id: sheet
      anchors.fill: parent
      color: Tokens.window

      Column {
        x: 24
        y: 20
        spacing: 18

        Text {
          text: "Katniss tokens · " + Tokens.model.mode + " · sans " + Type.sans + " · mono " + Type.mono
          color: Tokens.text
          Component.onCompleted: Type.apply(this, Type.heading)
        }

        Flow {
          width: 1450
          spacing: 8
          Repeater {
            model: shell.colorNames
            delegate: Rectangle {
              required property string modelData
              width: 172
              height: 64
              radius: Tokens.radiusMd
              color: Tokens.window
              border.color: Tokens.border
              Rectangle {
                anchors.fill: parent
                anchors.margins: 1
                radius: Tokens.radiusMd
                color: Tokens[modelData]
              }
              Text {
                x: 8
                y: 8
                text: parent.modelData
                color: /Soft$|surface|selected|raised|border|window/.test(parent.modelData) ? Tokens.text : (parent.modelData === "accent" ? Tokens.textOnAccent : (parent.modelData === "textOnAccent" ? Tokens.accent : Tokens.window))
                Component.onCompleted: Type.apply(this, Type.label)
              }
              Text {
                x: 8
                y: 36
                text: String(Tokens[parent.modelData])
                color: /Soft$|surface|selected|raised|border|window/.test(parent.modelData) ? Tokens.textSecondary : (parent.modelData === "accent" ? Tokens.textOnAccent : (parent.modelData === "textOnAccent" ? Tokens.accent : Tokens.window))
                Component.onCompleted: Type.apply(this, Type.numeric)
              }
            }
          }
        }

        Row {
          spacing: 32
          Column {
            spacing: 6
            Repeater {
              model: shell.styles
              delegate: Row {
                required property string modelData
                spacing: 12
                Text {
                  width: 96
                  text: parent.modelData
                  color: Tokens.textTertiary
                  Component.onCompleted: Type.apply(this, Type.caption)
                }
                Text {
                  text: parent.modelData === "section" ? "This week · 12" : "Orbit royalty ingestion 152.4 cm 04:32"
                  color: Tokens.text
                  Component.onCompleted: Type.apply(this, Type[parent.modelData])
                }
              }
            }
          }
          Column {
            spacing: 8
            Repeater {
              model: ["", "accent", "success", "warning", "danger", "info"]
              delegate: Rectangle {
                required property string modelData
                width: tagText.implicitWidth + 12
                height: 20
                radius: Tokens.radiusXs
                color: Tokens.toneSoft(modelData)
                Text {
                  id: tagText
                  anchors.centerIn: parent
                  text: parent.modelData === "" ? "Neutral" : parent.modelData
                  color: Tokens.tone(parent.modelData)
                  Component.onCompleted: Type.apply(this, Type.label)
                }
              }
            }
          }
        }

        Flow {
          width: 1450
          spacing: 4
          Repeater {
            model: Object.keys(Lucide.paths)
            delegate: Rectangle {
              required property string modelData
              width: 106
              height: 46
              radius: Tokens.radiusSm
              color: Tokens.surface1
              Icon {
                anchors.horizontalCenter: parent.horizontalCenter
                y: 6
                name: parent.modelData
                color: Tokens.text
              }
              Text {
                anchors.horizontalCenter: parent.horizontalCenter
                y: 27
                width: 100
                horizontalAlignment: Text.AlignHCenter
                elide: Text.ElideRight
                text: parent.modelData
                color: Tokens.textTertiary
                font.pixelSize: 9
                font.family: Type.sans
              }
            }
          }
        }
      }
    }
  }

  Timer {
    interval: 1500
    running: true
    onTriggered: {
      var t = {}
      for (var i = 0; i < shell.colorNames.length; i++)
        t[shell.colorNames[i]] = String(Tokens[shell.colorNames[i]])
      // Every QML token must equal ThemeModel's value (a property QML silently leaves at its default, like
      // `onAccent` was, shows up here).
      var mismatch = []
      for (var j = 0; j < shell.colorNames.length; j++) {
        var q = shell.colorNames[j], key = q === "textOnAccent" ? "onAccent" : q
        var m = Tokens.model[key]
        if (!Qt.colorEqual(Tokens[q], Qt.rgba(m[0], m[1], m[2], m[3])))
          mismatch.push(q)
      }
      console.log("HARNESS tokens " + JSON.stringify({"mismatch": mismatch, "mode": Tokens.model.mode, "sans": Type.sans, "mono": Type.mono, "inter": Type.interInstalled, "icons": Object.keys(Lucide.paths).length, "tokens": t}))
      sheet.grabToImage(function (r) {
        r.saveToFile(shell.out)
        Qt.quit()
      })
    }
  }
}
