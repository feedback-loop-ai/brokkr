# turn: tools-declared-default  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/tool-less-turn  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --model deepseek/deepseek-flash:off --no-session --agent-dir /var/tmp/probe-pi/engine/agent-defaultp -- Reply\ with\ exactly\ READY
