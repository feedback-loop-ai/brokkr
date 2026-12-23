{
 "argv": [
  "/usr/bin/strace",
  "-f",
  "-qq",
  "-e",
  "trace=connect",
  "-e",
  "signal=none",
  "-o",
  "/var/tmp/probe-muse/rec/cap-telemetry-off-strace-2.strace",
  "$MUSE",
  "exec",
  "--json",
  "-c",
  "telemetry.enabled=false",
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
 "elapsed_s": 1.44,
 "muse_processes_left_after_exit": []
}
