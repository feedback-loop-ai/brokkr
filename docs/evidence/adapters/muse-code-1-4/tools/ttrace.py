import json,sys
# ttrace.py STDERR : summarize MUSE_TRANSPORT_TRACE requests and completed responses
for l in open(sys.argv[1], errors='replace').read().splitlines():
    if l.startswith('REQUEST: '):
        try: b=json.loads(l[9:], strict=False)
        except Exception: print('REQUEST (unparsed)'); continue
        tools=[]
        for t in b.get('tools',[]) or []:
            tools.append(t['name']+('['+','.join(x['name'] for x in t.get('tools',[]))+']' if t.get('type')=='namespace' else ''))
        print('REQUEST model=%s effort=%s tools=%d' % (b.get('model'), (b.get('reasoning') or {}).get('effort'), len(tools)))
    elif l.startswith('SSE RESPONSE: ') and ('response.completed' in l[:60] or 'response.failed' in l[:60] or 'response.incomplete' in l[:60]):
        data=l.split('\\ndata: ',1)[1]
        try:
            d=json.loads(data, strict=False); r=d['response']
            print('  %s served_model=%s usage=%s' % (d.get('type'), r.get('model'), json.dumps(r.get('usage'))))
        except Exception as e: print('  parse fail', e)
