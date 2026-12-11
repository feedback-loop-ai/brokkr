# turn: named-model-qwen4max-low  home: /var/tmp/probe-pi/homeDS  cwd: /var/tmp/probe-pi/work/named-model-qwen4max-low  key-env: dashscope  stdin: /dev/null  timeout: 150
# extra env:
env -i HOME=/var/tmp/probe-pi/homeDS PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeDS/... \<dashscope\ key\ env\> pi -p --mode json --no-session --no-tools --model qwen-token-plan/qwen4-max --thinking low -- Reply\ with\ exactly\ READY
