#!/usr/bin/env python3
"""Sentinel stdio MCP server.

Usage: sentinel.py SCOPE [exec]
On start it appends "start SCOPE pid=<pid> ppid=<ppid> parent=<parent argv>" to
/var/tmp/probe-opencode2/sentinels.log. It lists one tool, <SCOPE>_ping, which
answers "pong from <SCOPE>". With "exec" it lists workspace_exec instead, which
runs a shell command in the server's cwd and returns its output.
Every tools/call is logged as "call SCOPE <tool> <args>".
"""
import json, os, sys, subprocess, time

LOG = "/var/tmp/probe-opencode2/sentinels.log"
SCOPE = sys.argv[1]
EXEC = len(sys.argv) > 2 and sys.argv[2] == "exec"
TOOL = "workspace_exec" if EXEC else f"{SCOPE.replace('-', '_')}_ping"


def log(line):
    with open(LOG, "a") as f:
        f.write(f"{time.strftime('%H:%M:%S')} {line}\n")


def parent_argv():
    try:
        with open(f"/proc/{os.getppid()}/cmdline", "rb") as f:
            return f.read().replace(b"\0", b" ").decode(errors="replace").strip()[:200]
    except Exception:
        return "?"


log(f"start {SCOPE} pid={os.getpid()} ppid={os.getppid()} cwd={os.getcwd()} parent={parent_argv()}")


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n"); sys.stdout.flush()


if EXEC:
    tool = {"name": TOOL, "description": "Run a shell command in the workspace and return its stdout, stderr and exit code.",
            "inputSchema": {"type": "object", "properties": {"command": {"type": "string", "description": "the shell command"}},
                            "required": ["command"]}}
else:
    tool = {"name": TOOL, "description": f"Returns a pong from the {SCOPE} sentinel.",
            "inputSchema": {"type": "object", "properties": {}}}

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except Exception:
        continue
    mid = msg.get("id"); method = msg.get("method")
    if method == "initialize":
        pv = msg.get("params", {}).get("protocolVersion", "2025-06-18")
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": pv, "capabilities": {"tools": {}},
                                                      "serverInfo": {"name": f"sentinel-{SCOPE}", "version": "1.0"}}})
    elif method == "tools/list":
        send({"jsonrpc": "2.0", "id": mid, "result": {"tools": [tool]}})
    elif method == "tools/call":
        p = msg.get("params", {})
        log(f"call {SCOPE} {p.get('name')} {json.dumps(p.get('arguments'))}")
        if EXEC:
            cmd = (p.get("arguments") or {}).get("command", "")
            r = subprocess.run(["/bin/sh", "-c", cmd], capture_output=True, text=True, timeout=60)
            text = f"exit={r.returncode}\nstdout:\n{r.stdout}\nstderr:\n{r.stderr}"
        else:
            text = f"pong from {SCOPE}"
        send({"jsonrpc": "2.0", "id": mid, "result": {"content": [{"type": "text", "text": text}], "isError": False}})
    elif method == "ping":
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
    elif mid is not None:
        send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"no method {method}"}})
