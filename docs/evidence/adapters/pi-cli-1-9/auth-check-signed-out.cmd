# turn: auth-check-signed-out  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/auth-check-signed-out  key-env: none  stdin: /dev/null  timeout: 30
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<none\ key\ env\> pi auth check --provider deepseek --json
