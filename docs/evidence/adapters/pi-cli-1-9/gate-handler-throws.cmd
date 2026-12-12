# turn: gate-handler-throws  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/gate-handler-throws  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-extensions -e /var/tmp/probe-pi/ctl/throwing-gate.ts --model deepseek/deepseek-flash:off -- Use\ the\ bash\ tool\ to\ run\ exactly:\ touch\ thrown.txt\ .\ Then\ reply\ DONE.
