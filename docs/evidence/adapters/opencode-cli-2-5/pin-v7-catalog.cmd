cwd: /var/tmp/probe-opencode2/work/cat
key: none (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode2/homes/cat-pinv7 PATH=/var/tmp/probe-opencode2/inst/2.5.1:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode2/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode2/homes/cat-pinv7/.config XDG_DATA_HOME=/var/tmp/probe-opencode2/homes/cat-pinv7/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode2/homes/cat-pinv7/.cache XDG_STATE_HOME=/var/tmp/probe-opencode2/homes/cat-pinv7/.local/state OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_MODELS_PATH=/var/tmp/probe-opencode2/ctl/catalog-pin-v7.json DEEPSEEK_API_KEY=capture-fake ALIBABA_TOKEN_PLAN_API_KEY=capture-fake timeout 60 strace -f -qq -e trace=connect -e signal=none -o /var/tmp/probe-opencode2/rec/pin-v7-catalog.strace opencode --standalone models
elapsed_s: 1.918599259
