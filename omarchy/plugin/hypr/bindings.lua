-- Optional Work Flow Hyprland keybindings for Omarchy Quattro
-- Load from ~/.config/hypr/bindings.lua:
--   dofile(os.getenv("HOME") .. "/.config/omarchy/plugins/daodeqing.work-flow/hypr/bindings.lua")

-- Instant Idea Capture overlay
o.bind("SUPER + ALT + I", "Work Flow: capture idea", [=[omarchy-shell shell summon daodeqing.work-flow '{"mode":"idea"}']=])

-- Instant Project Health Spotlight overlay
o.bind("SUPER + ALT + P", "Work Flow: project spotlight", [=[omarchy-shell shell summon daodeqing.work-flow '{"mode":"projects"}']=])

-- Focus or open the theme-synced Work Flow WebApp
o.bind("SUPER + ALT + W", "Work Flow: open workspace", "gtk-launch work-flow")
