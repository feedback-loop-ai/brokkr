cwd: /var/tmp/probe-grok/work/l1-err
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/corrupt PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format stream-json -m grok-4.7
