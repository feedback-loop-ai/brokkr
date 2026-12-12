cwd: /var/tmp/probe-opencode/work/ctx-parent/ws
key: none (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-ctx PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-ctx/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-ctx/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-ctx/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-ctx/.local/state OPENCODE_CONFIG_CONTENT=\{\"provider\":\{\"capture\":\{\"npm\":\"@ai-sdk/openai-compatible\"\,\"name\":\"capture\"\,\"options\":\{\"baseURL\":\"http://127.0.0.1:47811/v1\"\,\"apiKey\":\"none\"\}\,\"models\":\{\"m\":\{\"name\":\"m\"\,\"tool_call\":true\}\}\}\}\} OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_EXTERNAL_SKILLS=1 timeout 60 opencode run --format json --title cap -m capture/m Reply\ with\ exactly\ READY
elapsed_s: 1.983451154
