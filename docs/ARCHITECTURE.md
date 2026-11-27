# Work Platform — System Architecture & Engineering Design

## 1. Overview & Strict Decoupling Boundary

Work Platform is a 100% Local-First personal multi-agent control-plane hub (`wp-hub` + `wp-mcp`) paired with an optional lightweight cloud relay and mobile PWA (`wp-relay`). Execution continues inside each native client (Antigravity, Codex, Cindy/CindyGlobal, Claude, Hermes, and T3), while the control plane unifies ideas, projects, instructions/skills (SSOT), structured handoff memory, Git WIP snapshots, and read-only session search.

**Strict Decoupling Invariant**:
- Zero calls to any external LLM API or local model-proxy (CPA) endpoint.
- Zero reading, modifying, or monitoring of local network-proxy settings or client model-provider credentials.
- Static and live canary verification (`scripts/check_decoupling.py` and E2E bait-proxy checks) enforce this boundary across Rust, TypeScript, CI, and deployment files.

---

## 2. Local Control Plane vs. 2C 2GB Cloud Relay Split

```text
+--------------------------------------------------+        HTTPS / Bearer Sync        +-----------------------------------------+
| Local Windows Workstation                        |  POST /api/v1/sync (since_seq)    | 2C 2GB Cloud VPS (111.231.12.103)       |
|                                                  | <-------------------------------> |                                         |
|  Native Clients (Antigravity, Codex, Cindy, ...) |                                   |  Caddy / Nginx (:80/:443)               |
|       |  stdio JSON-RPC / HTTP /mcp              |                                   |       | reverse proxy                   |
|       v                                          |                                   |       v                                 |
|  wp-mcp  <--->  wp-hub (127.0.0.1:18420)         |                                   |  wp-relay (127.0.0.1:18430, static musl)|
|                   |-- hub.db (SQLite WAL+FTS5)   |                                   |   |-- relay.db (SQLite WAL)             |
|                   |-- Markdown SSOT & Projects/  |                                   |   |-- Embedded Mobile PWA (/m)          |
|                   |-- Embedded Desktop+Mobile UI |                                   |   '-- Token-gated Webhook             |
+--------------------------------------------------+                                   +-----------------------------------------+
```

### 2.1 Local Components (`wp-core`, `wp-hub`, `wp-mcp`)
- **`crates/wp-core`**: Shared domain core managing SQLite (`rusqlite` WAL + FTS5), plain-text Markdown workspaces (`STATUS.md`, `DECISIONS.md`, `MEMORY.md`, `CHANGELOG.md`, `archive/`), deterministic rule-based context budget & slimming, Git CLI wrappers, managed-block SSOT sync, `toml_edit`/JSON MCP injectors with pre-edit backups, and read-only session indexers.
- **`crates/wp-hub`**: `axum` + `tokio` daemon (`127.0.0.1:18420`) serving embedded `web/dist` assets via `rust-embed`, REST `/api/v1/*`, real-time SSE (`/api/v1/events`), Streamable HTTP MCP (`/mcp`, `/sse`), local directory opener, and background/manual delta sync (`POST /api/v1/relay/sync-now`).
- **`crates/wp-mcp`**: Dedicated `stdio` JSON-RPC 2.0 server (`capture_idea`, `get_project_context`, `handoff_update`, `search_memory`). Proxies to `wp-hub` when online (triggering live UI SSE updates) and falls back directly to `hub.db` WAL when `wp-hub` is offline. Stdout carries JSON-RPC frames only.

### 2.2 Cloud Relay (`wp-relay`) & Delta Sync Protocol
- Designed for a **2C 2GB** Linux VPS (`x86_64-unknown-linux-musl` static binary, < 5 MiB RSS).
- **Bidirectional Delta Sync (`POST /api/v1/sync`)**:
  - `wp-hub` tracks a monotonic cursor `sync_meta.relay_last_seq` (`since_seq`).
  - Outbound payload drains unsynced `local_ideas` (`WHERE relay_seq IS NULL AND local_seq IS NULL`, in batches of 100), a sanitized `projects_snapshot`, and `global_metrics`.
  - **`sanitize_for_relay`**: Before any payload leaves the workstation, `wp-core` strips the user home path, `data_root`, and every project's `local_path` (matching both `\` and `/`, longest-first, case-insensitive on Windows), replacing them with `[local-path]`.
  - **`RelayHttpClient`**: Built directly on `hyper` + `tokio-native-tls` (3s connect timeout, 15s request timeout, 8 MiB response limit) without proxy-env auto-detection.
  - `wp-relay` returns new `remote_ideas` (`seq > since_seq`), `remote_notes`, and `latest_seq`, which `wp-hub` commits idempotently.

