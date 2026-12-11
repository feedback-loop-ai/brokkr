# turn: text-mode-provider-error  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/text-mode-provider-error  key-env: deepseek  stdin: /dev/null  timeout: 90
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --no-session --no-tools --model deepseek/no-such-model -- Reply\ with\ exactly\ READY
