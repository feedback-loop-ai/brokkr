import json,sys
for l in open(sys.argv[1]):
  try: e=json.loads(l)
  except Exception: print("NONJSON",l[:200]); continue
  p=e.get("part",{})
  if e["type"]=="tool_use":
    st=p["state"]; print("tool_use", p.get("tool"), st["status"], json.dumps(st.get("input"))[:160], "OUT=",repr(st.get("output",""))[:200], "ERR=",repr(st.get("error",""))[:300])
  elif e["type"]=="error": print("error", json.dumps(e["error"])[:600])
  else: print(e["type"], repr(p.get("text",""))[:160], p.get("reason",""), json.dumps(p.get("tokens","")) if p.get("tokens") else "", p.get("cost",""))
