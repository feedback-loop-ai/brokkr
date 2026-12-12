# turn: stdin-plus-argv-turn  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/stdin-plus-argv-turn  key-env: deepseek  stdin: /var/tmp/probe-pi/ctl/prompt-stdin2.txt  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<deepseek\ key\ env\> pi -p --mode json --no-session --no-tools --model deepseek/deepseek-flash -- and\ then\ the\ word\ ARGV
