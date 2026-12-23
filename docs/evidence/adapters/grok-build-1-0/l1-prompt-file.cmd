cwd: /var/tmp/probe-grok/work/l1-prompt
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok --prompt-file /var/tmp/probe-grok/work/prompt.txt --output-format stream-json -m grok-4.7
