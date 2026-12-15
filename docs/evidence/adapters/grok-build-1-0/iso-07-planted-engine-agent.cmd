cwd: /var/tmp/probe-grok/work/mcp/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/mcp-planted PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp GROK_CLAUDE_MCPS_ENABLED=0 GROK_CURSOR_MCPS_ENABLED=0
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format streaming-messages-json -m grok-4.7 --agent /var/tmp/probe-grok/work/mcp/engine-agent-list.md
