# turn: list-models-dashscope-override  home: /var/tmp/probe-pi/homeDS  cwd: /var/tmp/probe-pi/work/list-models-dashscope-override  key-env: dashscope  stdin: /dev/null  timeout: 60
# extra env:
env -i HOME=/var/tmp/probe-pi/homeDS PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeDS/... \<dashscope\ key\ env\> pi --offline --list-models qwen
