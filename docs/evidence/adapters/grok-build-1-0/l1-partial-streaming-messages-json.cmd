cwd: /var/tmp/probe-grok/work/l1-partial2
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Count\ from\ 1\ to\ 5\,\ one\ number\ per\ line. --output-format streaming-messages-json -m grok-4.7 --include-partial-messages
