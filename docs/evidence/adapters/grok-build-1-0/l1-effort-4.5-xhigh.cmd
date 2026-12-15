cwd: /var/tmp/probe-grok/work/l1-effort
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format json -m grok-4.5 --reasoning-effort xhigh --debug-file /var/tmp/probe-grok/dbg/l1-effort-4.5-xhigh.debug
