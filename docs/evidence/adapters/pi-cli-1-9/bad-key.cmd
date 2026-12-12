# turn: bad-key  home: /var/tmp/probe-pi/homeA  cwd: /var/tmp/probe-pi/work/bad-key  key-env: none  stdin: /dev/null  timeout: 90
# extra env: DEEPSEEK_API_KEY=not-a-real-key
env -i HOME=/var/tmp/probe-pi/homeA PATH=... TMPDIR=/var/tmp/probe-pi/tmp XDG_\*=/var/tmp/probe-pi/homeA/... \<none\ key\ env\> DEEPSEEK_API_KEY=not-a-real-key pi -p --mode json --no-session --no-tools --model deepseek/deepseek-flash -- Reply\ with\ exactly\ READY
