#!/usr/bin/env python3
"""Minimal 100% local dirty-crop RapidOCR HTTP sidecar for vaansen on 127.0.0.1:8090."""

import json
from http.server import BaseHTTPRequestHandler, HTTPServer
import numpy as np
from rapidocr_onnxruntime import RapidOCR

print("Loading RapidOCR ONNX...", flush=True)
OCR = RapidOCR()
print("OCR sidecar listening on http://127.0.0.1:8090", flush=True)


class Handler(BaseHTTPRequestHandler):
    def do_POST(self) -> None:
        if self.path != "/ocr":
            self.send_error(404)
            return
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length)
        x0 = int(self.headers.get("x-crop-x", "0"))
        y0 = int(self.headers.get("x-crop-y", "0"))
        width = int(self.headers.get("x-crop-width", "0"))
        height = int(self.headers.get("x-crop-height", "0"))
        if width <= 0 or height <= 0 or len(raw) < width * height * 4:
            self._send_json({"lines": []})
            return

        rgba = np.frombuffer(raw[: width * height * 4], dtype=np.uint8).reshape((height, width, 4))
        rgb = rgba[:, :, :3]
        result, _ = OCR(rgb)
        lines = []
        if result:
            for item in result:
                box, text, _score = item
                xs = [int(p[0]) for p in box]
                ys = [int(p[1]) for p in box]
                bx, by = min(xs), min(ys)
                lines.append(
                    {
                        "text": str(text),
                        "x": x0 + bx,
                        "y": y0 + by,
                        "width": max(1, max(xs) - bx),
                        "height": max(1, max(ys) - by),
                    }
                )
        self._send_json({"lines": lines})

    def _send_json(self, payload: dict) -> None:
        raw = json.dumps(payload).encode("utf-8")
        try:
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
        except BrokenPipeError:
            pass

    def log_message(self, format: str, *args: object) -> None:
        return


if __name__ == "__main__":
    HTTPServer(("127.0.0.1", 8090), Handler).serve_forever()
