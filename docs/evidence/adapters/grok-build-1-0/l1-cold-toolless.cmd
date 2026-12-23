cwd: /var/tmp/probe-grok/work/l1-cold-toolless
stdin: /dev/null
timeout: 300
wrap: strace -f -qq -e trace=connect,sendto,sendmmsg,execve,clone3,clone -s 200 -o /var/tmp/probe-grok/rec/l1-cold-toolless.strace
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format stream-json -m grok-4.7
