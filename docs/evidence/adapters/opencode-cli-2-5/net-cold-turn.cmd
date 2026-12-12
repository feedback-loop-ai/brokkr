cwd: /var/tmp/probe-opencode2/work/net
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode2/homes/net-cold PATH=/var/tmp/probe-opencode2/inst/2.5.1:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode2/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode2/homes/net-cold/.config XDG_DATA_HOME=/var/tmp/probe-opencode2/homes/net-cold/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode2/homes/net-cold/.cache XDG_STATE_HOME=/var/tmp/probe-opencode2/homes/net-cold/.local/state timeout 120 strace -f -qq -s 300 -e trace=connect\,sendto\,sendmmsg -e signal=none -o /var/tmp/probe-opencode2/rec/net-cold-turn.strace opencode run --standalone --format json --title net -m deepseek/deepseek-flash Reply\ with\ exactly\ READY
elapsed_s: 3.366042133
