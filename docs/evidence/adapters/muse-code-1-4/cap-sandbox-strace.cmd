{
 "argv": [
  "/usr/bin/strace",
  "-f",
  "-qq",
  "-e",
  "trace=execve,unshare,clone3",
  "-e",
  "signal=none",
  "-s",
  "300",
  "-o",
  "/var/tmp/probe-muse/rec/cap-sandbox-strace.strace",
  "$MUSE",
  "exec",
  "--json",
  "--disable-reminders",
  "--base-url",
  "http://127.0.0.1:47811/v1",
  "--model",
  "muse-spark-1.3",
  "Run ls."
 ],
 "cwd": "/var/tmp/probe-muse/work/cap-sbx",
 "env": {
  "HOME": "/var/tmp/probe-muse/homes/cap",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse/homes/cap/tmp"
 },
 "stdin": "none",
 "timeout_s": 120,
 "elapsed_s": 2.27,
 "muse_processes_left_after_exit": []
}
