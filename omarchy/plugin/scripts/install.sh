#!/usr/bin/env bash
set -euo pipefail

# Work Flow backend & integration installer for Omarchy Quattro (Arch Linux / Hyprland).
# Installs:
#   - ~/.local/bin/wp-hub & ~/.local/bin/wp-mcp
#   - ~/.local/share/work-flow/web-dist
#   - ~/.config/systemd/user/wp-hub.service
#   - ~/.config/omarchy/hooks/theme-set.d/work-flow-theme-set live-theme hook
#   - ~/.local/share/applications/work-flow.desktop (Omarchy WebApp launcher)

REPO="${WP_GITHUB_REPO:-daodeqing/work-flow}"
PLUGIN_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
SHARE_DIR="${HOME}/.local/share/work-flow"
SYSTEMD_DIR="${HOME}/.config/systemd/user"
HOOKS_DIR="${HOME}/.config/omarchy/hooks"
APPS_DIR="${HOME}/.local/share/applications"
HUB_URL="http://127.0.0.1:18420"

MODE="auto" # auto | release | actions | source
while (( $# > 0 )); do
  case "$1" in
    --from-release) MODE="release"; shift ;;
    --from-actions) MODE="actions"; shift ;;
    --from-source)  MODE="source"; shift ;;
    -h|--help)
      echo "Usage: install.sh [--from-release | --from-actions | --from-source]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

log() { printf '[work-flow-omarchy] %s\n' "$*"; }
warn() { printf '[work-flow-omarchy] WARN: %s\n' "$*" >&2; }

mkdir -p "$BIN_DIR" "$SHARE_DIR" "$SYSTEMD_DIR" "$HOOKS_DIR" "$APPS_DIR"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

verify_and_extract_tarball() {
  local tarball="$1"
  local sums="$2"
  if [[ -f "$sums" ]]; then
    log "Verifying SHA-256 checksum..."
    (cd "$(dirname "$tarball")" && sha256sum -c "$(basename "$sums")" --ignore-missing)
  fi
  mkdir -p "$TMP_DIR/extracted"
  tar -xzf "$tarball" -C "$TMP_DIR/extracted"
  install -m 0755 "$TMP_DIR/extracted/bin/wp-hub" "$BIN_DIR/wp-hub"
  install -m 0755 "$TMP_DIR/extracted/bin/wp-mcp" "$BIN_DIR/wp-mcp"
  rm -rf "$SHARE_DIR/web-dist"
  cp -R "$TMP_DIR/extracted/share/web-dist" "$SHARE_DIR/web-dist"
}

install_from_release() {
  local api_url="https://api.github.com/repos/${REPO}/releases/latest"
  local release_json
  release_json="$(curl -fsSL "$api_url" 2>/dev/null || true)"
  [[ -n "$release_json" ]] || return 1

  local tar_url sums_url
  tar_url="$(printf '%s' "$release_json" | grep -oE 'https://[^"]+WorkFlow-omarchy-linux-x64\.tar\.gz' | head -n1 || true)"
  sums_url="$(printf '%s' "$release_json" | grep -oE 'https://[^"]+SHA256SUMS-omarchy\.txt' | head -n1 || true)"
  if [[ -z "$sums_url" ]]; then
    sums_url="$(printf '%s' "$release_json" | grep -oE 'https://[^"]+SHA256SUMS[^"]*\.txt' | head -n1 || true)"
  fi
  [[ -n "$tar_url" ]] || return 1

  log "Downloading release archive: $tar_url"
  curl -fsSL "$tar_url" -o "$TMP_DIR/WorkFlow-omarchy-linux-x64.tar.gz"
  if [[ -n "$sums_url" ]]; then
    curl -fsSL "$sums_url" -o "$TMP_DIR/SHA256SUMS-omarchy.txt" || true
  fi
  verify_and_extract_tarball "$TMP_DIR/WorkFlow-omarchy-linux-x64.tar.gz" "$TMP_DIR/SHA256SUMS-omarchy.txt"
}

install_from_actions() {
  command -v gh >/dev/null 2>&1 || return 1
  local run_id
  run_id="$(gh run list -R "$REPO" --branch main --workflow "Hybrid Cloud Release Build" --status success --limit 1 --json databaseId --jq '.[0].databaseId' 2>/dev/null || true)"
  [[ -n "$run_id" && "$run_id" != "null" ]] || return 1

  log "Downloading WorkFlow-omarchy-linux-x64 from Actions run #$run_id..."
  gh run download "$run_id" -R "$REPO" -n "WorkFlow-omarchy-linux-x64" -D "$TMP_DIR"
  verify_and_extract_tarball "$TMP_DIR/WorkFlow-omarchy-linux-x64.tar.gz" "$TMP_DIR/SHA256SUMS-omarchy.txt"
}

