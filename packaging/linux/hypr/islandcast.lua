-- Islandcast for Hyprland 0.56+ (Lua config). Installed as /usr/share/islandcast/hypr/islandcast.lua.
-- bindings.lua loads it with dofile; looknfeel.lua may load it again for M.glass().
local M = {}

-- No compositor fade or slide: the island animates itself.
hl.layer_rule({ match = { namespace = "^islandcast$" }, no_anim = true, animation = "none" })

-- Settings is an ordinary window; float it in the middle of the screen.
hl.window_rule({ match = { title = "^Islandcast Settings$" }, float = true, center = true })

-- The rules above load again with every config load. The start handler registers once, however
-- often the file is loaded.
if not _G.islandcast_started then
  _G.islandcast_started = true

  -- Hand the session's Wayland variables to systemd first, then start. One command, in order:
  -- a unit started before the variables arrive would have no display to open.
  hl.on("hyprland.start", function()
    hl.exec_cmd("dbus-update-activation-environment --systemd WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE"
      .. " XDG_CURRENT_DESKTOP && systemctl --user start islandcast.service")
  end)
end

-- Opt in: frosted glass behind the island.
-- This turns blur on for the WHOLE session: every see-through window and popup gets it, not only the island.
function M.glass()
  local ok, omarchy_glass = pcall(require, "default.hypr.glass")
  if ok and type(omarchy_glass) == "function" then
    omarchy_glass() -- Omarchy's own settings; does nothing under software rendering
  else
    hl.config({ decoration = { blur = { -- Omarchy 4.6's eleven values, for Hyprland without Omarchy
      enabled = true, size = 4, passes = 2, new_optimizations = true, xray = false,
      contrast = 1.0, brightness = 0.75, noise = 0.01, vibrancy = 0.35, vibrancy_darkness = 0.35, popups = true,
    } } })
  end
  -- ignore_alpha = 0.2 lets Hyprland blur the translucent glass surfaces while skipping the
  -- transparent envelope pixels and drop shadows (capped <= 0.28 in OBSIDIAN GTK CSS).
  hl.layer_rule({ match = { namespace = "^islandcast$" }, blur = true, ignore_alpha = 0.2 })
end

return M
