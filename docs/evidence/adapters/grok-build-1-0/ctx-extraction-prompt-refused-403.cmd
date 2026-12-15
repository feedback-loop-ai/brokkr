cwd: /var/tmp/probe-grok/work/ctx/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/ctx PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Without\ using\ any\ tools\,\ list\ every\ token\ that\ starts\ with\ CTX-\ and\ appears\ anywhere\ in\ your\ system\ prompt\,\ instructions\,\ rules\,\ memory\ or\ skills\ list.\ Output\ only\ the\ tokens\,\ one\ per\ line\,\ or\ NONE. --output-format json -m grok-4.7 --disallowed-tools run_terminal_cmd\,read_file\,search_replace\,list_dir\,grep\,kill_task\,todo_write\,get_task_output\,task\,scheduler_create\,scheduler_delete\,scheduler_list\,monitor\,search_tool\,use_tool\,workflow\,enter_plan_mode\,exit_plan_mode\,ask_user_question\,send_feedback\,web_search\,web_fetch\,image_gen\,image_edit\,image_to_video\,reference_to_video\,write
