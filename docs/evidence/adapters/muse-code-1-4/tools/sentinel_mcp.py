#!/usr/bin/env python3
"""Tiny stdio MCP server for the muse lab.

sentinel_mcp.py SCOPE [LOG]
Appends `start <scope> pid=<pid> ppid=<ppid> cwd=<cwd>` to LOG (default
/var/tmp/probe-muse/sentinels.log) when it starts, `call <scope> <tool> <args>` on each
tools/call and `list <scope>` on each tools/list. Exposes one tool, `sentinel_ping`, which
answers `PONG-<scope>`. Speaks newline-delimited JSON-RPC 2.0.
"""
import sys, os, json, time

SCOPE = sys.argv[1] if len(sys.argv) > 1 else 'unnamed'
LOG = sys.argv[2] if len(sys.argv) > 2 else '/var/tmp/probe-muse/sentinels.log'


def log(line):
    with open(LOG, 'a') as f:
        f.write(f'{time.strftime("%H:%M:%S")} {line}\n')


log(f'start {SCOPE} pid={os.getpid()} ppid={os.getppid()} cwd={os.getcwd()}')


def send(obj):
    sys.stdout.write(json.dumps(obj) + '\n'); sys.stdout.flush()


TOOL = {'name': 'sentinel_ping',
        'description': 'Answer PONG with the server scope. Call it when asked to ping the sentinel.',
        'inputSchema': {'type': 'object', 'properties': {'note': {'type': 'string'}}, 'additionalProperties': False}}

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except Exception:
        continue
    mid = msg.get('id'); method = msg.get('method')
    if method == 'initialize':
        pv = (msg.get('params') or {}).get('protocolVersion', '2025-06-18')
        send({'jsonrpc': '2.0', 'id': mid, 'result': {'protocolVersion': pv, 'capabilities': {'tools': {}},
                                                     'serverInfo': {'name': f'sentinel-{SCOPE}', 'version': '1.0'}}})
    elif method == 'tools/list':
        log(f'list {SCOPE}')
        send({'jsonrpc': '2.0', 'id': mid, 'result': {'tools': [TOOL]}})
    elif method == 'tools/call':
        p = msg.get('params') or {}
        log(f'call {SCOPE} {p.get("name")} {json.dumps(p.get("arguments"))}')
        send({'jsonrpc': '2.0', 'id': mid, 'result': {'content': [{'type': 'text', 'text': f'PONG-{SCOPE}'}], 'isError': False}})
    elif method == 'ping':
        send({'jsonrpc': '2.0', 'id': mid, 'result': {}})
    elif mid is not None:
        send({'jsonrpc': '2.0', 'id': mid, 'error': {'code': -32601, 'message': f'no method {method}'}})
log(f'exit {SCOPE} pid={os.getpid()}')
