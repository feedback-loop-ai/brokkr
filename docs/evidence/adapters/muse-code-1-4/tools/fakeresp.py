#!/usr/bin/env python3
"""Fake Meta Model API (OpenAI Responses shape) on 127.0.0.1 for muse capture turns.

fakeresp.py PORT OUTDIR SCRIPT.json

Records every request as OUTDIR/NNN.json: method, path, header names, the values of a few
non-secret headers, and the JSON body. The authorization header's value is never stored.

GET /muse-code/models answers tools/catalog-response.json.
POST /v1/responses streams SSE. SCRIPT.json is {"steps": [...], "side": "text"} where each step is
{"text": "..."} or {"calls": [{"name": "...", "arguments": {...}}]}. The step for a request is
chosen by the number of runs of function_call_output items in its input (0 -> steps[0], ...). A request
SCRIPT.served_model, when set, is the model the response names.
A request whose x-tbh-agent-role is not "main" gets SCRIPT.roles[<role before ":">] or {"text": SCRIPT.side}. Past the last step: "DONE".
"""
import sys, json, os, threading, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1]); OUT = sys.argv[2]; SCRIPT = json.load(open(sys.argv[3]))
os.makedirs(OUT, exist_ok=True)
KEEP = {'x-tbh-agent-role', 'x-tbh-contributor-mode', 'user-agent', 'x-client-id', 'content-type',
        'x-tbh-invocation-kind'}
lock = threading.Lock(); n = [0]


def sse(w, ev, data):
    data['type'] = ev
    w.write(f'event: {ev}\ndata: {json.dumps(data)}\n\n'.encode()); w.flush()


class H(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(self, *a): pass

    def rec(self, body):
        with lock:
            n[0] += 1; i = n[0]
        try:
            b = json.loads(body) if body else None
        except Exception:
            b = {'_raw_len': len(body)}
        json.dump({'method': self.command, 'path': self.path,
                   'header_names': sorted(k.lower() for k in self.headers.keys()),
                   'headers_kept': {k.lower(): v for k, v in self.headers.items() if k.lower() in KEEP},
                   'body': b}, open(f'{OUT}/{i:03d}.json', 'w'), indent=1)
        return b

    def do_GET(self):
        self.rec(b'')
        if self.path.startswith('/muse-code/models'):
            body = open('/var/tmp/probe-muse/tools/catalog-response.json', 'rb').read()
            self.send_response(200); self.send_header('content-type', 'application/json')
            self.send_header('content-length', str(len(body))); self.end_headers(); self.wfile.write(body); return
        body = b'{"error":{"message":"not found"}}'
        self.send_response(404); self.send_header('content-type', 'application/json')
        self.send_header('content-length', str(len(body))); self.end_headers(); self.wfile.write(body)

    def do_POST(self):
        ln = int(self.headers.get('content-length') or 0)
        b = self.rec(self.rfile.read(ln)) or {}
        role = self.headers.get('x-tbh-agent-role', 'main')
        outs = 0; prev = None
        for it in b.get('input', []):
            t = it.get('type') if isinstance(it, dict) else None
            if t == 'function_call_output' and prev != 'function_call_output':
                outs += 1
            prev = t
        if role != 'main':
            step = SCRIPT.get('roles', {}).get(role.split(':')[0], {'text': SCRIPT.get('side', 'OK')})
        elif outs < len(SCRIPT['steps']):
            step = SCRIPT['steps'][outs]
        else:
            step = {'text': 'DONE'}
        if step.get('http_error'):
            body = json.dumps({'error': {'message': step['http_error'], 'type': 'invalid_request_error'}}).encode()
            self.send_response(step.get('status', 400)); self.send_header('content-type', 'application/json')
            self.send_header('content-length', str(len(body))); self.end_headers(); self.wfile.write(body); return
        self.send_response(200)
        self.send_header('content-type', 'text/event-stream')
        self.send_header('cache-control', 'no-cache')
        self.send_header('connection', 'close')
        self.end_headers()
        w = self.wfile
        rid = 'resp_' + uuid.uuid4().hex[:16]
        model = SCRIPT.get('served_model') or b.get('model', 'fake')
        base = {'id': rid, 'object': 'response', 'created_at': 0, 'model': model, 'status': 'in_progress', 'output': []}
        sse(w, 'response.created', {'sequence_number': 0, 'response': dict(base)})
        sse(w, 'response.in_progress', {'sequence_number': 1, 'response': dict(base)})
        output = []
        seq = 2
        if 'text' in step:
            mid = 'msg_' + uuid.uuid4().hex[:12]
            item = {'type': 'message', 'id': mid, 'role': 'assistant', 'status': 'in_progress', 'content': []}
            sse(w, 'response.output_item.added', {'sequence_number': seq, 'output_index': 0, 'item': item}); seq += 1
            sse(w, 'response.content_part.added', {'sequence_number': seq, 'item_id': mid, 'output_index': 0, 'content_index': 0,
                                                   'part': {'type': 'output_text', 'text': '', 'annotations': []}}); seq += 1
            sse(w, 'response.output_text.delta', {'sequence_number': seq, 'item_id': mid, 'output_index': 0, 'content_index': 0,
                                                  'delta': step['text'], 'logprobs': []}); seq += 1
            sse(w, 'response.output_text.done', {'sequence_number': seq, 'item_id': mid, 'output_index': 0, 'content_index': 0,
                                                 'text': step['text'], 'logprobs': []}); seq += 1
            part = {'type': 'output_text', 'text': step['text'], 'annotations': []}
            sse(w, 'response.content_part.done', {'sequence_number': seq, 'item_id': mid, 'output_index': 0, 'content_index': 0,
                                                  'part': part}); seq += 1
            done = {'type': 'message', 'id': mid, 'role': 'assistant', 'status': 'completed', 'content': [part]}
            sse(w, 'response.output_item.done', {'sequence_number': seq, 'output_index': 0, 'item': done}); seq += 1
            output.append(done)
        for k, c in enumerate(step.get('calls', [])):
            fid = 'fc_' + uuid.uuid4().hex[:12]; cid = 'call_' + uuid.uuid4().hex[:12]
            args = json.dumps(c.get('arguments', {}))
            item = {'type': 'function_call', 'id': fid, 'call_id': cid, 'name': c['name'], 'arguments': '', 'status': 'in_progress'}
            if 'namespace' in c:
                item['namespace'] = c['namespace']
            sse(w, 'response.output_item.added', {'sequence_number': seq, 'output_index': k, 'item': item}); seq += 1
            sse(w, 'response.function_call_arguments.delta', {'sequence_number': seq, 'item_id': fid, 'output_index': k, 'delta': args}); seq += 1
            sse(w, 'response.function_call_arguments.done', {'sequence_number': seq, 'item_id': fid, 'output_index': k, 'arguments': args}); seq += 1
            done = dict(item, arguments=args, status='completed')
            sse(w, 'response.output_item.done', {'sequence_number': seq, 'output_index': k, 'item': done}); seq += 1
            output.append(done)
        fin = dict(base, status='completed', output=output,
                   usage={'input_tokens': 100, 'input_tokens_details': {'cached_tokens': 7},
                          'output_tokens': 20, 'output_tokens_details': {'reasoning_tokens': 5}, 'total_tokens': 120})
        sse(w, 'response.completed', {'sequence_number': seq, 'response': fin})
        self.close_connection = True


ThreadingHTTPServer(('127.0.0.1', PORT), H).serve_forever()
