-- Hyprland 0.56 Lua. Keys from hl.window_rule examples in /usr/share/hypr/hyprland.lua.
-- UI-DESIGN §7: float and center the 1040×700 search window.

-- Quickshell 0.3.1 reports class `org.quickshell`; appId is readonly, so match title.
hl.window_rule({
  name = "katniss-panel-app",
  match = { title = "^Katniss$" },
  float = true,
  size = "1040 700",
})
hl.window_rule({
  name = "katniss-panel-quicklook",
  match = { title = "^Katniss Quick Look$" },
  float = true,
  size = "1200 800",
})
