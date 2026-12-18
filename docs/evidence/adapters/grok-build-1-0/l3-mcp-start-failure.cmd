cwd: /var/tmp/probe-grok/work/l3/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/mcp-engine PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Call\ the\ MCP\ tool\ sentinel_ping\ once\ \(via\ search_tool\ and\ use_tool\)\ and\ reply\ with\ its\ text\,\ or\ say\ FAILED\ if\ you\ cannot. --output-format stream-json -m grok-4.7 --agent /var/tmp/probe-grok/work/mcp/engine-agent-broken.md --tools search_tool\,use_tool --allow MCPTool\(engine_sentinel__\*\) --disable-web-search --no-subagents --no-memory
