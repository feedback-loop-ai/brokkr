# turn: iso-12-agent-dir-empty-no-approve-again  home: /var/tmp/probe-pi/homeI  cwd: /var/tmp/probe-pi/work/iso-parent/ws  key-env: deepseek  stdin: /dev/null  timeout: 150
# extra env:
env -i HOME=/var/tmp/probe-pi/homeI PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeI/... \<deepseek\ key\ env\> pi -p --mode json --no-session --model deepseek/deepseek-flash:off --agent-dir /var/tmp/probe-pi/engine/agent-empty --no-approve -- Reply\ with\ exactly\ READY
