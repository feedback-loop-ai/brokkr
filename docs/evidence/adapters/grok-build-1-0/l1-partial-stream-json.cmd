cwd: /var/tmp/probe-grok/work/l1-partial
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Count\ from\ 1\ to\ 5\,\ one\ number\ per\ line. --output-format stream-json -m grok-4.7 --include-partial-messages
