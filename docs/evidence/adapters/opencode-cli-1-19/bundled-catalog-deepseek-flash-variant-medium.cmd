cwd: /var/tmp/probe-opencode/work/bundled
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-bundled PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-bundled/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-bundled/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-bundled/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-bundled/.local/state OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_CONFIG_CONTENT=\{\"provider\":\{\"deepseek\":\{\"options\":\{\"baseURL\":\"http://127.0.0.1:47811/v1\"\}\}\}\} timeout 120 opencode run --pure --format json --title v -m deepseek/deepseek-flash --variant medium Reply\ with\ exactly\ READY
elapsed_s: 2.409495414
