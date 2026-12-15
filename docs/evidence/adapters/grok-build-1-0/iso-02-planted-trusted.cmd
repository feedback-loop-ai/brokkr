cwd: /var/tmp/probe-grok/work/mcp/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/mcp-planted PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format streaming-messages-json -m grok-4.7 --trust
