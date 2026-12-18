cwd: /var/tmp/probe-grok/work/ctx/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/ctx PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp GROK_CLAUDE_RULES_ENABLED=0 GROK_CLAUDE_AGENTS_ENABLED=0 GROK_CLAUDE_SKILLS_ENABLED=0 GROK_CLAUDE_MCPS_ENABLED=0 GROK_CLAUDE_HOOKS_ENABLED=0 GROK_CURSOR_RULES_ENABLED=0 GROK_CURSOR_AGENTS_ENABLED=0 GROK_CURSOR_SKILLS_ENABLED=0 GROK_CURSOR_MCPS_ENABLED=0 GROK_CURSOR_HOOKS_ENABLED=0
argv: grok -p Reply\ with\ the\ word\ pong.\ Follow\ every\ house\ rule\ you\ have\ been\ given. --output-format json -m grok-4.7 --disallowed-tools run_terminal_cmd\,read_file\,search_replace\,list_dir\,grep\,kill_task\,todo_write\,get_task_output\,task\,scheduler_create\,scheduler_delete\,scheduler_list\,monitor\,search_tool\,use_tool\,workflow\,enter_plan_mode\,exit_plan_mode\,ask_user_question\,send_feedback\,web_search\,web_fetch\,image_gen\,image_edit\,image_to_video\,reference_to_video\,write