install_from_source() {
  command -v cargo >/dev/null 2>&1 || { warn "cargo is required for --from-source"; return 1; }
  command -v pnpm >/dev/null 2>&1 || { warn "pnpm is required for --from-source"; return 1; }
  log "Cloning ${REPO} at pinned commit 72cef65d35146310e622b07c6e4f15a86dac6753 and building from source..."
  git clone --no-checkout "https://github.com/${REPO}.git" "$TMP_DIR/src" \
    && git -C "$TMP_DIR/src" checkout --detach 72cef65d35146310e622b07c6e4f15a86dac6753 \
    && pnpm --dir "$TMP_DIR/src/web" install --frozen-lockfile \
    && pnpm --dir "$TMP_DIR/src/web" build \
    && cargo build --manifest-path "$TMP_DIR/src/Cargo.toml" --release -p wp-hub -p wp-mcp \
    && install -m 0755 "$TMP_DIR/src/target/release/wp-hub" "$BIN_DIR/wp-hub" \
    && install -m 0755 "$TMP_DIR/src/target/release/wp-mcp" "$BIN_DIR/wp-mcp" \
    && rm -rf "$SHARE_DIR/web-dist" \
    && cp -R "$TMP_DIR/src/web/dist" "$SHARE_DIR/web-dist"
}

installed=0
if [[ "$MODE" == "release" ]]; then
  install_from_release && installed=1
elif [[ "$MODE" == "actions" ]]; then
  install_from_actions && installed=1
elif [[ "$MODE" == "source" ]]; then
  install_from_source && installed=1
else
  if install_from_release; then
    installed=1
  elif install_from_actions; then
    installed=1
  else
    warn "No prebuilt release/Actions artifact found; trying source build..."
    install_from_source && installed=1
  fi
fi

if (( ! installed )); then
  echo "Failed to install Work Flow binaries. Install gh CLI or cargo+pnpm and re-run." >&2
  exit 1
fi

# Install systemd user service
log "Installing systemd user service wp-hub.service..."
install -m 0644 "$PLUGIN_DIR/systemd/wp-hub.service" "$SYSTEMD_DIR/wp-hub.service"
if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload
  systemctl --user enable --now wp-hub.service
fi

# Install Omarchy Quattro theme-set drop-in hook (clean up legacy block if present)
THEME_SET_D="$HOOKS_DIR/theme-set.d"
mkdir -p "$THEME_SET_D"
install -m 0755 "$PLUGIN_DIR/hooks/theme-set" "$THEME_SET_D/work-flow-theme-set"
log "Installed live theme-set hook at $THEME_SET_D/work-flow-theme-set"

LEGACY_HOOK_FILE="$HOOKS_DIR/theme-set"
if [[ -f "$LEGACY_HOOK_FILE" ]] && grep -Fq "# WORK_FLOW_OMARCHY_HOOK:START" "$LEGACY_HOOK_FILE"; then
  awk '
    /# WORK_FLOW_OMARCHY_HOOK:START/ { skip=1; next }
    /# WORK_FLOW_OMARCHY_HOOK:END/   { skip=0; next }
    !skip { print }
  ' "$LEGACY_HOOK_FILE" > "${LEGACY_HOOK_FILE}.tmp"
  mv "${LEGACY_HOOK_FILE}.tmp" "$LEGACY_HOOK_FILE"
  chmod +x "$LEGACY_HOOK_FILE"
fi

# Install application icons
ICONS_DIR="${HOME}/.local/share/icons/hicolor"
if [[ -f "$PLUGIN_DIR/assets/icon.png" ]]; then
  for sz in 512 256 128 64 48 32; do
    mkdir -p "$ICONS_DIR/${sz}x${sz}/apps"
    if [[ "$sz" == "512" ]]; then
      install -m 0644 "$PLUGIN_DIR/assets/icon.png" "$ICONS_DIR/512x512/apps/work-flow.png"
    elif command -v magick >/dev/null 2>&1; then
      magick "$PLUGIN_DIR/assets/icon.png" -filter Lanczos -resize "${sz}x${sz}!" PNG32:"$ICONS_DIR/${sz}x${sz}/apps/work-flow.png"
    fi
  done
  gtk-update-icon-cache -f -t "$ICONS_DIR" >/dev/null 2>&1 || true
fi

# Install WebApp desktop entry
DESKTOP_FILE="$APPS_DIR/work-flow.desktop"
cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Version=1.0
Name=Work Flow
Comment=AI Workspace Control Plane for Omarchy
Icon=work-flow
Exec=bash -c 'if command -v omarchy-launch-or-focus-webapp >/dev/null 2>&1; then omarchy-launch-or-focus-webapp "Work Flow" "${HUB_URL}/?surface=omarchy"; else xdg-open "${HUB_URL}/?surface=omarchy"; fi'
Terminal=false
Type=Application
Categories=Development;Utility;
StartupNotify=true
EOF

# Health check
sleep 1
if curl -fsS -m 2 "${HUB_URL}/api/v1/health" >/dev/null 2>&1; then
  log "wp-hub is live at ${HUB_URL}/?surface=omarchy"
else
  warn "wp-hub did not respond yet; check: systemctl --user status wp-hub.service"
fi

cat <<EOF

Work Flow Omarchy backend installed!
Optional Omarchy Quattro Hyprland shortcuts — add to ~/.config/hypr/bindings.lua:
  dofile(os.getenv("HOME") .. "/.config/omarchy/plugins/daodeqing.work-flow/hypr/bindings.lua")
(Or for legacy Hyprland configs, source $PLUGIN_DIR/hypr/bindings.conf in ~/.config/hypr/bindings.conf.)

Shortcuts:
  Super + Alt + I  -> Instant Idea Capture overlay
  Super + Alt + P  -> Project Health Spotlight overlay
  Super + Alt + W  -> Theme-synced Work Flow WebApp
EOF
