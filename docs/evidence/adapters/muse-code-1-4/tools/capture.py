#!/usr/bin/env python3
"""Fake Meta Model API endpoint on 127.0.0.1 that records each request.

capture.py PORT OUTDIR MODE
Records <OUTDIR>/NNN.json = {method, path, header_names, body}. Header values are never stored
(the authorization header carries the operator's credential).
MODE: fail  -> 503 JSON error to every POST
      models -> GET /v1/models answers a tiny list, POST fails
"""
import sys, json, os, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1]); OUT = sys.argv[2]; MODE = sys.argv[3] if len(sys.argv) > 3 else 'fail'
os.makedirs(OUT, exist_ok=True)
lock = threading.Lock(); n = [0]

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def rec(self, body):
        with lock:
            n[0] += 1; i = n[0]
        try:
            b = json.loads(body) if body else None
        except Exception:
            b = {'_raw_len': len(body), '_raw_head': body[:2000].decode('utf-8', 'replace')}
        json.dump({'method': self.command, 'path': self.path,
                   'header_names': sorted(k.lower() for k in self.headers.keys()),
                   'content_type': self.headers.get('content-type'),
                   'body': b}, open(f'{OUT}/{i:03d}.json', 'w'), indent=1)
    def do_GET(self):
        self.rec(b'')
        if self.path.startswith('/muse-code/models'):
            self.send_response(200); self.send_header('content-type', 'application/json'); self.end_headers()
            self.wfile.write(open('/var/tmp/probe-muse/tools/catalog-response.json','rb').read()); return
        self.send_response(404); self.send_header('content-type', 'application/json'); self.end_headers()
        self.wfile.write(b'{"error":{"message":"capture: not found"}}')
    def do_POST(self):
        ln = int(self.headers.get('content-length') or 0)
        body = self.rfile.read(ln)
        self.rec(body)
        self.send_response(503); self.send_header('content-type', 'application/json'); self.end_headers()
        self.wfile.write(b'{"error":{"message":"capture endpoint: no model here","type":"capture"}}')

ThreadingHTTPServer(('127.0.0.1', PORT), H).serve_forever()
