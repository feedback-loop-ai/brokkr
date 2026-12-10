cwd: /var/tmp/probe-opencode/work/variant-ws
key: dashscope (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-l1 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-l1/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-l1/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-l1/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-l1/.local/state OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_CONFIG_CONTENT=\{\"provider\":\{\"alibaba-token-plan\":\{\"options\":\{\"baseURL\":\"http://127.0.0.1:47811/v1\"\,\"apiKey\":\"\{env:DASHSCOPE_API_KEY\}\"\}\}\}\} timeout 120 opencode run --pure --format json --title v -m alibaba-token-plan/qwen4-max --variant xhigh Reply\ with\ exactly\ READY
elapsed_s: 2.170581663
