import QtQuick
import "DeskModel.js" as DeskModel
import "Fmt.js" as Fmt

// The Process Monitor detail (05-views-panel → Process Monitor): the name and how many processes, the command line
// in `code`, a metrics block (Metrics, as an extension's `metrics` block) of four 60 s sparklines (CPU, GPU, memory, disk; from `proc_detail`, refreshed each
// sample) with tabular values, then Properties (PSS, Threads, Started, Scope, GPU engines). Ending one asks with the
// panel's ConfirmSheet (ProcsView); a process Katniss won't end says why here.
Item {
  id: root
  property var row: null
  property var detail: ({})
  property string armed: ""
  property string notice: ""
  property real now: Date.now() / 1000
  readonly property bool needsName: root.row !== null && root.row.protected === true && root.row.kill_refused !== true
  // Kept for callers: the typed-name field went when ending moved to the ConfirmSheet (Phase 17.F).
  readonly property string typed: ""
  readonly property bool confirmFocus: false
  signal confirmAccepted
  signal escaped

  function focusConfirm() {
  }

  function series(key) {
    var h = root.detail && (root.row && root.row.pids && root.row.pids.length > 1 ? root.detail.app_history : root.detail.history) || []
    return h.map(function (p) {
      return key === "disk" ? p.disk : (key === "ram" ? p.ram : p[key])
    })
  }

  readonly property string engines: {
    var e = (root.detail && root.detail.engines) || []
    var names = {
      "rcs": "Render",
      "ccs": "Compute",
      "vcs": "Video",
      "vecs": "Video enhance",
      "bcs": "Copy"
    }
    return e.filter(function (x) {
      return x.busy > 0.05
    }).map(function (x) {
      return (names[x.engine] || x.engine) + " " + DeskModel.pct(x.busy)
    }).join(" · ")
  }

  DetailFrame {
    anchors.fill: parent
    visible: root.row !== null
    swapKey: root.row ? (root.row.key || "") : ""

    DetailHead {
      width: parent.width
      title: root.row ? root.row.name : ""
      subtitle: DeskModel.procSubtitle(root.row)
      tags: {
        if (!root.row)
          return []
        if (root.row.kill_refused)
          return [{
              "text": "Can't end",
              "tone": "danger"
            }]
        if (root.row.protected)
          return [{
              "text": "Protected",
              "tone": "warning"
            }]
        return []
      }
    }

    // The command line (`.tw-codeblock`).
    Rectangle {
      width: parent.width
      visible: cmd.text.length > 0
      height: cmd.implicitHeight + Tokens.px(16)
      radius: Tokens.radiusSm
      color: Tokens.window
      border.width: 1
      border.color: Tokens.border
      Text {
        id: cmd
        x: Tokens.px(12)
        y: Tokens.px(8)
        width: parent.width - Tokens.px(24)
        text: root.detail && root.detail.cmdline ? root.detail.cmdline : ""
        textFormat: Text.PlainText
        wrapMode: Text.WrapAnywhere
        maximumLineCount: 4
        elide: Text.ElideRight
        color: Tokens.text
        font.family: Type.code.family
        font.pixelSize: Type.code.size
        lineHeightMode: Text.FixedHeight
        lineHeight: Type.code.lineHeight
      }
    }

    // The metrics block: four 60 s sparklines side by side, drawn by the `metrics` block's own component (Metrics,
    // MetricTile), so the Process Monitor and an extension's metrics look the same.
    Metrics {
      width: parent.width
      items: [{
          "label": "CPU",
          "value": DeskModel.pct(root.row ? root.row.cpu : null),
          "sparkline": root.series("cpu"),
          "max": 100,
          "samples": 60
        }, {
          "label": "GPU",
          "value": DeskModel.pct(root.row ? root.row.gpu : null),
          "sparkline": root.series("gpu"),
          "max": 100,
          "samples": 60
        }, {
          "label": "Memory",
          "value": DeskModel.bytes(root.row ? root.row.ram : null),
          "sparkline": root.series("ram"),
          "samples": 60
        }, {
          "label": "Disk",
          "value": root.row ? DeskModel.rate(root.row.disk_read, root.row.disk_write) : "—",
          "sparkline": root.series("disk"),
          "samples": 60
        }]
    }

    Rectangle {
      width: parent.width
      height: 1
      color: Tokens.border
    }

    PropGrid {
      width: parent.width
      items: {
        var d = root.detail || {}
        var r = root.row || {}
        return [{
            "label": "PSS",
            "value": d.pss ? DeskModel.bytes(d.pss) : ""
          }, {
            "label": "Threads",
            "value": d.threads ? String(d.threads) : ""
          }, {
            "label": "Started",
            "value": d.started ? Fmt.dayTime(d.started, root.now) : ""
          }, {
            "label": "Scope",
            "value": r.app_id || "",
            "mono": true
          }, {
            "label": "GPU engines",
            "value": root.engines
          }, {
            "label": "GPU memory",
            "value": r.vram ? DeskModel.bytes(r.vram) : ""
          }, {
            "label": "PID",
            "value": r.pids && r.pids.length ? r.pids.slice(0, 8).join(", ") + (r.pids.length > 8 ? "…" : "") : "",
            "mono": true
          }]
      }
    }

    PaneCallout {
      width: parent.width
      visible: !!(root.row && root.row.kill_refused)
      tone: "danger"
      text: "Katniss won't end this one: it's part of your session or another user's."
    }

    PaneCallout {
      width: parent.width
      visible: root.notice.length > 0
      tone: "warning"
      text: root.notice
    }
  }

  EmptyState {
    visible: root.row === null
    anchors.centerIn: parent
    width: parent.width - 48
    icon: "activity"
    title: "Nothing selected"
    detail: "Tab changes the sort: CPU, GPU, memory, disk."
  }
}
