{
 "argv": [
  "$MUSE",
  "exec",
  "--json",
  "--disable-reminders",
  "--disable-sandbox",
  "--approval-mode",
  "never",
  "--base-url",
  "http://127.0.0.1:47811/v1",
  "--model",
  "muse-spark-1.3",
  "Sleep."
 ],
 "cwd": "/var/tmp/probe-muse/work/cap-kill",
 "env": {
  "PATH": "/usr/bin:/bin",
  "HOME": "/var/tmp/probe-muse/homes/cap",
  "TMPDIR": "/var/tmp/probe-muse/homes/cap/tmp"
 },
 "signal": "SIGTERM to pgrp after 4 s",
 "exit": 143,
 "exit_after_signal_s": 0.26,
 "processes_before_signal": [
  "3576740 3576738 3576740 3576740 | | \\_ $MUSE exec --json --disable-reminders --disable-sandbox --approval-mode never --base-url http://127.0.0.1:47811/v1 --model muse-spark-1.3 Sleep.",
  "3576807 3576740 3576807 3576807 | | | \\_ /bin/sh -c sleep 25 && touch slept.txt",
  "3576808 3576807 3576807 3576807 | | | \\_ sleep 25"
 ],
 "processes_1s_after_exit": []
}