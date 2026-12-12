# turn: thinking-unmapped-low  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/thinking-unmapped-low  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-tools --model deepseek/deepseek-v4-pro --thinking low -- Reply\ with\ exactly\ READY
