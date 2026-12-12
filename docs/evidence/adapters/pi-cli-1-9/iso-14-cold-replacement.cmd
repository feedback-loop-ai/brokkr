# turn: iso-14-cold-replacement  home: /var/tmp/probe-pi/homeI  cwd: /var/tmp/probe-pi/work/iso-parent/ws  key-env: deepseek  stdin: /dev/null  timeout: 150
# extra env:
env -i HOME=/var/tmp/probe-pi/homeI PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeI/... \<deepseek\ key\ env\> pi -p --mode json --model deepseek/deepseek-flash:off --no-session --agent-dir /var/tmp/probe-pi/engine/agent-cold --no-approve --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes -- Reply\ with\ exactly\ READY