---

## 3. Mobile PWA, Authentication & Reverse-Proxy Design

- **Mobile PWA (`web/dist-relay`, route `/m`)**:
  - Ships `manifest.webmanifest` (`start_url: "/m"`, `display: "standalone"`) and `sw.js` (caches static shell assets only; never intercepts `/api/`, `/mcp`, or `/sse`).
  - Prior to token unlock, `/m` renders `#unlock-form` and withholds all project names, metrics, and idea titles from both DOM and unauthenticated endpoints.
  - `GET /healthz` is the only unauthenticated data endpoint, returning `{ "status": "ok", "version": "...", "uptime_sec": N }`.
- **SHA-256 Constant-Time Bearer Auth**:
  - `wp-relay` requires `WP_RELAY_TOKEN_HASH` (64-char hex SHA-256 digest of the Bearer token) via `/etc/wp-relay/relay.env` (`chmod 600`). Plaintext tokens are never persisted on the relay or in `config.toml`.
  - Incoming `Authorization: Bearer <token>` headers are hashed with SHA-256 and compared using `subtle::ConstantTimeEq`. Invalid or missing tokens return `401 Unauthorized`.
- **Reverse Proxy & `ClientIp` Rate-Limiting Note**:
  - `wp-relay` binds strictly to `127.0.0.1:18430` behind Caddy or Nginx (`deploy/Caddyfile.wp-relay`, `deploy/nginx-wp-relay.conf`).
  - Built-in per-IP token-bucket limits (`Webhook`: 60 burst / 1 rps; `Overview`: 120 burst / 4 rps; `Sync`: 60 burst / 2 rps) use `into_make_service_with_connect_info::<SocketAddr>()` and read `ConnectInfo<SocketAddr>` directly without parsing `X-Real-IP`/`X-Forwarded-For`. Consequently, when proxied locally from `127.0.0.1` via Caddy/Nginx, all proxied requests share the `127.0.0.1` bucket. Production deployments should therefore enforce proxy-layer rate limiting (e.g. Nginx `limit_req_zone $binary_remote_addr` + TLS termination on `:443`).

---

## 4. Local Client Formats & Conflict Protections

| Client | Target Files & Format | Safety & Conflict Protection |
|---|---|---|
| **Antigravity** | `~/.gemini/GEMINI.md`, `.agents/rules/*.md`, `config/mcp_config.json`, `antigravity/conversation_summaries.db`, `antigravity/brain/<uuid>/*.md` | Enforces **24,000-byte (`24` KB)** per-file ceiling on rule files before write; treats 0-byte `mcp_config.json` as `{}`; opens `conversation_summaries.db` strictly read-only (`SQLITE_OPEN_READ_ONLY` + `?mode=ro&immutable=1` fallback, zero WAL sidecars) and skips `scratch/` & `.user_uploaded/`. |
| **Codex** | `~/.codex/AGENTS.md`, `config.toml`, `skills/`, `sessions/**/*.jsonl.zst`, `archived_sessions/` | Mutates `[mcp_servers.work-platform]` in `config.toml` exclusively via `toml_edit::DocumentMut`, preserving comments, key order, and existing provider/project sections. Streams `.jsonl.zst` read-only via `ruzstd`. |
| **Cindy & CindyGlobal** | `%APPDATA%/Cindy/codex-home/` & `%APPDATA%/CindyGlobal/codex-home/` (`AGENTS.md`, `AGENTS.md.xdt-managed`, `config.toml`, `sessions/*.jsonl`) | **Never deletes or overwrites `AGENTS.md.xdt-managed`**. Updates `AGENTS.md` strictly inside fenced `<!-- WORK_PLATFORM:MANAGED:START scope="..." version="1" --> ... <!-- WORK_PLATFORM:MANAGED:END -->` markers, preserving all 172+ XDT-managed lines and hand-written notes byte-for-byte; aborts on unclosed markers. |
| **Claude** | `~/.claude.json`, `~/.claude/settings.json`, `~/.claude/projects/<cwd>/*.jsonl`, `~/.claude/skills/` | Updates only `mcpServers` in `~/.claude.json`. **Never touches `~/.claude/settings.json`**. Recursively discovers nested skill packs (`MAX_SCAN_DEPTH = 3`) and indexes session JSONL read-only. |
| **Hermes & `.agents`** | `~/.agents/skills/`, `~/.hermes/skills/` | Uses `symlink_metadata`, Windows `FILE_ATTRIBUTE_REPARSE_POINT`, and `canonicalize` to deduplicate NTFS junctions (preferring canonical non-junction sources) and skip broken junctions gracefully. |
| **T3 (Web)** | Configurable `t3_export_dir/work-platform-rules.md` + clipboard Handoff Capsule | Exports portable Markdown rules and 15-25 line Handoff Capsules (`GET /api/v1/projects/:id/capsule`) without touching browser state. |

