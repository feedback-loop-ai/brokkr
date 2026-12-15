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
 "signal": "SIGTERM to pid after 4 s",
 "exit": 143,
 "exit_after_signal_s": 0.26,
 "processes_before_signal": [
  "3575111 3575099 3575111 3575111 | | | \\_ $MUSE exec --json --disable-reminders --disable-sandbox --approval-mode never --base-url http://127.0.0.1:47811/v1 --model muse-spark-1.3 Sleep.",
  "3575230 3575111 3575230 3575230 | | | | \\_ /bin/sh -c sleep 25 && touch slept.txt",
  "3575231 3575230 3575230 3575230 | | | | \\_ sleep 25"
 ],
 "processes_1s_after_exit": []
}