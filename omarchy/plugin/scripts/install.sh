#!/usr/bin/env bash
set -euo pipefail

# Work Flow backend & integration installer for Omarchy Quattro (Arch Linux / Hyprland).
# Installs:
#   - ~/.local/bin/wp-hub & ~/.local/bin/wp-mcp
#   - ~/.local/share/work-flow/web-dist
#   - ~/.config/systemd/user/wp-hub.service
#   - ~/.config/omarchy/hooks/theme-set.d/work-flow-theme-set live-theme hook
#   - ~/.local/share/applications/work-flow.desktop (Omarchy WebApp launcher)

readonly REPO="daodeqing/work-flow"
readonly RELEASE_TAG="v0.3.0"
readonly BACKEND_COMMIT="f7e1538ffa6ede39a0abbcea6cc74ec2e8d2062d"
readonly ARCHIVE_NAME="WorkFlow-omarchy-linux-x64.tar.gz"
readonly EXPECTED_ARCHIVE_SHA256="d1abf4c62470374e2a75a67f6c19549500d17300b248a0e855605b2002250fa3"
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
  local archive_name
  archive_name="$(basename "$tarball")"

  if [[ "$archive_name" != "$ARCHIVE_NAME" ]]; then
    warn "Unexpected archive name: $archive_name (expected $ARCHIVE_NAME)"
    return 1
  fi
  if [[ ! -f "$tarball" ]]; then
    warn "Downloaded archive not found: $tarball"
    return 1
  fi
  if [[ ! -f "$sums" ]]; then
    warn "Required checksum file not found: $sums"
    return 1
  fi
  if ! command -v sha256sum >/dev/null 2>&1; then
    warn "sha256sum is required to verify prebuilt archives"
    return 1
  fi

  local expected_entry
  expected_entry="$(awk -v name="$archive_name" '
    { sub(/\r$/, "") }
    NF == 2 {
      digest = tolower($1)
      file = $2
      sub(/^\*/, "", file)
      if (file == name && digest ~ /^[0-9a-f]{64}$/) {
        print digest "  " name
        count++
      }
    }
    END { if (count != 1) exit 1 }
  ' "$sums")" || {
    warn "Checksum file $(basename "$sums") lacks a unique valid SHA-256 entry for $archive_name"
    return 1
  }

  local file_digest="${expected_entry%% *}"
  if [[ "$file_digest" != "$EXPECTED_ARCHIVE_SHA256" ]]; then
    warn "Checksum digest ($file_digest) does not match pinned digest ($EXPECTED_ARCHIVE_SHA256) for $archive_name"
    return 1
  fi

  log "Verifying SHA-256 checksum for $archive_name..."
  if ! (cd "$(dirname "$tarball")" && printf '%s  %s\n' "$EXPECTED_ARCHIVE_SHA256" "$archive_name" | sha256sum -c --status -); then
    warn "SHA-256 checksum verification failed for $archive_name"
    return 1
  fi

  rm -rf "$TMP_DIR/extracted" || return 1
  mkdir -p "$TMP_DIR/extracted" || return 1
  tar -xzf "$tarball" -C "$TMP_DIR/extracted" || return 1
  install -m 0755 "$TMP_DIR/extracted/bin/wp-hub" "$BIN_DIR/wp-hub" || return 1
  install -m 0755 "$TMP_DIR/extracted/bin/wp-mcp" "$BIN_DIR/wp-mcp" || return 1
  rm -rf "$SHARE_DIR/web-dist" || return 1
  cp -R "$TMP_DIR/extracted/share/web-dist" "$SHARE_DIR/web-dist" || return 1
}

