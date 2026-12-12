cwd: /var/tmp/probe-opencode/work/net2
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-net2 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-net2/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-net2/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-net2/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-net2/.local/state OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_DISABLE_AUTOUPDATE=1 timeout 150 strace -f -qq -s 400 -e trace=connect\,sendmmsg -e signal=none -o /var/tmp/probe-opencode/rec/net-quiet-turn.strace opencode run --format json -m deepseek/deepseek-flash Reply\ with\ exactly\ READY
elapsed_s: 3.517520187
