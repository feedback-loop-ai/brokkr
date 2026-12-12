# turn: plant-user-mcp  home: /var/tmp/probe-pi/homeI  cwd: /var/tmp/probe-pi/work/iso-parent/ws  key-env: none  stdin: /dev/null  timeout: 60
# extra env:
env -i HOME=/var/tmp/probe-pi/homeI PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeI/... \<none\ key\ env\> pi mcp add user-sentinel -- /usr/bin/python3 /var/tmp/probe-pi/ctl/sentinel.py user
