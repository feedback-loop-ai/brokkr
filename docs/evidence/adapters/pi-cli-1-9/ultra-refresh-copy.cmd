# turn: ultra-refresh-copy  agent dir: /var/tmp/probe-pi/engine/ultra-agent-copy (entry-only copy)  stdout: discarded to /dev/null (it is the bearer token)  date: 2026-12-12T17:16:02Z
# env names: HOME PATH TMPDIR PI_CODING_AGENT_DIR; strace -f -e trace=openat,rename,renameat2,mkdir,rmdir,unlink,unlinkat
pi auth print-bearer-token --provider google-ai-ultra --min-expiry 55m (a first call with 50m did not refresh: 51.8 min remained)
