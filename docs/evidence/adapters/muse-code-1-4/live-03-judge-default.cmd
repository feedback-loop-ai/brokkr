{
 "argv": [
  "$MUSE",
  "exec",
  "--json",
  "--disable-sandbox",
  "--disable-reminders",
  "--model",
  "muse-spark-1.3",
  "--reasoning-effort",
  "low",
  "Run the shell command 'touch judged.txt && ls -1' and reply with its output."
 ],
 "cwd": "/var/tmp/probe-muse/work/live-judge",
 "env": {
  "HOME": "/var/tmp/probe-muse/homes/live",
  "MUSE_TRANSPORT_TRACE": "1",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse/homes/live/tmp"
 },
 "stdin": "none",
 "timeout_s": 300,
 "elapsed_s": 9.0,
 "muse_processes_left_after_exit": []
}
