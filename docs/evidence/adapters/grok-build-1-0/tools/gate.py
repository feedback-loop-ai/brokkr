#!/usr/bin/env python3
"""Lab allow gate for grok's PreToolUse hook: a shell call runs only when its whole command is one
granted program with plain arguments; anything else is denied with a reason, and the turn goes on."""
import json, os, sys, shlex
GRANTS = [g for g in os.environ.get("GATE_GRANTS", "").split(",") if g]
LOG = os.environ.get("GATE_LOG")
def reply(decision, reason=""):
    out = {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": decision}}
    if reason: out["hookSpecificOutput"]["permissionDecisionReason"] = reason
    print(json.dumps(out)); sys.exit(0)
try:
    ev = json.loads(sys.stdin.readline())
except Exception:
    print("unreadable hook event", file=sys.stderr); sys.exit(2)
if LOG:
    with open(LOG, "a") as f: f.write(json.dumps({k: ev.get(k) for k in ("toolName", "toolInput", "toolInputTruncated", "permissionMode")}) + "\n")
tool = ev.get("toolName")
if tool not in ("run_terminal_command",):
    reply("allow")
if ev.get("toolInputTruncated") is not False:
    reply("deny", "brokkr gate: a truncated command is refused")
cmd = (ev.get("toolInput") or {}).get("command", "")
if any(c in cmd for c in ";&|`$<>()\n\\"):
    reply("deny", "brokkr gate: one granted program per call, no shell operators")
try:
    words = shlex.split(cmd)
except ValueError:
    reply("deny", "brokkr gate: unparseable command")
if words and words[0] in GRANTS:
    reply("allow")
reply("deny", f"brokkr gate: {words[0] if words else cmd!r} is not granted to this seat")
