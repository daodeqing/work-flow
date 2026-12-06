# Work Flow for Omarchy Quattro

![Work Flow for Omarchy Quattro](preview.png)

Native [Omarchy Quattro](https://github.com/omacom/omarchy) Quickshell plugin for **[Work Flow](https://github.com/daodeqing/work-flow)** — a live, local-first AI collaboration cockpit that tracks **Codex**, **Claude**, **Antigravity**, and **T3** activity flowing into your repositories alongside **Red / Yellow / Green** project health, open PR/issue status, keyboard-first idea capture, and instant 24-theme synchronization.

## Features

- **Top Bar Health Capsule (`bar-widget`)**: Displays `WF` with a live SSE activity pulse and color-coded project health counts (**Red** for open issues or ≥10 days idle, **Yellow** for open PRs, **Green** for active healthy repos). Right-clicking opens the full WebApp directly.
- **Animated 3-Column Flow Overview (`Panel.qml`)**: Interactive **AI Clients → Focus Projects → Delivery & Focus** graph with real-time SSE pulses, curved animated flow lines, hover node tracing, one-click terminal jump (`omarchy-launch-terminal`), Handoff Capsule copy (`wl-copy`), and inline idea capture.
- **Keyboard-First Overlays (`Overlay.qml`)**:
  - **Capture Idea**: Bind an idea to any tracked project with `Tab`, save on `Enter`, dismiss with `Esc`.
  - **Project Spotlight**: Filter repos with instant fuzzy match, `Enter` to open a terminal in the repo, or `Ctrl+Enter` to jump to the WebApp.
- **Live Multi-Language (`i18n/`)**: Follows Omarchy's language setting (`Setup > Region > Language`) live via `Commons.Translations`, shipping **English** (`en.json`) and **Simplified Chinese** (`zh-CN.json`).
- **24-Theme Live Sync**: Installs a non-blocking drop-in hook in `~/.config/omarchy/hooks/theme-set.d/work-flow-theme-set` so switching Omarchy themes updates the Work Flow WebApp (`http://127.0.0.1:18420/?surface=omarchy`) instantaneously via SSE.

## Requirements

- **Omarchy Quattro** (`omarchy-shell` / Quickshell)
- **Work Flow Backend (`wp-hub` & `wp-mcp`)**: Local Rust daemon downloaded from [daodeqing/work-flow Releases](https://github.com/daodeqing/work-flow/releases) with `SHA256SUMS-omarchy.txt` verification by `scripts/install.sh` (or built from source if `cargo` and `pnpm` are present)
- **Optional Tools**:
  - `gh` CLI (for GitHub PR / Issue sync)
  - `wl-copy` (to copy project Handoff Capsules from the popup action bar)

## Installation

```bash
# 1. Install and enable the native Omarchy shell plugin
omarchy plugin add https://github.com/daodeqing/omarchy-work-flow.git --enable

# 2. Install wp-hub + wp-mcp daemon, systemd user service, theme hook, and WebApp launcher
~/.config/omarchy/plugins/daodeqing.work-flow/scripts/install.sh

# 3. Add the widget to your bar (optional if already placed automatically)
omarchy bar put daodeqing.work-flow --section centerEnd
```

### Optional Hyprland Keybindings (Omarchy Quattro)

Add one line to `~/.config/hypr/bindings.lua`:

```lua
dofile(os.getenv("HOME") .. "/.config/omarchy/plugins/daodeqing.work-flow/hypr/bindings.lua")
```

Default bindings provided in `hypr/bindings.lua`:
- `Super + Alt + I` — Instant Idea Capture overlay
- `Super + Alt + P` — Project Health Spotlight overlay
- `Super + Alt + W` — Focus or open the Work Flow WebApp

## Settings

Configure `daodeqing.work-flow` in Omarchy's plugin settings:
- **`hubUrl`** *(default `http://127.0.0.1:18420`)*: Local `wp-hub` HTTP endpoint.
- **`refreshIntervalSec`** *(default `30`, range `10–300`)*: Polling fallback interval alongside real-time SSE updates.
- **`showGreenCount`** *(default `true`)*: Show healthy green project count in the top bar capsule.

## Local-First & Privacy

All session indexing, SQLite storage (`~/.local/share/work-platform/`), and HTTP/SSE APIs run strictly on `127.0.0.1:18420`. The plugin sends no telemetry and only talks to the configured local `wp-hub` daemon (plus optional user-initiated GitHub links in your browser).

Quick idea capture in both the bar popup and fullscreen overlay defaults to unbound local capture (`auto_match_project: false`). If you configure Decisions AI provider credentials in Work Flow settings and explicitly opt in to **External AI** matching, `wp-hub` sends the idea text along with candidate project names, descriptions, next actions, and recent handoff summaries to your configured provider endpoint (shown directly in the capture UI before you submit).

## Uninstall

```bash
# Remove systemd service, wp-hub/wp-mcp binaries, theme hook, and desktop launcher
~/.config/omarchy/plugins/daodeqing.work-flow/scripts/uninstall.sh

# Add --purge-data if you also want to delete ~/.local/share/work-platform/
# ~/.config/omarchy/plugins/daodeqing.work-flow/scripts/uninstall.sh --purge-data

# Remove the Omarchy shell plugin
omarchy plugin remove daodeqing.work-flow
```

## License

MIT — see [LICENSE](LICENSE).
