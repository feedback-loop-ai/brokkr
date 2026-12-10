cwd: /var/tmp/probe-opencode/work/net1
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-net1 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-net1/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-net1/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-net1/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-net1/.local/state timeout 150 strace -f -qq -s 400 -e trace=connect\,sendto\,sendmsg\,sendmmsg\,write\,execve -e signal=none -o /var/tmp/probe-opencode/rec/net-cold-turn.strace opencode run --format json -m deepseek/deepseek-flash Reply\ with\ exactly\ READY
elapsed_s: 3.681343376
