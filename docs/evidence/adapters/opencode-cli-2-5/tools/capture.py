#!/usr/bin/env python3
"""A fake OpenAI-compatible chat endpoint that records each request body and answers READY.

Usage: capture.py PORT OUTDIR
Each POST body is written to OUTDIR/req-<n>.json. The reply is a streamed
assistant message "READY" with finish_reason stop. No model is called.
"""
import json, sys, os, itertools
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1]); OUT = sys.argv[2]
SCRIPT = json.loads(sys.argv[3]) if len(sys.argv) > 3 else None  # list of {"name":..,"arguments":{..}} emitted on the first request
os.makedirs(OUT, exist_ok=True)
counter = itertools.count(1)


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_response(404); self.end_headers()

    def do_POST(self):
        n = next(counter); os.makedirs(OUT, exist_ok=True)
        if os.environ.get("CAPTURE_DELAY"):
            import time; time.sleep(float(os.environ["CAPTURE_DELAY"]))
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        with open(os.path.join(OUT, f"req-{n}.json"), "wb") as f:
            f.write(body)
        with open(os.path.join(OUT, f"req-{n}.path"), "w") as f:
            f.write(self.path + "\n")
        with open(os.path.join(OUT, f"req-{n}.headers"), "w") as f:
            for k, v in self.headers.items():
                f.write(f"{k}: {'<redacted>' if k.lower() in ('authorization','x-api-key','api-key') else v}\n")
        try:
            req = json.loads(body)
        except Exception:
            req = {}
        model = req.get("model", "m")
        if req.get("stream"):
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.end_headers()
            def send(obj):
                self.wfile.write(b"data: " + json.dumps(obj).encode() + b"\n\n"); self.wfile.flush()
            base = {"id": f"cap-{n}", "object": "chat.completion.chunk", "created": 0, "model": model}
            msgs = req.get("messages", [])
            tool_msgs = [m for m in msgs if m.get("role") == "tool"]
            if SCRIPT and not tool_msgs:
                calls = [{"index": i, "id": f"call_{n}_{i}", "type": "function",
                          "function": {"name": c["name"], "arguments": json.dumps(c["arguments"])}} for i, c in enumerate(SCRIPT)]
                send({**base, "choices": [{"index": 0, "delta": {"role": "assistant", "content": None, "tool_calls": calls}, "finish_reason": None}]})
                send({**base, "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}],
                      "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
                self.wfile.write(b"data: [DONE]\n\n"); self.wfile.flush()
                return
            text = "READY" if not tool_msgs else "TOOL RESULTS: " + " | ".join(str(m.get("content"))[:300] for m in tool_msgs)
            send({**base, "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": None}]})
            send({**base, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                  "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
            self.wfile.write(b"data: [DONE]\n\n"); self.wfile.flush()
        else:
            out = {"id": f"cap-{n}", "object": "chat.completion", "created": 0, "model": model,
                   "choices": [{"index": 0, "message": {"role": "assistant", "content": "READY"}, "finish_reason": "stop"}],
                   "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}
            data = json.dumps(out).encode()
            self.send_response(200); self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data)


ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
