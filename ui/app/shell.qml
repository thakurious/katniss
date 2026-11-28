pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import "Katniss"

// panel-app: search, Quick Look, Onboarding (Settings live in the panel, D26). Separate process
// so a bug here cannot take down omarchy-shell (UI-DESIGN §1 / F18).
ShellRoot {
  id: rootShell
  property string surface: {
    var s = Quickshell.env("KATNISS_PANEL_SURFACE")
    return (s && s.length) ? s : "search"
  }
  // Folders Continue sets onboarded so indexing can start; keep the wizard
  // until Done instead of swapping this window to search.
  property bool wizardOpen: false

  Client {
    id: client
    clientName: "app"
    onConfigArrived: function (cfg) {
      if (cfg && cfg.onboarded === false)
        rootShell.wizardOpen = true
    }
  }

  FloatingWindow {
    id: main
    visible: rootShell.surface === "search" || rootShell.surface === "onboarding"
    title: "Katniss"
    // Onboarding takes the panel's window size (design system: Katniss views → Onboarding).
    implicitWidth: {
      if (rootShell.surface === "onboarding" || rootShell.wizardOpen || (client.config && client.config.onboarded === false))
        return Tokens.windowWidth
      return 1040
    }
    implicitHeight: {
      if (rootShell.surface === "onboarding" || rootShell.wizardOpen || (client.config && client.config.onboarded === false))
        return Tokens.windowHeight
      return 700
    }
    color: Tokens.window

    Loader {
      id: mainLoader
      anchors.fill: parent
      focus: true
      sourceComponent: {
        if (rootShell.surface === "onboarding" || rootShell.wizardOpen || (client.config && client.config.onboarded === false))
          return onboardingComp
        return searchComp
      }
    }
  }

  FloatingWindow {
    id: look
    visible: rootShell.surface === "quicklook"
    title: "Katniss Quick Look"
    implicitWidth: 1200
    implicitHeight: 800
    color: Tokens.window
    QuickLook {
      id: quickLook
      // The search window's selection and preview: ← / → walk its results.
      readonly property SearchWindow search: mainLoader.item as SearchWindow
      anchors.fill: parent
      client: client
      row: search && search.session.selectedRow ? search.session.selectedRow : ({})
      preview: search ? search.session.preview : ({})
      total: search ? search.resultIds.length : 0
      position: search ? search.resultIds.indexOf(search.session.selection) + 1 : 0
      onClosed: look.visible = false
      onStep: function (by) {
        if (search)
          search.lookStep(by)
      }
    }
  }

  Component {
    id: searchComp
    SearchWindow {
      client: client
      onQuickLookRequested: {
        look.visible = true
        quickLook.forceActiveFocus()
      }
    }
  }
  Component {
    id: onboardingComp
    Onboarding {
      client: client
      onFinished: {
        rootShell.wizardOpen = false
        rootShell.surface = "search"
      }
    }
  }
}
