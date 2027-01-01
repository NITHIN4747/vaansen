#!/usr/bin/env bash
set -euo pipefail

export VAANSEN_STT_MODEL="${VAANSEN_STT_MODEL:-distil-medium.en}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec uv run --python 3.12 --with faster-whisper --with numpy python "$SCRIPT_DIR/stt_sidecar.py"
