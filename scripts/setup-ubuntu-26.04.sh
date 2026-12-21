#!/usr/bin/env bash
set -euo pipefail

echo "==> [vaansen Phase 0] Installing Ubuntu 26.04.1 LTS system dependencies..."
sudo apt update
sudo apt install -y \
  build-essential pkg-config clang mold sccache git curl jq \
  mesa-vulkan-drivers vulkan-tools \
  libgtk-4-dev libwayland-dev wayland-protocols libpipewire-0.3-dev \
  libspa-0.2-dev libevdev-dev libei-dev libdbus-1-dev libsqlite3-dev \
  libssl-dev libasound2-dev libsecret-1-dev libwebp-dev \
  pipewire-audio-client-libraries wl-clipboard

if ! command -v rustup >/dev/null 2>&1; then
  echo "==> Installing rustup + stable toolchain..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
  # shellcheck source=/dev/null
  source "$HOME/.cargo/env"
fi

echo "==> Configuring Rust toolchain (stable >= 1.93, clippy, rustfmt, rust-analyzer)..."
rustup toolchain install stable
rustup default stable
rustup component add rust-analyzer clippy rustfmt

echo "==> Installing cargo dev tools (cargo-watch, cargo-nextest, cargo-deny)..."
cargo install --locked cargo-watch cargo-nextest cargo-deny

echo "==> Configuring PipeWire WebRTC echo cancellation..."
PW_CONF_DIR="$HOME/.config/pipewire/pipewire-pulse.conf.d"
PW_CONF_FILE="$PW_CONF_DIR/echo-cancel.conf"
mkdir -p "$PW_CONF_DIR"
if [ ! -f "$PW_CONF_FILE" ]; then
  cat > "$PW_CONF_FILE" <<'EOF'
pulse.cmd = [
  { cmd = "load-module" args = "module-echo-cancel aec_method=webrtc source_name=ec_source sink_name=ec_sink" }
]
EOF
  echo "Created $PW_CONF_FILE"
else
  echo "Existing $PW_CONF_FILE preserved"
fi

echo "==> Restarting PipeWire user services..."
systemctl --user restart pipewire pipewire-pulse wireplumber || true

echo "==> Verifying toolchain and Vulkan..."
rustc --version
cargo --version
vulkaninfo --summary | grep -i intel || echo "Warning: Intel Vulkan device not detected in vulkaninfo"
dpkg -l xdg-desktop-portal-gnome libei1 libei-dev | grep ^ii || true

echo "==> Phase 0 setup complete."
