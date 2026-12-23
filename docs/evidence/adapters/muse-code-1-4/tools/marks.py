import json,sys,glob,re,os
# marks.py REQDIR : which MARK-* tokens appear in POST bodies, per role
found={}
for f in sorted(glob.glob(sys.argv[1]+'/*.json')):
    d=json.load(open(f))
    if d['method']!='POST': continue
    role=d.get('headers_kept',{}).get('x-tbh-agent-role','?')
    s=json.dumps(d['body'])
    for m in set(re.findall(r'MARK-[A-Z-]+[A-Z]', s)):
        found.setdefault(m,set()).add(role)
for m in sorted(found): print(m, sorted(found[m]))
if not found: print('(no markers)')
