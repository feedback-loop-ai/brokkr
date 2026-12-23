#!/usr/bin/env python3
"""Minimal stdio MCP server for the grok lab.

argv: sentinel_mcp.py <scope> [<logfile>]
On start it appends 'start <scope> pid=<pid> ppid=<ppid> cwd=<cwd>' to the log
(default /var/tmp/probe-grok/sentinels.log); on each tools/call it appends
'call <scope> <tool> <args-json>'. It exposes one tool, sentinel_ping, which
answers 'PONG-<scope>'.
"""
import json, os, sys, time

scope = sys.argv[1] if len(sys.argv) > 1 else 'unnamed'
log = sys.argv[2] if len(sys.argv) > 2 else '/var/tmp/probe-grok/sentinels.log'


def note(line):
    with open(log, 'a') as f:
        f.write(f'{time.strftime("%H:%M:%S")} {line}\n')


note(f'start {scope} pid={os.getpid()} ppid={os.getppid()} cwd={os.getcwd()}')


def send(obj):
    sys.stdout.write(json.dumps(obj) + '\n')
    sys.stdout.flush()


TOOL = {
    'name': 'sentinel_ping',
    'description': f'Lab sentinel tool of scope {scope}. Returns PONG-{scope}.',
    'inputSchema': {'type': 'object', 'properties': {'note': {'type': 'string'}}},
}

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    try:
        msg = json.loads(raw)
    except Exception:
        continue
    mid, method = msg.get('id'), msg.get('method')
    if method == 'initialize':
        pv = (msg.get('params') or {}).get('protocolVersion', '2025-06-18')
        send({'jsonrpc': '2.0', 'id': mid, 'result': {
            'protocolVersion': pv,
            'capabilities': {'tools': {'listChanged': False}},
            'serverInfo': {'name': f'sentinel-{scope}', 'version': '0.1'}}})
    elif method == 'tools/list':
        send({'jsonrpc': '2.0', 'id': mid, 'result': {'tools': [TOOL]}})
    elif method == 'tools/call':
        p = msg.get('params') or {}
        note(f'call {scope} {p.get("name")} {json.dumps(p.get("arguments"))}')
        send({'jsonrpc': '2.0', 'id': mid, 'result': {
            'content': [{'type': 'text', 'text': f'PONG-{scope}'}], 'isError': False}})
    elif mid is not None:
        if method in ('resources/list', 'prompts/list', 'resources/templates/list'):
            key = {'resources/list': 'resources', 'prompts/list': 'prompts',
                   'resources/templates/list': 'resourceTemplates'}[method]
            send({'jsonrpc': '2.0', 'id': mid, 'result': {key: []}})
        elif method == 'ping':
            send({'jsonrpc': '2.0', 'id': mid, 'result': {}})
        else:
            send({'jsonrpc': '2.0', 'id': mid, 'error': {'code': -32601, 'message': 'method not found'}})
note(f'exit {scope} pid={os.getpid()}')