install_from_release() {
  local base_url="https://github.com/${REPO}/releases/download/${RELEASE_TAG}"
  local tar_url="${base_url}/${ARCHIVE_NAME}"
  local sums_url="${base_url}/SHA256SUMS-omarchy.txt"
  local release_dir="$TMP_DIR/release"
  local tar_path="${release_dir}/${ARCHIVE_NAME}"
  local sums_path="${release_dir}/SHA256SUMS-omarchy.txt"

  rm -rf "$release_dir" || return 1
  mkdir -p "$release_dir" || return 1

  log "Downloading release archive (${RELEASE_TAG}): $tar_url"
  if ! curl -fsSL "$tar_url" -o "$tar_path"; then
    warn "Failed to download release archive: $tar_url"
    return 1
  fi

  log "Downloading release checksums (${RELEASE_TAG}): $sums_url"
  if ! curl -fsSL "$sums_url" -o "$sums_path"; then
    warn "Failed to download release checksums: $sums_url"
    return 1
  fi

  verify_and_extract_tarball "$tar_path" "$sums_path" || return 1
}

install_from_actions() {
  command -v gh >/dev/null 2>&1 || return 1
  local run_id
  run_id="$(gh run list -R "$REPO" --branch "$RELEASE_TAG" --commit "$BACKEND_COMMIT" --workflow "Hybrid Cloud Release Build" --status completed --limit 1 --json databaseId --jq '.[0].databaseId' 2>/dev/null || true)"
  if [[ -z "$run_id" || "$run_id" == "null" ]]; then
    warn "No completed Actions run found for ${RELEASE_TAG} (${BACKEND_COMMIT})"
    return 1
  fi

  local actions_dir="$TMP_DIR/actions"
  rm -rf "$actions_dir" || return 1
  mkdir -p "$actions_dir" || return 1

  log "Downloading ${ARCHIVE_NAME} from Actions run #$run_id (${RELEASE_TAG})..."
  if ! gh run download "$run_id" -R "$REPO" -n "WorkFlow-omarchy-linux-x64" -D "$actions_dir"; then
    warn "Failed to download Actions artifact from run #$run_id"
    return 1
  fi

  verify_and_extract_tarball "$actions_dir/${ARCHIVE_NAME}" "$actions_dir/SHA256SUMS-omarchy.txt" || return 1
}

install_from_source() {
  command -v git >/dev/null 2>&1 || { warn "git is required for --from-source"; return 1; }
  command -v cargo >/dev/null 2>&1 || { warn "cargo is required for --from-source"; return 1; }
  command -v pnpm >/dev/null 2>&1 || { warn "pnpm is required for --from-source"; return 1; }

  local src_dir="$TMP_DIR/src"
  rm -rf "$src_dir" || return 1

  log "Cloning ${REPO} at pinned commit f7e1538ffa6ede39a0abbcea6cc74ec2e8d2062d and building from source..."
  git clone --no-checkout "https://github.com/${REPO}.git" "$src_dir" \
    && git -C "$src_dir" checkout --detach f7e1538ffa6ede39a0abbcea6cc74ec2e8d2062d \
    && test "$(git -C "$src_dir" rev-parse HEAD)" = "f7e1538ffa6ede39a0abbcea6cc74ec2e8d2062d" \
    && pnpm --dir "$src_dir/web" install --frozen-lockfile \
    && pnpm --dir "$src_dir/web" build \
    && cargo build --manifest-path "$src_dir/Cargo.toml" --release -p wp-hub -p wp-mcp \
    && install -m 0755 "$src_dir/target/release/wp-hub" "$BIN_DIR/wp-hub" \
    && install -m 0755 "$src_dir/target/release/wp-mcp" "$BIN_DIR/wp-mcp" \
    && rm -rf "$SHARE_DIR/web-dist" \
    && cp -R "$src_dir/web/dist" "$SHARE_DIR/web-dist"
}

installed=0
if [[ "$MODE" == "release" ]]; then
  if install_from_release; then installed=1; fi
elif [[ "$MODE" == "actions" ]]; then
  if install_from_actions; then installed=1; fi
elif [[ "$MODE" == "source" ]]; then
  if install_from_source; then installed=1; fi
else
  if install_from_release; then
    installed=1
  elif install_from_actions; then
    installed=1
  else
    warn "No verified prebuilt release/Actions artifact found; trying pinned source build..."
    if install_from_source; then installed=1; fi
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
