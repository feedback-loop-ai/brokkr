# turn: bad-flag  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/bad-flag  key-env: deepseek  stdin: /dev/null  timeout: 60
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-tools --no-such-flag --model deepseek/deepseek-flash -- Reply\ with\ exactly\ READY
