# Work Flow for Omarchy Quattro

Native [Omarchy Quattro](https://github.com/omacom/omarchy) Quickshell plugin for **[Work Flow](https://github.com/daodeqing/work-flow)** — complementing Omarchy's built-in `omarchy.agents` usage widget with **Red / Yellow / Green AI project health tracking**, **instant keyboard-first idea capture**, and **live 24-theme synced workspace**.

## What You Get

- **Top Bar Widget (`bar-widget`)**: Compact `WF` capsule showing live **Red** (open GitHub issues or ≥10d stalled), **Yellow** (open PRs), and **Green** (healthy 14d active) project counts, natively styled with Omarchy `Commons.Color` and `Style`.
- **Keyboard Popup Panel (`Panel.qml`)**: Click the bar capsule to inspect projects sorted `Red → Yellow → Green`, open a project in `omarchy-launch-terminal`, copy its Handoff Capsule to `wl-copy`, cycle status, capture an idea inline, or launch the full Work Flow WebApp.
- **Fullscreen Overlays (`Overlay.qml`)**:
  - `Super + Shift + I` — Instant Idea Capture (`Tab` cycles project binding, `Enter` saves, `Esc` dismisses).
  - `Super + Shift + W` — Project Health Spotlight (`Enter` opens terminal in repo, `Ctrl + Enter` opens WebApp).
- **Live 24-Theme Synced WebApp**: Opens `http://127.0.0.1:18420/?surface=omarchy`, reading `~/.config/omarchy/current/theme/colors.toml` and updating instantaneously via SSE when you switch Omarchy themes (`Super + Ctrl + Space`).

## Quick Install (Omarchy Quattro)

```bash
# 1. Install and enable the native Quickshell plugin
omarchy plugin add https://github.com/daodeqing/omarchy-work-flow.git --enable

# 2. Install wp-hub + wp-mcp daemon, systemd service, theme-set hook & WebApp launcher
~/.config/omarchy/plugins/daodeqing.work-flow/scripts/install.sh
```

### Optional Hyprland Keybindings

Add one line to `~/.config/hypr/bindings.conf`:

```ini
source = ~/.config/omarchy/plugins/daodeqing.work-flow/hypr/bindings.conf
```

## Uninstall

```bash
~/.config/omarchy/plugins/daodeqing.work-flow/scripts/uninstall.sh
omarchy plugin remove daodeqing.work-flow
```
