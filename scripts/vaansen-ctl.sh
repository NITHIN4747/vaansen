#!/usr/bin/env bash
set -euo pipefail

CMD="${1:-status}"
SOCK="${XDG_RUNTIME_DIR:-/tmp}/vaansen.sock"

exec python3 -c '
import socket, sys
sock_path, cmd = sys.argv[1], sys.argv[2]
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
    s.settimeout(2.0)
    s.connect(sock_path)
    s.sendall((cmd + "\n").encode("utf-8"))
    print(s.recv(1024).decode("utf-8", errors="replace").strip())
' "$SOCK" "$CMD"
