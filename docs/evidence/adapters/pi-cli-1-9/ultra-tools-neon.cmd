# turn: ultra-tools-neon  home: /var/tmp/probe-pi/homes/ultra-tools-neon  cwd: /var/tmp/probe-pi/work/ultra-tools-neon  stdin: /var/tmp/probe-pi/ctl/ultra/prompt-tools.txt  timeout: 240  date: 2026-12-12T17:14:48Z
# env names: HOME PATH TMPDIR XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME XDG_STATE_HOME PI_CODING_AGENT_DIR (= the agent dir); no key variable
# PATH: /var/tmp/probe-pi/inst/node_modules/.bin:<volta node 22.23.2 bin>:/usr/bin:/bin
pi -p --mode json --no-session --agent-dir /var/tmp/probe-pi/engine/ultra-agent-copy --no-approve --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes --offline --model google-ai-ultra/gemini-4-neon --thinking high --tools read\,bash\,edit\,write -e /var/tmp/probe-pi/engine/ultra-agent-copy/allow-gate.js --allow-bash ls
