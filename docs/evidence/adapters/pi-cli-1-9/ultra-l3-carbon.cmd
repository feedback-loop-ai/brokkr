# turn: ultra-l3-carbon  home: /var/tmp/probe-pi/homes/ultra-l3-carbon  cwd: /var/tmp/probe-pi/work/ultra-l3-carbon  stdin: /var/tmp/probe-pi/ctl/ultra/prompt-l3.txt  timeout: 240  date: 2026-12-12T17:15:12Z
# env names: HOME PATH TMPDIR XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME XDG_STATE_HOME PI_CODING_AGENT_DIR (= the agent dir); no key variable
# PATH: /var/tmp/probe-pi/inst/node_modules/.bin:<volta node 22.23.2 bin>:/usr/bin:/bin
pi -p --mode json --no-session --agent-dir /var/tmp/probe-pi/engine/ultra-agent-l3 --no-approve --no-extensions -e builtin:mcp --no-builtin-tools --no-skills --no-prompt-templates --no-themes --offline --model google-ai-ultra/gemini-4-carbon --thinking high
