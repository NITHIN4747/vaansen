#!/usr/bin/env python3
"""Minimal 100% local HTTP STT sidecar for vaansen on 127.0.0.1:10300."""

import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
import numpy as np
from faster_whisper import WhisperModel

MODEL_SIZE = os.environ.get("VAANSEN_STT_MODEL", "small.en")
INITIAL_PROMPT = "Vaansen, Nithin, Edge, Chrome, YouTube."
print(f"Loading faster-whisper '{MODEL_SIZE}' (int8, cpu)...", flush=True)
MODEL = WhisperModel(MODEL_SIZE, device="cpu", compute_type="int8", cpu_threads=4)
print("STT sidecar listening on http://127.0.0.1:10300", flush=True)


class Handler(BaseHTTPRequestHandler):
    def do_POST(self) -> None:
        if self.path != "/transcribe":
            self.send_error(404)
            return
        length = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(length))
        pcm = np.asarray(body.get("pcm_f32", []), dtype=np.float32)
        if pcm.size == 0:
            self._send_json({"text": ""})
            return
        segments, _ = MODEL.transcribe(
            pcm,
            language="en",
            beam_size=3,
            vad_filter=False,
            condition_on_previous_text=False,
            no_speech_threshold=0.6,
            initial_prompt=INITIAL_PROMPT,
        )
        text = " ".join(seg.text.strip() for seg in segments).strip()
        self._send_json({"text": text})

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
    HTTPServer(("127.0.0.1", 10300), Handler).serve_forever()
