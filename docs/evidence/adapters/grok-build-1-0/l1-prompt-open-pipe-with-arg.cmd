cwd: /var/tmp/probe-grok/work/l1-prompt
stdin: OPENPIPE
timeout: 60
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ pipepong --output-format stream-json -m grok-4.7
