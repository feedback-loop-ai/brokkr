cwd: /var/tmp/probe-grok/work/l1-tel
stdin: /dev/null
timeout: 300
wrap: strace -f -qq -e trace=connect,sendto,sendmmsg -s 200 -o /var/tmp/probe-grok/rec/l1-telemetry-off.strace
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp GROK_TELEMETRY_ENABLED=0 DISABLE_TELEMETRY=1 GROK_TELEMETRY_TRACE_UPLOAD=0 GROK_DISABLE_AUTOUPDATER=1 DISABLE_ERROR_REPORTING=1
argv: grok -p Reply\ with\ exactly\ the\ word:\ pong --output-format json -m grok-4.7 --debug-file /var/tmp/probe-grok/dbg/l1-telemetry-off.debug
