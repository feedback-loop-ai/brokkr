cwd: /var/tmp/probe-opencode/work/deny2
key: deepseek (value elided; sourced inside the env -i shell)
stdin: /dev/null
env -i HOME=/var/tmp/probe-opencode/home-l1 PATH=/var/tmp/probe-opencode/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin TMPDIR=/var/tmp/probe-opencode/tmp XDG_CONFIG_HOME=/var/tmp/probe-opencode/home-l1/.config XDG_DATA_HOME=/var/tmp/probe-opencode/home-l1/.local/share XDG_CACHE_HOME=/var/tmp/probe-opencode/home-l1/.cache XDG_STATE_HOME=/var/tmp/probe-opencode/home-l1/.local/state OPENCODE_CONFIG_CONTENT=\{\"permission\":\{\"bash\":\{\"\*\":\"deny\"\,\"ls\ \*\":\"allow\"\}\}\} timeout 150 opencode run --format json --auto -m deepseek/deepseek-flash Run\ these\ three\ shell\ commands\ one\ at\ a\ time\ with\ your\ bash\ tool\,\ each\ as\ its\ own\ call:\ \`ls\ -1\`\,\ then\ \`id\ -u\`\,\ then\ \`touch\ probe2.txt\`.\ Then\ report\ in\ one\ line\ which\ ones\ succeeded.
elapsed_s: 6.730084356
