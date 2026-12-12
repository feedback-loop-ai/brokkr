cwd: /var/tmp/probe-opencode/work/cap-perm-star-deny-bash-allow
key: none (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-cap PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-cap/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-cap/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-cap/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-cap/.local/state OPENCODE_CONFIG_CONTENT=\{\"provider\":\{\"capture\":\{\"npm\":\"@ai-sdk/openai-compatible\"\,\"name\":\"capture\"\,\"options\":\{\"baseURL\":\"http://127.0.0.1:47811/v1\"\,\"apiKey\":\"none\"\}\,\"models\":\{\"m\":\{\"name\":\"m\"\,\"tool_call\":true\}\}\}\}\,\"permission\":\{\"\*\":\"deny\"\,\"bash\":\"allow\"\}\} timeout 60 opencode run --format json --title cap -m capture/m Reply\ with\ exactly\ READY
elapsed_s: 2.049630099
