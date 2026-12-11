cwd: /var/tmp/probe-opencode/work/bundled
key: tokenplan (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-bundled PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-bundled/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-bundled/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-bundled/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-bundled/.local/state OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_DISABLE_AUTOUPDATE=1 timeout 60 strace -f -qq -e trace=connect -e signal=none -o /var/tmp/probe-opencode/rec/bundled-catalog-alibaba-token-plan.strace opencode models alibaba-token-plan --verbose
elapsed_s: 1.903979445
