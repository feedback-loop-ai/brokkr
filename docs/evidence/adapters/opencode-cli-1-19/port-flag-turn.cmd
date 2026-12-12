cwd: /var/tmp/probe-opencode/work/port
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-l1 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-l1/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-l1/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-l1/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-l1/.local/state timeout 120 strace -f -qq -e trace=bind\,listen -e signal=none -o /var/tmp/probe-opencode/rec/port-flag-turn.strace opencode run --format json --port 45991 -m deepseek/deepseek-flash Reply\ with\ exactly\ READY
elapsed_s: 3.067699181
