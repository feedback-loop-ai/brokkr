# turn: ultra-refresh-link  agent dir: /var/tmp/probe-pi/engine/ultra-agent-link whose auth.json is a symlink to the lab-owned /var/tmp/probe-pi/engine/ultra-credstore/auth.json (a copy of the operator's entry taken before ultra-refresh-copy; same refresh token)  stdout: discarded (bearer token)  date: 2026-12-12T17:16:22Z
# env names: HOME PATH TMPDIR PI_CODING_AGENT_DIR; strace -f -e trace=openat,rename,renameat2,mkdir,rmdir,unlink,unlinkat
pi auth print-bearer-token --provider google-ai-ultra --min-expiry 55m
