# turn: named-model-glm54-custom  home: /var/tmp/probe-pi/homeDS2  cwd: /var/tmp/probe-pi/work/named-model-glm54-custom  key-env: dashscope  stdin: /dev/null  timeout: 150
# extra env:
env -i HOME=/var/tmp/probe-pi/homeDS2 PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeDS2/... \<dashscope\ key\ env\> pi -p --mode json --no-session --no-tools --model dashscope/glm-5.4:high -- Reply\ with\ exactly\ READY
