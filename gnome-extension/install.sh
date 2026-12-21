#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
EXT_DIR="$HOME/.local/share/gnome-shell/extensions/vaansen-bridge@vaansen.dev"

mkdir -p "$(dirname "$EXT_DIR")"
ln -sfn "$SCRIPT_DIR" "$EXT_DIR"
echo "Linked $EXT_DIR -> $SCRIPT_DIR"

if command -v gnome-extensions >/dev/null 2>&1; then
  gnome-extensions enable vaansen-bridge@vaansen.dev || {
    echo "Note: Log out and log back in on Wayland so GNOME Shell discovers vaansen-bridge@vaansen.dev, then run:"
    echo "  gnome-extensions enable vaansen-bridge@vaansen.dev"
  }
fi