**Mandatory Backup & Atomic Rollback**: Every rule sync or MCP registration creates a timestamped backup batch under `<data_root>/backups/<timestamp>/` before writing via temp-file + atomic rename, enabling exact byte-for-byte rollback.

---

## 5. Tech Stack Tradeoffs

1. **Rust (`axum` + `rusqlite` + `rust-embed`) vs. Electron / Python**:
   - *Tradeoff*: Slightly higher initial cross-compilation setup (Zig + `cargo-zigbuild` on Windows for static Linux `musl`) in exchange for single-file deployment, deterministic memory usage (~10 MiB local, ~4 MiB cloud vs. 150+ MiB for Electron/Node), and zero runtime interpreter dependencies on the 2GB VPS.
2. **Git CLI Wrapper vs. `libgit2`**:
   - *Tradeoff*: Spawning `git` avoids linking `libgit2` + `libssh2` + OpenSSL into the core binary and automatically respects the user's native Git identity, hooks, and safe-directory settings.
3. **Custom Inline SVG Charts vs. Charting Libraries**:
   - *Tradeoff*: Implementing lightweight responsive SVG charts in React 19 + TypeScript avoids heavy canvas/D3 dependencies, keeping the gzipped frontend bundle under ~95 KiB while guaranteeing deterministic Playwright/DOM rendering.
4. **`hyper` + `tokio-native-tls` vs. `reqwest`**:
   - *Tradeoff*: Direct `hyper` HTTP/1.1 client code is ~190 lines but guarantees zero implicit proxy environment variable discovery and minimal binary size.

---

## 6. Measured RSS & CPU Footprint

Measured against release builds (`wp-hub` v0.1.0, `wp-relay` v0.1.0) after health warmup:

| Process & Environment | Resident Memory (RSS) | Private / HWM | CPU % | Target Threshold |
|---|---|---|---|---|
| `wp-hub.exe` (Windows x64, `scripts/measure_rss.ps1`) | **10.18 MiB** (`10.082 MiB` via `/api/v1/health`) | 2.539 MiB Private | **0.0%** | < 25 MiB, <= 5.0% |
| `wp-relay.exe` (Windows x64, `scripts/measure_rss.ps1`) | **8.367 MiB** | 1.930 MiB Private | **0.0%** | < 25 MiB, <= 5.0% |
| `wp-relay` (2C 2GB Ubuntu 24.04 `musl`, live warm after webhook + sync) | **3.95 MiB** (`4048 kB` `VmRSS`) | `4048 kB` `VmHWM` | **0.4%** (0.0% idle) | < 25 MiB, <= 5.0% |

---

## 7. Security Hardening Recommendations

1. **Immediate SSH Password Rotation & Key-Only Auth**:
   - Rotate the `ubuntu` account password used during initial server provisioning (`passwd ubuntu`).
   - Disable SSH password login (`/etc/ssh/sshd_config`: `PasswordAuthentication no`, `PermitRootLogin no`) once your SSH public key is verified in `~/.ssh/authorized_keys`.
2. **Cloud Firewall / Security Group Rules**:
   - Port `:80` on `111.231.12.103` is currently blocked externally by the Tencent Cloud Lighthouse console firewall (while `wp-relay` + Caddy loopback `127.0.0.1:80 -> 127.0.0.1:18430` is verified active). Open only required ports (`443` for HTTPS, `80` if using HTTP-01 ACME challenges, and restrict `22` to trusted source IPs).
3. **TLS Termination & Proxy Rate Limiting**:
   - Bind a domain name and enable HTTPS (`deploy/Caddyfile.wp-relay` automatic TLS or `deploy/nginx-wp-relay.conf` with Let's Encrypt + `limit_req_zone`) before sending Bearer tokens over public mobile networks.
4. **Relay Token & Service Hygiene**:
   - Keep `/etc/wp-relay/relay.env` owned by `root:root` with mode `0600` and `/var/lib/wp-relay` at mode `0700`.
   - Periodically rotate the relay Bearer token (update `WP_RELAY_TOKEN_HASH` and restart `wp-relay.service`).
   - Retain `systemd` sandboxing (`NoNewPrivileges=true`, `ProtectSystem=strict`, `ProtectHome=true`, `MemoryMax=128M`).
