-- Hyprland 0.56 Lua. Keys verified against /usr/share/hypr/stubs/hl.meta.lua
-- HL.LayerRuleSpec: match, blur, ignore_alpha, no_anim, animation.
-- Production plugin id io.github.thakurious.katniss; IPC target is `katniss-panel`.

hl.layer_rule({
  match = { namespace = "^katniss-panel-(panel|popup)$" },
  no_anim = true,
  animation = "none",
  blur = true,
  ignore_alpha = 0.3,
})

-- Quickshell reports class org.quickshell; match the window title.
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

o.bind("SUPER + D", "Katniss search", "omarchy-shell katniss-panel toggle")
