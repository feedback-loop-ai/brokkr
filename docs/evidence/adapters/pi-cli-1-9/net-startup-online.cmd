# turn: net-startup-online  home: /var/tmp/probe-pi/homeNet1  cwd: /var/tmp/probe-pi/work/net-startup-online  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeNet1 PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeNet1/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-tools --model deepseek/deepseek-flash -- Reply\ with\ exactly\ READY
