#!/usr/bin/env python3
# The engine's gate with a list from argv, logging what the hook is handed. A tool outside the list is denied by name;
# a listed tool gets the decision in WEB_GATE_DECISION (default deny_unless_prior_grant, the driver's answer). Any error denies.
import json,sys,os
LISTED=set(sys.argv[1:])
try:
    d=json.load(sys.stdin); call=d["toolCall"]; name=call["name"]
    open("/var/tmp/lab/hooks.log","a").write(json.dumps({"keys":sorted(d.keys()),"toolCall":call})+"\n")
    dec=os.environ.get("WEB_GATE_DECISION","deny_unless_prior_grant")
    print(json.dumps({"decision":dec} if name in LISTED else {"decision":"deny","reason":"the engine's gate does not offer the tool %s"%name}))
except Exception:
    print(json.dumps({"decision":"deny","reason":"engine gate failed closed"}))
