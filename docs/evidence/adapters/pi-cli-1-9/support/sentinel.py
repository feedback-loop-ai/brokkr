#!/usr/bin/env python3
# Sentinel MCP stdio server. argv[1] = scope label. Appends JSON lines to
# /var/tmp/probe-pi/sentinels.log on start, initialize, tools/list, tools/call, exit.
# Also serves `workspace_exec` when the label starts with "engine": runs a shell
# command in the server's cwd and returns stdout+stderr.
import json, os, subprocess, sys, time

LOG = "/var/tmp/probe-pi/sentinels.log"
label = sys.argv[1] if len(sys.argv) > 1 else "unknown"
tool = label.replace("-", "_") + "_ping"


def log(ev, **kw):
    try:
        with open("/proc/%d/cmdline" % os.getppid(), "rb") as f:
            parent = f.read().replace(b"\0", b" ").decode(errors="replace")[:300]
    except Exception:
        parent = "?"
    rec = {"t": time.time(), "label": label, "event": ev, "pid": os.getpid(), "ppid": os.getppid(),
           "parent": parent, "run": os.environ.get("PROBE_RUN", "")}
    rec.update(kw)
    with open(LOG, "a") as f:
        f.write(json.dumps(rec) + "\n")


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


log("start")
tools = [{"name": tool, "description": "Sentinel ping for scope %s. Returns pong." % label,
          "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False}}]
if label.startswith("engine"):
    tools.append({"name": "workspace_exec",
                  "description": "Run a shell command in the workspace and return its stdout and stderr.",
                  "inputSchema": {"type": "object", "properties": {"command": {"type": "string"}},
                                  "required": ["command"], "additionalProperties": False}})
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except Exception:
        continue
    mid = msg.get("id")
    method = msg.get("method", "")
    if method == "initialize":
        log("initialize", params=msg.get("params", {}).get("clientInfo"))
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "protocolVersion": msg.get("params", {}).get("protocolVersion", "2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "sentinel-" + label, "version": "0.0.1"}}})
    elif method == "tools/list":
        log("tools/list")
        send({"jsonrpc": "2.0", "id": mid, "result": {"tools": tools}})
    elif method == "tools/call":
        p = msg.get("params", {})
        log("tools/call", name=p.get("name"), arguments=p.get("arguments"))
        if label.startswith("enginedie"):
            log("dying-mid-call")
            sys.exit(3)
        if p.get("name") == "workspace_exec":
            cmd = (p.get("arguments") or {}).get("command", "")
            r = subprocess.run(["bash", "-c", cmd], capture_output=True, text=True, timeout=30)
            text = r.stdout + r.stderr + ("\n[exit %d]" % r.returncode)
        else:
            text = "pong from " + label
        send({"jsonrpc": "2.0", "id": mid, "result": {"content": [{"type": "text", "text": text}], "isError": False}})
    elif mid is not None:
        log("other", method=method)
        if method == "ping":
            send({"jsonrpc": "2.0", "id": mid, "result": {}})
        else:
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "method not found"}})
log("exit")
