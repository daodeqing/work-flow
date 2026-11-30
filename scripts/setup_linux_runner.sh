#!/usr/bin/env bash
set -euo pipefail

# Bootstrap an Ubuntu/Debian Linux host as a Work Flow GitHub Self-Hosted Runner
# with cgroup memory caps, 4GB swap protection, sccache, lld, musl, and Node/pnpm.
#
# Expected env vars (supplied safely by Work Flow remote SSH launcher or operator):
#   WP_REPO_SLUG    e.g. owner/repo (required for runner registration)
#   RUNNER_TOKEN    one-time GitHub runner registration token (from API, never logged)
#   WP_RUNNER_ROLE  builder_heavy (default, >= 6GB RAM preferred) | builder_fast (>= 3GB)
#   RUNNER_NAME     custom runner name (default: hostname-role)
#   RUNNER_LABELS   comma-separated labels (default: derived from role)
#   WP_INSTALL_XWIN set to 1 to install llvm + cargo-xwin for experimental cross-builds

SUDO=""
if [ "$(id -u)" -ne 0 ]; then
  SUDO="sudo"
fi

WP_RUNNER_ROLE="${WP_RUNNER_ROLE:-builder_heavy}"
WP_REPO_SLUG="${WP_REPO_SLUG:-}"
WP_INSTALL_XWIN="${WP_INSTALL_XWIN:-0}"
RUNNER_DIR="${RUNNER_DIR:-/opt/wp-actions-runner}"
HOST_TAG="$(hostname -s 2>/dev/null || echo linux-node)"
RUNNER_NAME="${RUNNER_NAME:-${HOST_TAG}-${WP_RUNNER_ROLE}}"

if [ -z "${RUNNER_LABELS:-}" ]; then
  if [ "$WP_RUNNER_ROLE" = "builder_heavy" ]; then
    RUNNER_LABELS="self-hosted,linux,x64,wp-heavy"
  else
    RUNNER_LABELS="self-hosted,linux,x64,wp-web"
  fi
fi

MEM_KB="$(awk '/MemTotal:/ {print $2}' /proc/meminfo 2>/dev/null || echo 0)"
MEM_MB=$((MEM_KB / 1024))
echo "[wp-runner] Host=${HOST_TAG} Role=${WP_RUNNER_ROLE} RAM=${MEM_MB}MB"

if [ "$WP_RUNNER_ROLE" = "builder_heavy" ] && [ "$MEM_MB" -lt 2900 ]; then
  echo "[wp-runner] ERROR: builder_heavy requires >= 3000 MB RAM (found ${MEM_MB} MB). Use builder_fast or relay_edge instead." >&2
  exit 2
fi

if [ -n "$WP_REPO_SLUG" ] && ! [[ "$WP_REPO_SLUG" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]]; then
  echo "[wp-runner] ERROR: Invalid WP_REPO_SLUG format." >&2
  exit 2
fi

echo "[wp-runner] Ensuring 4GB swap protection..."
if [ "$WP_RUNNER_ROLE" = "builder_heavy" ] && [ "$(swapon --show=NAME --noheadings | wc -l)" -eq 0 ]; then
  if [ ! -f /swapfile ]; then
    $SUDO fallocate -l 4G /swapfile 2>/dev/null || $SUDO dd if=/dev/zero of=/swapfile bs=1M count=4096 status=none
    $SUDO chmod 600 /swapfile
    $SUDO mkswap /swapfile >/dev/null
  fi
  $SUDO swapon /swapfile
  if ! grep -q '^/swapfile ' /etc/fstab 2>/dev/null; then
    echo '/swapfile none swap sw 0 0' | $SUDO tee -a /etc/fstab >/dev/null
  fi
fi

echo "[wp-runner] Installing base packages..."
export DEBIAN_FRONTEND=noninteractive
$SUDO apt-get update -qq
BASE_PKGS=(curl git jq unzip zip zstd pkg-config build-essential libssl-dev lld musl-tools util-linux python3 ca-certificates)
if [ "$WP_RUNNER_ROLE" = "builder_heavy" ]; then
  BASE_PKGS+=(libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev clang llvm)
fi
$SUDO apt-get install -y -qq "${BASE_PKGS[@]}"

echo "[wp-runner] Ensuring Node.js 22 & pnpm 10..."
if ! command -v node >/dev/null 2>&1 || [ "$(node -v | sed -E 's/^v([0-9]+).*/\1/')" -lt 20 ]; then
  curl -fsSL https://deb.nodesource.com/setup_22.x | $SUDO bash -
  $SUDO apt-get install -y -qq nodejs
fi
if ! command -v pnpm >/dev/null 2>&1; then
  $SUDO npm install -g pnpm@10 --silent
fi

