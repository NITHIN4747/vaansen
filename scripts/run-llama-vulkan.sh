#!/usr/bin/env bash
set -euo pipefail

MODEL_PATH="${1:-$HOME/.local/share/models/Qwen3.5-2B-UD-Q4_K_XL.gguf}"
MMPROJ_PATH="${2:-$HOME/.local/share/models/mmproj-F16.gguf}"

if [ ! -f "$MODEL_PATH" ]; then
  echo "Model not found: $MODEL_PATH" >&2
  exit 1
fi

ARGS=(
  -m "$MODEL_PATH"
  --host 127.0.0.1
  --port 8080   # Always pass --port 8080 explicitly (newer builds default to 9931)
  -ngl 99
  -fa off       # Mandatory on Intel Iris Xe Mesa Vulkan (prevents i915 fence timeouts)
  -c 8192
  --reasoning-budget 0
)

if [ -f "$MMPROJ_PATH" ]; then
  ARGS+=(--mmproj "$MMPROJ_PATH")
fi

LLAMA_BIN="$(command -v llama-server || echo "$HOME/.local/bin/llama-server")"
exec "$LLAMA_BIN" "${ARGS[@]}"
