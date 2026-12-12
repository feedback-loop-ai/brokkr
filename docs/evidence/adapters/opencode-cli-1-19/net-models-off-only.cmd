cwd: /var/tmp/probe-opencode/work/net3
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-net3 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-net3/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-net3/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-net3/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-net3/.local/state OPENCODE_DISABLE_MODELS_FETCH=1 timeout 150 strace -f -qq -s 400 -e trace=connect\,sendmmsg -e signal=none -o /var/tmp/probe-opencode/rec/net-models-off-only.strace opencode run --format json -m deepseek/deepseek-flash Reply\ with\ exactly\ READY
elapsed_s: 4.510638354
