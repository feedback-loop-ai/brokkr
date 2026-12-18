cwd: /var/tmp/probe-grok/work/l2/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/l2 PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ OK --output-format json -m grok-4.7 -s brokkr-run-1
