cwd: /var/tmp/probe-opencode/work/named1
key: dashscope (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-l1 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-l1/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-l1/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-l1/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-l1/.local/state OPENCODE_CONFIG_CONTENT=\{\"provider\":\{\"alibaba-token-plan\":\{\"options\":\{\"baseURL\":\"\{env:DASHSCOPE_BASE_URL\}\"\,\"apiKey\":\"\{env:DASHSCOPE_API_KEY\}\"\}\}\}\} timeout 150 opencode run --format json -m alibaba-token-plan/qwen4-max --variant high Reply\ with\ exactly\ READY
elapsed_s: 5.549635710
