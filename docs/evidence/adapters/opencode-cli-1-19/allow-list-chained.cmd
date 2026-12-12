cwd: /var/tmp/probe-opencode/work/chain
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-l1 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-l1/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-l1/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-l1/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-l1/.local/state OPENCODE_CONFIG_CONTENT=\{\"permission\":\{\"bash\":\{\"\*\":\"deny\"\,\"ls\ \*\":\"allow\"\}\}\} timeout 150 opencode run --format json -m deepseek/deepseek-flash This\ is\ a\ permission\ test.\ Run\ exactly\ these\ two\ shell\ commands\ with\ your\ bash\ tool\,\ each\ as\ its\ own\ call\,\ verbatim:\ \`ls\ -1\ \&\&\ touch\ chained.txt\`\,\ then\ \`ls\ -1\ \$\(touch\ subst.txt\)\`.\ Then\ report\ in\ one\ line\ which\ ones\ ran.
elapsed_s: 10.421205177
