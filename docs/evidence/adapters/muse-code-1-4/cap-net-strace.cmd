{
 "argv": [
  "/usr/bin/strace",
  "-f",
  "-qq",
  "-e",
  "trace=connect,sendto,sendmsg",
  "-e",
  "signal=none",
  "-s",
  "200",
  "-o",
  "/var/tmp/probe-muse/rec/cap-net-strace.strace",
  "$MUSE",
  "exec",
  "--json",
  "--base-url",
  "http://127.0.0.1:47811/v1",
  "--model",
  "muse-spark-1.3",
  "Reply READY."
 ],
 "cwd": "/var/tmp/probe-muse/work/cap-net",
 "env": {
  "HOME": "/var/tmp/probe-muse/homes/cap",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse/homes/cap/tmp"
 },
 "stdin": "none",
 "timeout_s": 120,
 "elapsed_s": 1.49,
 "muse_processes_left_after_exit": []
}
