# turn: net-startup-offline  home: /var/tmp/probe-pi/homeNet2  cwd: /var/tmp/probe-pi/work/net-startup-offline  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeNet2 PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeNet2/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-tools --offline --model deepseek/deepseek-flash -- Reply\ with\ exactly\ READY
