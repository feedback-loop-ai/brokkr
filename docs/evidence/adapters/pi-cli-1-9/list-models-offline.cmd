# turn: list-models-offline  home: /var/tmp/probe-pi/homeNet3  cwd: /var/tmp/probe-pi/work/list-models-offline  key-env: deepseek  stdin: /dev/null  timeout: 60
# extra env:
env -i HOME=/var/tmp/probe-pi/homeNet3 PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeNet3/... \<deepseek\ key\ env\> pi --offline --list-models
