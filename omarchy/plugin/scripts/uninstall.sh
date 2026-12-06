#!/usr/bin/env bash
set -euo pipefail

PURGE_DATA=0
if [[ "${1:-}" == "--purge-data" ]]; then
  PURGE_DATA=1
fi

log() { printf '[work-flow-omarchy] %s\n' "$*"; }

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user disable --now wp-hub.service >/dev/null 2>&1 || true
fi

rm -f "$HOME/.config/systemd/user/wp-hub.service"
if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload >/dev/null 2>&1 || true
fi

rm -f "$HOME/.local/bin/wp-hub" "$HOME/.local/bin/wp-mcp"
rm -rf "$HOME/.local/share/work-flow"
rm -f "$HOME/.local/share/applications/work-flow.desktop"
rm -f "$HOME/.local/share/icons/hicolor"/*/apps/work-flow.png
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi

rm -f "$HOME/.config/omarchy/hooks/theme-set.d/work-flow-theme-set"

HOOK_FILE="$HOME/.config/omarchy/hooks/theme-set"
if [[ -f "$HOOK_FILE" ]]; then
  awk '
    /# WORK_FLOW_OMARCHY_HOOK:START/ { skip=1; next }
    /# WORK_FLOW_OMARCHY_HOOK:END/   { skip=0; next }
    !skip { print }
  ' "$HOOK_FILE" > "${HOOK_FILE}.tmp"
  mv "${HOOK_FILE}.tmp" "$HOOK_FILE"
  chmod +x "$HOOK_FILE"
fi

if (( PURGE_DATA )); then
  rm -rf "$HOME/.local/share/work-platform"
  log "Purged local Work Flow database."
fi

log "Work Flow Omarchy backend uninstalled. To remove the shell plugin run: omarchy plugin remove daodeqing.work-flow"
