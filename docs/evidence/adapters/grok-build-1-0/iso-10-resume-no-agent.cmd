cwd: /var/tmp/probe-grok/work/mcp/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/mcp-engine PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format stream-json -m grok-4.7 -r 01a269fd-655f-73c0-a36a-52d172af4065
