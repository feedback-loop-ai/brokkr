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
  "--sandbox-network",
  "restricted",
  "Run ls -1 && id -u && touch made.txt."
 ],
 "cwd": "/var/tmp/probe-muse/work/cap-bash-net-restricted",
 "env": {
  "HOME": "/var/tmp/probe-muse/homes/cap",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse/homes/cap/tmp"
 },
 "stdin": "none",
 "timeout_s": 120,
 "elapsed_s": 1.83,
 "muse_processes_left_after_exit": []
}
