# turn: ext-missing  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/ext-missing  key-env: deepseek  stdin: /dev/null  timeout: 60
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-extensions -e /var/tmp/probe-pi/ctl/no-such-ext.ts --allow-bash ls --model deepseek/deepseek-flash -- Reply\ with\ exactly\ READY
