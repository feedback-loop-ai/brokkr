#!/usr/bin/env python3
"""Lab allow gate for grok's PreToolUse hook: a shell call runs only when its whole command is one
granted program with plain arguments; anything else is denied with a reason, and the turn goes on."""
import json, os, sys, shlex
MODE = sys.argv[1]  # "updated": allow carries updatedInput; "silent": allow is exit 0 with no output
args = sys.argv[2:]
LOG = args[0] if args else None
GRANTS = args[1:]
TIN = {}
def reply(decision, reason=""):
    if decision == "allow" and MODE == "silent":
        sys.exit(0)
    out = {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": decision}}
    if decision == "allow" and MODE == "updated":
        out["hookSpecificOutput"]["updatedInput"] = TIN
    if reason: out["hookSpecificOutput"]["permissionDecisionReason"] = reason
    print(json.dumps(out)); sys.exit(0)
try:
    ev = json.loads(sys.stdin.readline())
except Exception:
    print("unreadable hook event", file=sys.stderr); sys.exit(2)
if LOG:
    with open(LOG, "a") as f: f.write(json.dumps(ev) + "\n")
tin = ev.get("tool_input") or ev.get("toolInput") or {}
TIN = tin
if not isinstance(tin, dict) or "command" not in tin:
    reply("allow")
cmd = tin.get("command") or ""
if isinstance(cmd, list):
    cmd = " ".join(map(str, cmd))
if any(c in cmd for c in ";&|`$<>()\n\\"):
    reply("deny", "brokkr gate: one granted program per call, no shell operators")
try:
    words = shlex.split(cmd)
except ValueError:
    reply("deny", "brokkr gate: unparseable command")
if words and words[0] in GRANTS:
    reply("allow")
reply("deny", f"brokkr gate: {words[0] if words else cmd!r} is not granted to this seat")
