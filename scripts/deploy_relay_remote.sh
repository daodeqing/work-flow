#!/usr/bin/env bash
set -euo pipefail

# Zero-downtime atomic deployment of wp-relay-linux-musl onto an edge Linux server
# (e.g. Silicon Valley 2C2G node) with systemd supervision and healthcheck rollback.
#
# Inputs (via env):
#   WP_RELAY_BIN_PATH   Path to uploaded/downloaded wp-relay binary (default: /tmp/wp-relay-upload)
#   WP_RELAY_SHA256     Optional expected lowercase hex sha256
#   WP_RELAY_PORT       Listening port (default: 18421)
#   WP_RELAY_TOKEN      Optional relay auth token (written securely only if provided)

SUDO=""
if [ "$(id -u)" -ne 0 ]; then
  SUDO="sudo"
fi

WP_RELAY_BIN_PATH="${WP_RELAY_BIN_PATH:-/tmp/wp-relay-upload}"
WP_RELAY_DIR="${WP_RELAY_DIR:-/opt/wp-relay}"
WP_RELAY_PORT="${WP_RELAY_PORT:-18421}"
WP_RELAY_SHA256="${WP_RELAY_SHA256:-}"

if [ ! -f "$WP_RELAY_BIN_PATH" ]; then
  echo "[wp-relay-deploy] ERROR: Binary not found at ${WP_RELAY_BIN_PATH}" >&2
  exit 2
fi

if [ -n "$WP_RELAY_SHA256" ]; then
  ACTUAL_SHA="$(sha256sum "$WP_RELAY_BIN_PATH" | awk '{print tolower($1)}')"
  EXPECTED_SHA="$(echo "$WP_RELAY_SHA256" | tr '[:upper:]' '[:lower:]')"
  if [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
    echo "[wp-relay-deploy] ERROR: SHA-256 mismatch! expected=${EXPECTED_SHA} actual=${ACTUAL_SHA}" >&2
    exit 3
  fi
fi

$SUDO mkdir -p "${WP_RELAY_DIR}/data"
$SUDO chown -R "$(id -u):$(id -g)" "$WP_RELAY_DIR"

TARGET_BIN="${WP_RELAY_DIR}/wp-relay"
BACKUP_BIN="${WP_RELAY_DIR}/wp-relay.prev"
STAGED_BIN="${WP_RELAY_DIR}/wp-relay.new"

cp "$WP_RELAY_BIN_PATH" "$STAGED_BIN"
chmod +x "$STAGED_BIN"

if [ -f "$TARGET_BIN" ]; then
  cp "$TARGET_BIN" "$BACKUP_BIN"
fi
mv -f "$STAGED_BIN" "$TARGET_BIN"

ENV_FILE="${WP_RELAY_DIR}/wp-relay.env"
if [ ! -f "$ENV_FILE" ]; then
  touch "$ENV_FILE"
  chmod 600 "$ENV_FILE"
fi
if [ -n "${WP_RELAY_TOKEN:-}" ]; then
  grep -v '^WP_RELAY_TOKEN=' "$ENV_FILE" > "${ENV_FILE}.tmp" || true
  printf 'WP_RELAY_TOKEN=%s\n' "$WP_RELAY_TOKEN" >> "${ENV_FILE}.tmp"
  mv -f "${ENV_FILE}.tmp" "$ENV_FILE"
  chmod 600 "$ENV_FILE"
fi

RUN_USER="$(id -un)"
$SUDO tee /etc/systemd/system/wp-relay.service >/dev/null << SERVICE_EOF
[Unit]
Description=Work Flow Mobile Relay (wp-relay)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=${RUN_USER}
WorkingDirectory=${WP_RELAY_DIR}
EnvironmentFile=-${ENV_FILE}
ExecStart=${TARGET_BIN} --listen 0.0.0.0:${WP_RELAY_PORT} --data-dir ${WP_RELAY_DIR}/data
Restart=always
RestartSec=5
MemoryHigh=384M
MemoryMax=512M

[Install]
WantedBy=multi-user.target
SERVICE_EOF

$SUDO systemctl daemon-reload
$SUDO systemctl enable wp-relay.service
$SUDO systemctl restart wp-relay.service

echo "[wp-relay-deploy] Waiting for healthcheck on 127.0.0.1:${WP_RELAY_PORT}/health..."
HEALTH_OK=0
for _ in $(seq 1 15); do
  if curl -fsS --max-time 2 "http://127.0.0.1:${WP_RELAY_PORT}/health" >/dev/null 2>&1; then
    HEALTH_OK=1
    break
  fi
  sleep 1
done

if [ "$HEALTH_OK" -ne 1 ]; then
  echo "[wp-relay-deploy] ERROR: Healthcheck failed! Rolling back to previous binary..." >&2
  if [ -f "$BACKUP_BIN" ]; then
    mv -f "$BACKUP_BIN" "$TARGET_BIN"
    $SUDO systemctl restart wp-relay.service || true
  fi
  exit 4
fi

echo "[wp-relay-deploy] Active and healthy on port ${WP_RELAY_PORT}."
