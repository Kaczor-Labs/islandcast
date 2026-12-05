-- Islandcast's lines for $XDG_CONFIG_HOME/hypr/bindings.lua on Omarchy 4.6. Copy them; this file is not loaded.
dofile("/usr/share/islandcast/hypr/islandcast.lua")

-- Launcher: Islandcast takes Omarchy's menu chord, and the root menu gets a chord of its own.
o.rebind("SUPER + SPACE", "Islandcast launcher", "islandcast toggle launcher")
o.bind("SUPER + ALT + M", "Omarchy menu", { menu = "root" })
o.bind("SUPER + ALT + I", "Islandcast overview", "islandcast toggle overview")

-- Features Islandcast owns after islandcast-omarchy-setup.
o.rebind("SUPER + CTRL + V", "Clipboard history", "islandcast toggle clipboard")
o.rebind("SUPER + CTRL + E", "Emoji picker", "islandcast toggle emoji")
o.rebind("SUPER + CTRL + X", "AI usage", "islandcast toggle ai-usage")
