cwd: /var/tmp/probe-grok/work/l1-tools2
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format streaming-messages-json -m grok-4.7 --disable-web-search --no-subagents --no-plan --no-memory
