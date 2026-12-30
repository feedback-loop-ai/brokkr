#!/usr/bin/env python3
"""Run the live lane from the repository root, offline after cargo fetch --locked.

Put PostgreSQL's bin directory (pg_config --bindir) on PATH and run as a
non-root user with three free loopback ports starting at the configured port.

    BROKKR_TEST_PG_URL=postgres://postgres@127.0.0.1:55432/postgres python3 scripts/live-postgres.py

Only fresh, private data directories are used. The tests terminate sessions
and create roles, so never accept an existing server or an inherited peer.
"""

from contextlib import contextmanager
from enum import Enum
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

PRIMARY = "BROKKR_TEST_PG_URL"
PEER = "BROKKR_TEST_PG_URL_2"
CANCELLED = None


class Mode(Enum):
    SINGLE = "single"
    INDEPENDENT = "independent"
    CLONE = "clone"


def load_cases(path):
    # Literal guarded commands let layering::test_targets check the filters.
    cases = {mode: [] for mode in Mode}
    for number, line in enumerate(path.read_text().splitlines(), start=1):
        fields = line.split()
        if len(fields) < 2:
            sys.exit(f"{path.name}:{number}: expected a mode and command")
        try:
            mode = Mode(fields[0])
        except ValueError:
            sys.exit(f"{path.name}:{number}: unknown live mode {fields[0]!r}")
        cases[mode].append(fields[1:])
    return cases


def cancel(signum, _frame):
    # Defer unwinding until the child is in its cleanup scope. A second
    # signal during shutdown must not interrupt reaping either server.
    global CANCELLED
    CANCELLED = signum


def check_cancelled():
    if CANCELLED:
        sys.exit(128 + CANCELLED)


def configured_port():
    prefix = "postgres://postgres@127.0.0.1:"
    match = re.fullmatch(re.escape(prefix) + r"([0-9]{1,5})/postgres",
                         os.environ.get(PRIMARY, ""))
    if not match or not 1024 <= int(match[1]) <= 65533:
        sys.exit(f"set {PRIMARY} to {prefix}PORT/postgres (1024..65533)")
    return int(match[1])


def initialize(directory, pwfile):
    check_cancelled()
    subprocess.run(["initdb", "-D", directory, "-U", "postgres", "--no-locale", "-E", "UTF8",
                    "--auth=scram-sha-256", "--pwfile", pwfile], check=True)


def probe(server, directory, port, password):
    # Verify a real query reached this data directory, even on a port collision.
    deadline = time.monotonic() + 15
    while server.poll() is None:
        check_cancelled()
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        try:
            result = subprocess.run(
                ["psql", "-XAtw", "-h", "127.0.0.1", "-p", str(port), "-U", "postgres",
                 "-d", "postgres", "-c",
                 "SELECT current_setting('data_directory'), system_identifier FROM pg_control_system()"],
                env=dict(PATH=os.environ["PATH"], PGPASSWORD=password, PGCONNECT_TIMEOUT="2"),
                capture_output=True, text=True, timeout=min(4, remaining))
        except subprocess.TimeoutExpired:
            continue
        if result.returncode == 0:
            data, identifier = result.stdout.strip().rsplit("|", 1)
            if Path(data).resolve() != directory:
                sys.exit(f"unexpected PostgreSQL data directory on port {port}")
            return int(identifier)
        time.sleep(0.1)
    sys.exit(f"PostgreSQL connectivity check failed on port {port}")


@contextmanager
def cluster(directory, port, password):
    check_cancelled()
    server = subprocess.Popen(
        ["postgres", "-D", directory, "-h", "127.0.0.1", "-p", str(port),
         "-c", "unix_socket_directories="], start_new_session=True)
    try:
        identifier = probe(server, directory, port, password)
        print(f"{directory.name} ready on {port}, system identifier {identifier}", flush=True)
        yield f"postgres://postgres:{password}@127.0.0.1:{port}/postgres", identifier
    finally:
        # Fast shutdown, then immediate. Bound cleanup even if a backend
        # hangs during cancellation and the CI runner is about to exit.
        for sig in (signal.SIGINT, signal.SIGQUIT):
            server.send_signal(sig)
            try:
                server.wait(timeout=1.5)
                break
            except subprocess.TimeoutExpired:
                continue
        else:
            os.killpg(server.pid, signal.SIGKILL)
            server.wait()
            sys.exit(f"forced shutdown of {directory.name} on {port}")
        print(f"{directory.name} stopped on {port}", flush=True)


