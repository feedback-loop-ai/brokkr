#!/usr/bin/env python3
"""Exercise the job's runner with real PostgreSQL and a controlled Cargo exit."""

import importlib.util
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True

RUNNER = Path(__file__).resolve().parents[1] / "live-postgres.py"
URL = "BROKKR_TEST_PG_URL"
spec = importlib.util.spec_from_file_location("live_postgres", RUNNER)
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)


class LivePostgres(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.env = dict(os.environ, TMPDIR=scratch.name, LANE_ROOT=scratch.name,
                        PATH=scratch.name + os.pathsep + os.environ["PATH"])
        self.env.pop(URL, None)

    def invoke(self):
        command = ["sh", "-c", 'export LANE_PID=$$; exec "$@"', "lane", sys.executable, RUNNER]
        with subprocess.Popen(command, env=self.env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as runner:
            try:
                stdout, stderr = runner.communicate(timeout=60)
            except subprocess.TimeoutExpired:
                # The postmasters have separate sessions. Let the lane reap
                # both before escalating, and still report the fixture timeout.
                runner.terminate()
                try:
                    runner.communicate(timeout=12)
                except subprocess.TimeoutExpired:
                    runner.kill()
                raise
            return subprocess.CompletedProcess(command, runner.returncode, stdout, stderr)

    def test_timeout_allows_lane_cleanup_before_kill(self):
        timeout = subprocess.TimeoutExpired("lane", 60)
        for cleanup in (("", ""), timeout):
            with self.subTest(cleanup=cleanup), mock.patch.object(subprocess, "Popen") as spawn:
                runner = spawn.return_value.__enter__.return_value
                runner.communicate.side_effect = [timeout, cleanup]
                with self.assertRaises(subprocess.TimeoutExpired):
                    self.invoke()
                calls = [mock.call.communicate(timeout=60), mock.call.terminate(),
                         mock.call.communicate(timeout=12)]
                if cleanup is timeout:
                    calls.append(mock.call.kill())
                self.assertEqual(runner.method_calls, calls)

    def assert_url_refused(self):
        result = self.invoke()
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stderr,
                         f"set {URL} to postgres://postgres@127.0.0.1:PORT/postgres (1024..65533)\n")
        self.assertEqual(result.stdout, "")

    def test_missing_url_fails_before_provisioning(self):
        self.assert_url_refused()

    def test_loopback_dots_are_literal(self):
        self.env[URL] = "postgres://postgres@127x0.0.1:55432/postgres"
        self.assert_url_refused()

    def test_invalid_case_lines_are_refused(self):
        path = self.root / "live-postgres.txt"
        valid = RUNNER.with_suffix(".txt").read_text()
        number = len(valid.splitlines()) + 1
        for line, reason in (("other command", "unknown live mode 'other'"),
                             ("", "expected a mode and command"),
                             ("single", "expected a mode and command")):
            with self.subTest(line=line):
                path.write_text(valid + line + "\n")
                with self.assertRaises(SystemExit) as refused:
                    lane.load_cases(path)
                self.assertEqual(refused.exception.code, f"{path.name}:{number}: {reason}")

    def test_probe_retries_timeout_until_deadline(self):
        server = mock.Mock()
        server.poll.return_value = None
        timeout = subprocess.TimeoutExpired("psql", 4)
        ready = subprocess.CompletedProcess("psql", 0, f"{self.root}|123")
        with mock.patch.object(subprocess, "run", side_effect=[timeout, ready]):
            self.assertEqual(lane.probe(server, self.root.resolve(), 55432, "pw"), 123)
        with mock.patch.object(lane.time, "monotonic", side_effect=[0, 0, 14, 15]), \
                mock.patch.object(subprocess, "run", side_effect=timeout) as run:
            with self.assertRaises(SystemExit) as refused:
                lane.probe(server, self.root, 55432, "pw")
            self.assertEqual(refused.exception.code, "PostgreSQL connectivity check failed on port 55432")
            self.assertEqual([call.kwargs["timeout"] for call in run.call_args_list], [4, 1])

    def test_forced_shutdown_kills_server_group(self):
        timeout = subprocess.TimeoutExpired("postgres", 1.5)
        with mock.patch.object(subprocess, "Popen") as spawn, \
                mock.patch.object(lane, "probe", return_value=123), \
                mock.patch.object(os, "killpg") as kill:
            server = spawn.return_value
            server.wait.side_effect = [timeout, timeout, -signal.SIGKILL]
            with self.assertRaises(SystemExit) as refused:
                with lane.cluster(self.root / "primary", 55432, "pw"):
                    pass
            self.assertEqual(refused.exception.code, "forced shutdown of primary on 55432")
            self.assertTrue(spawn.call_args.kwargs["start_new_session"])
            kill.assert_called_once_with(server.pid, signal.SIGKILL)
            server.wait.assert_called_with()

    def write_cargo(self, action):
        # Record both live postmasters during each takeover phase.
        cargo = self.root / "cargo"
        cargo.write_text("""#!/bin/sh
set -eu
for name do :; done
if [ -n "${BROKKR_TEST_PG_URL_2:-}" ]; then
    for pidfile in "$LANE_ROOT"/brokkr-pg-*/*/postmaster.pid; do
        head -n 1 "$pidfile" >> "$LANE_ROOT/pids"
    done
    """ + action + """
fi
for url in "${BROKKR_TEST_PG_URL:-}" "${BROKKR_TEST_PG_URL_2:-}"; do
    if [ -n "$url" ]; then
        port=${url%/postgres}
        echo "created live schema on port ${port##*:}"
    fi
done
echo "test $name ... ok"
echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
""")
        cargo.chmod(0o755)
        self.env[URL] = "postgres://postgres@127.0.0.1:55432/postgres"

    def test_single_cluster_runs_all_matrix_columns(self):
        cases = lane.load_cases(RUNNER.with_suffix(".txt"))
        prefix = "verbs::delivery::tests::matrix::"
        columns = ("sqlite", "fs", "pg", "http_sqlite", "http_fs", "http_pg")
        commands = [cmd for cmd in cases[lane.Mode.SINGLE] if cmd[-1].startswith(prefix)]
        self.assertCountEqual([cmd[-1] for cmd in commands], [prefix + col for col in columns])
        for cmd in commands:
            self.assertEqual(cmd[cmd.index("-p"):], [
                "-p", "brokkr-cli", "--lib", "--", "--exact", cmd[-1],
            ])

    def test_matrix_requires_live_schema_beyond_the_fixture(self):
        self.write_cargo(":")
        self.env.pop(lane.PEER, None)
        cases = lane.load_cases(RUNNER.with_suffix(".txt"))
        for column in ("pg", "http_pg"):
            name = f"verbs::delivery::tests::matrix::{column}"
            command = next(cmd for cmd in cases[lane.Mode.SINGLE] if cmd[-1] == name)
            with self.subTest(column=column):
                self.assert_schema_refused(command, self.env, URL, "expected schemas on [55432], saw []")

    def assert_schema_refused(self, command, env, stripped, expected):
        with self.assertRaises(SystemExit) as refused:
            lane.run_case(["env", "-u", stripped, *command], env)
        self.assertEqual(refused.exception.code, f"{command[-1]}: {expected}")

    def test_missing_schema_evidence_is_refused(self):
        self.write_cargo(":")
        cases = lane.load_cases(RUNNER.with_suffix(".txt"))
        for mode in lane.Mode:
            with self.subTest(mode=mode):
                env = self.env.copy()
                if mode is lane.Mode.SINGLE:
                    env.pop(lane.PEER, None)
                    stripped = URL
                    expected = "expected schemas on [55432], saw []"
                else:
                    env[lane.PEER] = "postgres://postgres@127.0.0.1:55433/postgres"
                    stripped = lane.PEER
                    expected = "expected schemas on [55432, 55433], saw [55432]"
                self.assert_schema_refused(cases[mode][0], env, stripped, expected)

    def with_cargo(self, action, server_count=2):
        self.write_cargo(action)
        result = self.invoke()
        pids = self.root / "pids"
        self.assertTrue(pids.exists(), result.stdout + result.stderr)
        servers = set(pids.read_text().splitlines())
        self.assertEqual(len(servers), server_count)
        for pid in servers:
            with self.assertRaises(ProcessLookupError):
                os.kill(int(pid), 0)
        self.assertEqual(list(self.root.glob("brokkr-*")), [])
        return result

    def test_each_takeover_gets_its_own_peer(self):
        self.env["BROKKR_TEST_PG_URL_2"] = "unused"
        result = self.with_cargo("""case "$name:$BROKKR_TEST_PG_URL_2" in
        *multi_address*:55433/postgres|*cloned_cluster*:55434/postgres) ;;
        *) exit 1 ;;
    esac""", server_count=3)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        for group, count in (("single", 17), ("independent", 1), ("clone", 1)):
            self.assertIn(f"{group}: {count}/{count} distinct live cases passed", result.stdout)

    def test_different_passing_case_is_refused(self):
        result = self.with_cargo("name=unrelated")
        self.assertEqual(result.returncode, 1)
        self.assertIn("saw ['unrelated']", result.stderr)

    def test_failure_reaps_both_servers(self):
        result = self.with_cargo("echo 'test result: FAILED. 0 passed; 1 failed;' && exit 42")
        self.assertEqual(result.returncode, 42)

    def test_cancellation_reaps_both_servers(self):
        result = self.with_cargo('kill -TERM "$LANE_PID"\n    exec sleep 15')
        self.assertEqual(result.returncode, 143)


if __name__ == "__main__":
    unittest.main()
