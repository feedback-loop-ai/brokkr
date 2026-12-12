cwd: /var/tmp/probe-opencode2/work/svc2
key: none (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode2/homes/svc2 PATH=/var/tmp/probe-opencode2/inst/2.5.1:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode2/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode2/homes/svc2/.config XDG_DATA_HOME=/var/tmp/probe-opencode2/homes/svc2/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode2/homes/svc2/.cache XDG_STATE_HOME=/var/tmp/probe-opencode2/homes/svc2/.local/state DEEPSEEK_API_KEY=capture-fake OPENCODE_CONFIG_CONTENT=\{\"provider\":\{\"deepseek\":\{\"options\":\{\"baseURL\":\"http://127.0.0.1:47070/v1\"\}\}\}\} timeout 60 opencode run --standalone --format json --title svc -m deepseek/deepseek-flash Reply\ with\ exactly\ READY
elapsed_s: 1.029177756
