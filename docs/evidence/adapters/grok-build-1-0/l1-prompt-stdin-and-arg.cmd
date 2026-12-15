cwd: /var/tmp/probe-grok/work/l1-prompt
stdin: /var/tmp/probe-grok/work/stdin-prompt.txt
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ argpong --output-format stream-json -m grok-4.7
