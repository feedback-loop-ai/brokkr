#!/usr/bin/env python3
"""One line per stream-json row: type/subtype, tool calls with args and result kind, text, result."""
import json, sys
for line in open(sys.argv[1]):
    line = line.strip()
    if not line:
        continue
    try:
        d = json.loads(line)
    except Exception:
        print('NONJSON', line[:200]); continue
    t, st = d.get('type'), d.get('subtype', '')
    if t == 'tool_call':
        tc = d['tool_call']; k = [x for x in tc if x not in ('startedAtMs', 'completedAtMs')][0]
        body = tc[k]
        if k == 'function':
            args = body.get('arguments'); name = body.get('name')
        else:
            args = json.dumps(body.get('args')); name = k
        res = body.get('result')
        rs = ''
        if res is not None:
            rk = list(res.keys())[0] if isinstance(res, dict) else ''
            rs = ' -> ' + rk + ' ' + json.dumps(res)[:260]
        print(f'tool_call {st} {name} {str(args)[:200]}{rs if st == "completed" else ""}')
    elif t == 'assistant':
        c = d['message']['content']
        print('assistant', json.dumps(''.join(x.get('text', '') for x in c))[:300])
    elif t == 'result':
        print('result', st, d.get('is_error'), json.dumps(d.get('usage')))
    elif t == 'thinking':
        continue
    elif t == 'user':
        continue
    else:
        print(t, st, json.dumps(d)[:200])
