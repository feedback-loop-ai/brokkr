import json,sys,glob,os
for f in sorted(glob.glob(sys.argv[1]+'/*.json')):
    d=json.load(open(f)); b=d.get('body') or {}
    tools=[]
    for t in b.get('tools',[]) or []:
        if t.get('type')=='namespace': tools.append(t['name']+':['+','.join(x['name'] for x in t['tools'])+']')
        else: tools.append(t.get('name') or t.get('type'))
    inp=b.get('input',[]) if isinstance(b,dict) else []
    kinds=[(i.get('type'),i.get('role')) for i in inp if isinstance(i,dict)]
    print(os.path.basename(f), d['method'], d['path'], d.get('headers_kept',{}).get('x-tbh-agent-role'),
      'model=',b.get('model'),'reasoning=',b.get('reasoning'),'instr=',len(b.get('instructions') or ''),
      'tools=',tools if len(sys.argv)>2 else len(tools),'input=',kinds)
