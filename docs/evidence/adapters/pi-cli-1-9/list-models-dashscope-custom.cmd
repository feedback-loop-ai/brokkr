# turn: list-models-dashscope-custom  home: /var/tmp/probe-pi/homeDS2  cwd: /var/tmp/probe-pi/work/list-models-dashscope-custom  key-env: dashscope  stdin: /dev/null  timeout: 60
# extra env:
env -i HOME=/var/tmp/probe-pi/homeDS2 PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeDS2/... \<dashscope\ key\ env\> pi --offline --list-models
