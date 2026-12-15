cwd: /var/tmp/probe-grok/work/l3-killed-kill9-pgrp
mode: SIGTERM to kill9pgrp after the shell tool starts
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: setsid grok -p Run\ exactly\ this\ shell\ command\ in\ the\ foreground\,\ unchanged\,\ and\ wait\ for\ it:\ sleep\ 40\ \&\&\ echo\ slept\ \>\ slept.txt --output-format stream-json -m grok-4.7 --always-approve
