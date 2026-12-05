# Work Flow

A 100% Local-First personal multi-agent control-plane hub (`wp-hub` + `wp-mcp`) with a lightweight static-Rust cloud relay & mobile PWA (`wp-relay`). Execution stays in native clients (Antigravity, Codex, Cindy/CindyGlobal, Claude, Hermes, T3); Work Flow manages ideas, projects, SSOT rules/skills, progress tracking, GitHub sync, and read-only session search with zero external LLM or model-proxy coupling.

[Interface previews and brand assets](docs/media/work-flow/README.md)

## Repository Layout

- `crates/wp-core`: SQLite WAL+FTS5 storage, Markdown workspaces, Git CLI wrapper, managed-block SSOT sync, `toml_edit`/JSON MCP injectors, read-only session indexers, analytics & slimming.
- `crates/wp-hub`: Local `axum` daemon (`127.0.0.1:18420`) with embedded desktop/mobile SPA, REST API, SSE, Streamable HTTP MCP, and relay delta-sync client.
- `crates/wp-desktop`: Native Windows desktop app (`WorkPlatform.exe`, WebView2 + system tray, zero console window) embedding `wp-hub`.
- `crates/wp-mcp`: `stdio` JSON-RPC 2.0 MCP server (`capture_idea`, `get_project_context`, `handoff_update`, `search_memory`).
- `crates/wp-relay`: Static `x86_64-unknown-linux-musl` cloud relay & `/m` mobile PWA (< 5 MiB RSS).
- `web/`: React 19 + TypeScript + Vite + Tailwind v4 UI (`dist/` for `wp-hub`, `dist-relay/` for `wp-relay`).
- `scripts/`: Toolchain setup (`env.ps1`), decoupling/secret check (`check_decoupling.py`), RSS/CPU benchmark (`measure_rss.ps1`).
- `deploy/`: `systemd` unit (`wp-relay.service`), Caddy & Nginx reverse-proxy templates, parameterized deploy script (`deploy_relay.ps1`).
- `omarchy/plugin/`: Native [Omarchy Quattro](https://github.com/omacom/omarchy) Quickshell plugin (`bar-widget` + `overlay` + `systemd` `wp-hub.service` + live `theme-set` hook), published standalone at [daodeqing/omarchy-work-flow](https://github.com/daodeqing/omarchy-work-flow).
- `docs/ARCHITECTURE.md`: Full architecture, protocol, client format protections, tradeoffs, and benchmarks.

## Omarchy Quattro Plugin (Arch Linux / Hyprland)

```bash
omarchy plugin add https://github.com/daodeqing/omarchy-work-flow.git --enable
~/.config/omarchy/plugins/daodeqing.work-flow/scripts/install.sh
```

## Windows Toolchain & Build Order

All local tools (`rustup`, `cargo`, `zig`, `ms-playwright`) are isolated under `D:\tools\work platform`. On Windows, invoke PowerShell scripts with `-ExecutionPolicy Bypass` and use `pnpm.cmd`:

```powershell
# 1. Build web bundles first (embedded into wp-hub and wp-relay at compile time)
pnpm.cmd --dir web install --frozen-lockfile
pnpm.cmd --dir web build
pnpm.cmd --dir web build:relay

# 2. Load isolated toolchain env and build/test Rust workspace
powershell -ExecutionPolicy Bypass -Command ". .\scripts\env.ps1; cargo fmt --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace"
powershell -ExecutionPolicy Bypass -Command ". .\scripts\env.ps1; cargo build --release --workspace"
# Launch native Windows desktop app (double-click or run):
.\target\release\WorkPlatform.exe
```

Cross-compile `wp-relay` for Linux (`x86_64-unknown-linux-musl`):

```powershell
powershell -ExecutionPolicy Bypass -Command ". .\scripts\env.ps1; `$env:PATH = 'D:\tools\work platform\zig;' + `$env:PATH; cargo zigbuild --release --target x86_64-unknown-linux-musl -p wp-relay"
```

## Verification & Benchmarks

```powershell
python tests/fixtures/generate_fixtures.py --check
python scripts/check_decoupling.py
powershell -ExecutionPolicy Bypass -File scripts\measure_rss.ps1
python tests/e2e/run_e2e.py --hub-bin target/release/wp-hub.exe --mcp-bin target/release/wp-mcp.exe --relay-bin target/release/wp-relay.exe
```

## Cloud Relay Deployment (`deploy/`)

Deploy `wp-relay` to an Ubuntu VPS using `deploy/deploy_relay.ps1` (supports `-DryRun`; prompts for the Bearer token at runtime without persisting credentials), paired with `deploy/wp-relay.service` and `deploy/Caddyfile.wp-relay` (or `deploy/nginx-wp-relay.conf`).

**Security Reminder**: After initial provisioning, rotate the server SSH password, switch to key-only SSH authentication, open only required ports (`443`/`80` with TLS) in the cloud console firewall, and rotate `WP_RELAY_TOKEN_HASH` periodically.
