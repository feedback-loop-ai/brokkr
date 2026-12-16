{
 "argv": [
  "$MUSE",
  "exec",
  "--json",
  "--disable-reminders",
  "--base-url",
  "http://127.0.0.1:47811/v1",
  "--model",
  "muse-spark-1.3",
  "Reply READY."
 ],
 "cwd": "/var/tmp/probe-muse/work/cap-err",
 "env": {
  "HOME": "/var/tmp/probe-muse/homes/cap",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse/homes/cap/tmp"
 },
 "stdin": "none",
 "timeout_s": 200,
 "elapsed_s": 200.21,
 "muse_processes_left_after_exit": [],
 "note": "corrected: the recorder matched a wait loop of the lab shell (its command line named the muse binary), not a muse process"
}