def run_case(command, env):
    check_cancelled()
    name = command[-1]
    # Without configuration pg_live can return early and the matrix runs
    # only its fixture. Require schema evidence from each expected server.
    expected_ports = set()
    if name.startswith("pg_live::") or name in (
        "verbs::delivery::tests::matrix::pg",
        "verbs::delivery::tests::matrix::http_pg",
    ):
        expected_ports.add(urlsplit(env[PRIMARY]).port)
        if PEER in env:
            expected_ports.add(urlsplit(env[PEER]).port)
        command = [*command[:-1], "--show-output", name]
    print(f"Running {name}", flush=True)
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, text=True,
                          start_new_session=True) as child:
        while True:
            try:
                output, _ = child.communicate(timeout=0.25)
                break
            except subprocess.TimeoutExpired:
                if CANCELLED:
                    # The group contains the guard, Cargo and libtest. Do
                    # not let a stuck test delay the servers' finally blocks.
                    os.killpg(child.pid, signal.SIGKILL)
                    check_cancelled()
        print(output, end="", flush=True)
        if child.returncode:
            sys.exit(child.returncode)
        # The shared guard rejects zero executions. Also insist the one
        # passing case was the named one, including the nested CLI filter.
        passed = re.findall(r"^test (\S+) \.\.\. ok$", output, re.MULTILINE)
        if passed != [name]:
            sys.exit(f"expected only {name} to pass, saw {passed}")
        if expected_ports:
            ports = re.findall(r"^created live schema on port ([0-9]+)$", output, re.MULTILINE)
            observed = set(map(int, ports))
            if observed != expected_ports:
                sys.exit(f"{name}: expected schemas on {sorted(expected_ports)}, saw {sorted(observed)}")


def run_group(mode, cases, scratch, primary, peer=None):
    # SIGKILL bypasses the guard's EXIT trap. Keep its output file inside
    # the lane's temporary directory so the parent still removes it.
    env = dict(os.environ, TMPDIR=scratch)
    env[PRIMARY] = primary
    env.pop(PEER, None)
    group = mode.value
    if mode is not Mode.SINGLE:
        if not peer:
            sys.exit(f"missing {PEER} for {group}")
        env[PEER] = peer
    executed = set()
    for command in cases[mode]:
        run_case(command, env)
        executed.add(command[-1])
    expected = 17 if mode is Mode.SINGLE else 1
    print(f"{group}: {len(executed)}/{expected} distinct live cases passed", flush=True)
    if len(executed) != expected:
        sys.exit(f"missing or extra live cases for {group}")


def main():
    port = configured_port()
    cases = load_cases(Path(__file__).with_suffix(".txt"))
    for program in ("postgres", "initdb", "psql"):
        if not shutil.which(program):
            sys.exit(f"missing {program} on PATH (add PostgreSQL's bin directory)")
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, cancel)
    password = secrets.token_hex(16)
    with tempfile.TemporaryDirectory(prefix="brokkr-pg-") as scratch:
        root = Path(scratch).resolve()
        primary = root / "primary"
        pwfile = root / "password"
        pwfile.write_text(password + "\n")
        initialize(primary, pwfile)
        initialize(root / Mode.INDEPENDENT.value, pwfile)
        # A cold physical copy retains the system identifier of its original.
        shutil.copytree(primary, root / Mode.CLONE.value)
        with cluster(primary, port, password) as (url, original):
            run_group(Mode.SINGLE, cases, scratch, url)
            for offset, mode in enumerate((Mode.INDEPENDENT, Mode.CLONE), start=1):
                with cluster(root / mode.value, port + offset, password) as (peer, identifier):
                    if (identifier == original) != (mode is Mode.CLONE):
                        sys.exit(f"wrong PostgreSQL system identifier for {mode.value}")
                    run_group(mode, cases, scratch, url, peer)
    check_cancelled()


if __name__ == "__main__":
    main()
