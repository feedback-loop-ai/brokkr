# turn: resume-unknown-session  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/resume-ws  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-tools --model deepseek/deepseek-flash:off --no-approve --session-dir /var/tmp/probe-pi/engine/sessions-B --session 00000000-0000-4000-8000-000000000000 -- What\ is\ the\ code\ word\?\ Reply\ with\ only\ the\ word\,\ or\ NONE.
