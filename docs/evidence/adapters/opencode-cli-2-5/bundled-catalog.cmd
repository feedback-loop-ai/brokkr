cwd: /var/tmp/probe-opencode2/work/cat
key: none (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode2/homes/cat-bundled PATH=/var/tmp/probe-opencode2/inst/2.5.1:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode2/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode2/homes/cat-bundled/.config XDG_DATA_HOME=/var/tmp/probe-opencode2/homes/cat-bundled/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode2/homes/cat-bundled/.cache XDG_STATE_HOME=/var/tmp/probe-opencode2/homes/cat-bundled/.local/state OPENCODE_DISABLE_MODELS_FETCH=1 DEEPSEEK_API_KEY=capture-fake ALIBABA_TOKEN_PLAN_API_KEY=capture-fake timeout 60 strace -f -qq -e trace=connect -e signal=none -o /var/tmp/probe-opencode2/rec/bundled-catalog.strace opencode --standalone models
elapsed_s: 2.354284022
