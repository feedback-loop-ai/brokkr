import json,sys,re,glob
for f in sorted(glob.glob(sys.argv[1]+"/req-*.json")):
  d=json.load(open(f)); s=json.dumps(d)
  names=[(t.get("function") or {}).get("name") or t.get("name") for t in d.get("tools",[])]
  print(f.split("/")[-1], "tools=",names)
  print("   markers:", sorted(set(re.findall(r"(?:CTX|SKILL|SENT)-[A-Z0-9-]+[A-Z0-9]", s))))