if [ "$WP_RUNNER_ROLE" = "builder_heavy" ]; then
  echo "[wp-runner] Ensuring Rust toolchain, sccache & cargo-sweep..."
  if ! command -v rustup >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  fi
  # shellcheck disable=SC1090
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  rustup toolchain install stable
  rustup default stable
  rustup component add rustfmt clippy
  rustup target add x86_64-unknown-linux-musl x86_64-pc-windows-msvc

  if ! command -v sccache >/dev/null 2>&1; then
    cargo install sccache --locked
  fi
  if ! command -v cargo-sweep >/dev/null 2>&1; then
    cargo install cargo-sweep --locked
  fi
  if [ "$WP_INSTALL_XWIN" = "1" ] && ! command -v cargo-xwin >/dev/null 2>&1; then
    cargo install cargo-xwin --locked || echo "[wp-runner] WARN: cargo-xwin install failed (windows-latest fallback remains active)"
  fi

  mkdir -p "$HOME/.cargo"
  cat > "$HOME/.cargo/config.toml" << 'CARGO_CFG'
[build]
rustc-wrapper = "sccache"
jobs = 3

[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "link-arg=-fuse-ld=lld"]
CARGO_CFG
fi

echo "[wp-runner] Installing weekly disk GC timer..."
$SUDO tee /etc/cron.weekly/wp-runner-gc >/dev/null << 'GC_EOF'
#!/usr/bin/env bash
set -euo pipefail
if command -v cargo-sweep >/dev/null 2>&1 && [ -d /opt/wp-actions-runner/_work ]; then
  find /opt/wp-actions-runner/_work -maxdepth 4 -name target -type d -exec cargo-sweep --time 14 {} + || true
fi
find /opt/wp-actions-runner/_work/_temp -mindepth 1 -mtime +3 -delete 2>/dev/null || true
GC_EOF
$SUDO chmod +x /etc/cron.weekly/wp-runner-gc

if [ -n "$WP_REPO_SLUG" ] && [ -n "${RUNNER_TOKEN:-}" ]; then
  echo "[wp-runner] Registering GitHub Actions runner for ${WP_REPO_SLUG} (${RUNNER_NAME})..."
  $SUDO mkdir -p "$RUNNER_DIR"
  $SUDO chown -R "$(id -u):$(id -g)" "$RUNNER_DIR"
  cd "$RUNNER_DIR"

  if [ ! -f "$RUNNER_DIR/config.sh" ]; then
    RUNNER_VER="$(curl -fsSL https://api.github.com/repos/actions/runner/releases/latest | jq -r '.tag_name' | sed 's/^v//')"
    [ -n "$RUNNER_VER" ] && [ "$RUNNER_VER" != "null" ]
    curl -fsSL -o actions-runner.tar.gz "https://github.com/actions/runner/releases/download/v${RUNNER_VER}/actions-runner-linux-x64-${RUNNER_VER}.tar.gz"
    tar xzf actions-runner.tar.gz
    rm -f actions-runner.tar.gz
  fi

  if [ -f "$RUNNER_DIR/.runner" ]; then
    echo "[wp-runner] Existing .runner config found; refreshing via unassisted replace..."
  fi

  ./config.sh \
    --url "https://github.com/${WP_REPO_SLUG}" \
    --token "${RUNNER_TOKEN}" \
    --name "${RUNNER_NAME}" \
    --labels "${RUNNER_LABELS}" \
    --work "_work" \
    --replace \
    --unattended

  RUNNER_USER="$(id -un)"
  $SUDO tee /etc/systemd/system/wp-github-runner.service >/dev/null << SERVICE_EOF
[Unit]
Description=Work Flow GitHub Actions Self-Hosted Runner (${RUNNER_NAME})
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=${RUNNER_USER}
WorkingDirectory=${RUNNER_DIR}
ExecStart=${RUNNER_DIR}/run.sh
Restart=always
RestartSec=10
Nice=10
IOSchedulingClass=best-effort
IOSchedulingPriority=7
MemoryHigh=6500M
MemoryMax=7400M
Environment=SCCACHE_CACHE_SIZE=25G
Environment=CARGO_BUILD_JOBS=3
Environment=PATH=${HOME}/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
EnvironmentFile=-/etc/default/wp-runner

[Install]
WantedBy=multi-user.target
SERVICE_EOF

  $SUDO systemctl daemon-reload
  $SUDO systemctl enable --now wp-github-runner.service
  $SUDO systemctl status --no-pager wp-github-runner.service || true
else
  echo "[wp-runner] Host prepared. Skipping GitHub registration (WP_REPO_SLUG or RUNNER_TOKEN not provided)."
fi

echo "[wp-runner] Done. Probe summary:"
echo "  node=$(command -v node >/dev/null && node -v || echo missing) pnpm=$(command -v pnpm >/dev/null && pnpm -v || echo missing)"
echo "  rustc=$(command -v rustc >/dev/null && rustc --version || echo missing) sccache=$(command -v sccache >/dev/null && echo ok || echo missing)"
df -h / | tail -n 1
