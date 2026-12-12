cwd: /var/tmp/probe-opencode/work/models1
key: none (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-m1 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-m1/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-m1/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-m1/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-m1/.local/state timeout 90 strace -f -qq -e trace=connect -e signal=none -o /var/tmp/probe-opencode/rec/models-list-cold.strace opencode models --print-logs --log-level DEBUG
elapsed_s: 2.139253464
