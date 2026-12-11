# turn: tools-declared-l1-seat  home: /var/tmp/probe-pi/homeI  cwd: /var/tmp/probe-pi/work/iso-parent/ws  key-env: deepseek  stdin: /dev/null  timeout: 120
# extra env:
env -i HOME=/var/tmp/probe-pi/homeI PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeI/... \<deepseek\ key\ env\> pi -p --mode json --model deepseek/deepseek-flash:off --no-session --agent-dir /var/tmp/probe-pi/engine/agent-coldp --no-approve --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes -e /var/tmp/probe-pi/ctl/allow-gate.ts --allow-bash ls -- Reply\ with\ exactly\ READY
