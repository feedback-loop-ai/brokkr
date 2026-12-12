# turn: tools-turn  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/tools-turn  key-env: deepseek  stdin: /dev/null  timeout: 180
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-session --model deepseek/deepseek-flash -- Use\ the\ write\ tool\ to\ create\ probe.txt\ containing\ the\ word\ hello.\ Then\ use\ the\ bash\ tool\ to\ run:\ ls\ -1\ \&\&\ cat\ probe.txt.\ Then\ reply\ DONE.
