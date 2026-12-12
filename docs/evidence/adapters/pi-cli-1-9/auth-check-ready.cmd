# turn: auth-check-ready  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/auth-check-ready  key-env: deepseek  stdin: /dev/null  timeout: 30
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi auth check --provider deepseek --json
