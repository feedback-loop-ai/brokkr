# turn: hostile-sessiondir-engine-override  home: /var/tmp/probe-pi/homeH  cwd: /var/tmp/probe-pi/work/hostile-sessiondir  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeH PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeH/... \<deepseek\ key\ env\> pi -p --mode json --no-tools --model deepseek/deepseek-flash:off --no-approve --session-dir /var/tmp/probe-pi/engine/sessions-A -- Reply\ with\ exactly\ READY
