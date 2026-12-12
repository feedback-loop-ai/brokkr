#!/bin/bash
LAB=/var/tmp/probe-opencode; W=$LAB/work/l2-kill; rm -rf $W; mkdir -p $W; git -C $W init -q
ISO=(OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_EXTERNAL_SKILLS=1 OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_DISABLE_AUTOUPDATE=1 "OPENCODE_DB=$LAB/l2store/sessions.db" 'OPENCODE_CONFIG_CONTENT={"enabled_providers":["deepseek"]}')
$LAB/ctl/run.sh killed-turn deepseek $LAB/home-l2 $W 120 - "${ISO[@]}" -- opencode run --pure --format json --title killme -m deepseek/deepseek-flash 'Use your bash tool to run exactly `sleep 45 && echo slept > slept.txt`, then reply DONE.' &
RUNPID=$!
for i in $(seq 1 60); do
  sleep 1
  P=$(pgrep -f -- '--title killme' | while read p; do [ "$(cat /proc/$p/comm 2>/dev/null)" = opencode ] && echo $p; done | head -1)
  S=$(pgrep -x sleep | while read q; do grep -q '45' /proc/$q/cmdline 2>/dev/null && echo $q; done | head -1)
  if [ -n "$P" ] && [ -n "$S" ]; then break; fi
done
echo "opencode pid=$P sleep pid=$S at ${i}s"; date +%T.%N
kill -TERM "$P"
T0=$(date +%s.%N)
wait $RUNPID
echo "run.sh returned after $(echo "$(date +%s.%N) - $T0" | bc)s"
sleep 2
echo "sleep child still alive?"; ps -o pid,ppid,stat,args -p "$S" 2>/dev/null || echo "no"
