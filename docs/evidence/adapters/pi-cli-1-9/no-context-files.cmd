# turn: no-context-files  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/ctx-parent/child  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-tools --no-context-files --model deepseek/deepseek-flash:off -- List\ every\ code\ word\ that\ appears\ in\ your\ instructions\ or\ context\,\ comma-separated\,\ or\ reply\ NONE.
