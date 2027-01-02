#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec uv run --python 3.12 --with rapidocr-onnxruntime --with numpy python "$SCRIPT_DIR/ocr_sidecar.py"

8
