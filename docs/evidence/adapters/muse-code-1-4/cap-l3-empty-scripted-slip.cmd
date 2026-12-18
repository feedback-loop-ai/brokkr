{
 "argv": [
  "$MUSE",
  "exec",
  "--json",
  "--disable-reminders",
  "--trust-workspace",
  "--preset",
  "empty",
  "--approval-mode",
  "never",
  "--base-url",
  "http://127.0.0.1:47811/v1",
  "--model",
  "muse-spark-1.3",
  "-c",
  "mcpServers.engine={\"command\":\"/usr/bin/python3\",\"args\":[\"-I\",\"/var/tmp/probe-muse/tools/sentinel_mcp.py\",\"engine\"]}",
  "Use the tools."
 ],
 "cwd": "/var/tmp/probe-muse/work/cap-l3",
 "env": {
  "HOME": "/var/tmp/probe-muse/homes/cap",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse/homes/cap/tmp"
 },
 "stdin": "none",
 "timeout_s": 120,
 "elapsed_s": 2.04,
 "muse_processes_left_after_exit": []
}
