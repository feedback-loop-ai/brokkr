{
 "argv": [
  "$MUSE",
  "exec",
  "--json",
  "--disable-sandbox",
  "--approval-mode",
  "never",
  "--disable-reminders",
  "--contributor-mode",
  "off",
  "-c",
  "telemetry.enabled=false",
  "--no-foreign-personal-context",
  "--base-url",
  "http://127.0.0.1:47811/v1",
  "--model",
  "muse-spark-1.3",
  "--reasoning-effort",
  "low",
  "--session-id",
  "0199cccc-0000-7000-8000-000000000001",
  "-c",
  "mcpServers.engine={\"command\":\"/usr/bin/python3\",\"args\":[\"-I\",\"/var/tmp/probe-muse-l2/tools/sentinel_mcp.py\",\"engine\"]}",
  "Remember PELICAN. Reply READY."
 ],
 "cwd": "/var/tmp/probe-muse-l2/ws",
 "env": {
  "HOME": "/var/tmp/probe-muse-l2/home",
  "PATH": "/usr/bin:/bin",
  "TMPDIR": "/var/tmp/probe-muse-l2/home/tmp",
  "META_API_KEY": "<redacted-dummy>"
 },
 "stdin": "none",
 "timeout_s": 60,
 "muse_processes_left_after_exit": []
}
