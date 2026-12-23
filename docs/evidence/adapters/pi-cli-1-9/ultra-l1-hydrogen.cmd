# turn: ultra-l1-hydrogen  home: /var/tmp/probe-pi/homes/ultra-l1-hydrogen  cwd: /var/tmp/probe-pi/work/ultra-l1-hydrogen  stdin: /var/tmp/probe-pi/ctl/prompt-ready.txt  timeout: 180  date: 2026-12-12T17:13:20Z
# env names: HOME PATH TMPDIR XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME XDG_STATE_HOME PI_CODING_AGENT_DIR (= the agent dir); no key variable
# PATH: /var/tmp/probe-pi/inst/node_modules/.bin:<volta node 22.23.2 bin>:/usr/bin:/bin
pi -p --mode json --no-session --agent-dir /var/tmp/probe-pi/engine/ultra-agent-copy --no-approve --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes --offline --model google-ai-ultra/gemini-4-hydrogen --thinking high --tools read\,bash\,edit\,write -e /var/tmp/probe-pi/engine/ultra-agent-copy/allow-gate.js --allow-bash ''
