# turn: auth-check-dashscope  home: /var/tmp/probe-pi/homeDS  cwd: /var/tmp/probe-pi/work/auth-check-dashscope  key-env: dashscope  stdin: /dev/null  timeout: 30
# extra env:
env -i HOME=/var/tmp/probe-pi/homeDS PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeDS/... \<dashscope\ key\ env\> pi auth check --model qwen-token-plan/qwen4-max --json
