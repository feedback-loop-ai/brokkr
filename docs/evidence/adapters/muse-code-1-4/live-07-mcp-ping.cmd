{
 "argv": [
  "$MUSE",
  "exec",
  "--json",
  "--disable-reminders",
  "--trust-workspace",
  "--approval-mode",
  "never",
  "--model",
  "muse-spark-1.3",
  "--reasoning-effort",
  "low",
  "-c",
  "mcpServers.engine={\"command\":\"/usr/bin/python3\",\"args\":[\"-I\",\"/var/tmp/probe-muse/tools/sentinel_mcp.py\",\"engine\"]}",
  "Call the sentinel_ping tool once and reply with exactly what it returned."
 ],
 "cwd": "/var/tmp/probe-muse/work/live-mcp",
 "env": {
  "HOME": "/var/tmp/probe-muse/homes/live",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse/homes/live/tmp"
 },
 "stdin": "none",
 "timeout_s": 300,
 "elapsed_s": 6.94,
 "muse_processes_left_after_exit": []
}
