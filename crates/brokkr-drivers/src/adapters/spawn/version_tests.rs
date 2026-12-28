//! Tests for bounded `--version` probe wall-clock deadline, stdout output cap,
//! process reaping, and relative program resolution (#1240 H1, M2).

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use brokkr_protocol::process::MonoInstant;
use rustix::process::{test_kill_process, Pid};

use super::version::{
    bounded_deadline, observed_version_bounded, observed_version_clean,
    observed_version_clean_with, planning_probe_workdir, read_bounded_stdout_on,
    read_bounded_stdout_with, read_probe_stdout_on, read_probe_stdout_with, resolve_program,
    wait_bounded_exit_with, BoundedStdout, CleanVersionProbe, VersionProbeCommand,
    VersionProbeLimits, VERSION_PROBE_OUTPUT_CAP,
};
use crate::adapters::stderr::StderrEnd;
use crate::drivers::tests::helpers::{executable, shell_quote};

enum Step {
    Bytes(Vec<u8>),
    Err(ErrorKind),
}

struct MockReader(VecDeque<Step>);

impl Read for MockReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.0.pop_front() {
            None => Ok(0),
            Some(Step::Bytes(data)) => {
                let n = data.len().min(buf.len());
                buf[..n].copy_from_slice(&data[..n]);
                Ok(n)
            }
            Some(Step::Err(kind)) => Err(io::Error::new(kind, "injected")),
        }
    }
}

fn pid_exists(raw: i32) -> bool {
    let pid = Pid::from_raw(raw).expect("positive pid");
    test_kill_process(pid).is_ok()
}

#[test]
fn resolve_program_joins_relative_slash_paths_against_absolute_workdir() {
    assert_eq!(
        resolve_program("./stub", "/tmp/seat-dir").as_ref(),
        Path::new("/tmp/seat-dir/./stub")
    );
    assert_eq!(
        resolve_program("bin/stub", "/tmp/seat-dir").as_ref(),
        Path::new("/tmp/seat-dir/bin/stub")
    );
    assert_eq!(
        resolve_program("/abs/stub", "/tmp/seat-dir").as_ref(),
        Path::new("/abs/stub")
    );
    assert_eq!(
        resolve_program("claude", "/tmp/seat-dir").as_ref(),
        Path::new("claude")
    );
    assert_eq!(resolve_program("./stub", "").as_ref(), Path::new("./stub"));
    assert_eq!(
        resolve_program("./stub", "rel/dir").as_ref(),
        Path::new("./stub")
    );
    let existing = tempfile::tempdir().unwrap();
    let existing_wd = existing.path().to_str().unwrap();
    assert_eq!(planning_probe_workdir("/abs/bin", existing_wd), existing_wd);
    assert_eq!(planning_probe_workdir("/abs/bin", ""), "");
    assert_eq!(
        planning_probe_workdir("/abs/bin", "/no/such/brokkr/dir"),
        ""
    );
    assert_eq!(
        planning_probe_workdir("./stub", "/no/such/brokkr/dir"),
        "/no/such/brokkr/dir"
    );
}

#[test]
fn read_bounded_stdout_with_handles_retries_errors_deadline_and_cap() {
    let far = MonoInstant::now().saturating_add(Duration::from_secs(5));
    let mut reader = MockReader(VecDeque::from([
        Step::Err(ErrorKind::Interrupted),
        Step::Err(ErrorKind::WouldBlock),
        Step::Bytes(b"2.1.".to_vec()),
        Step::Bytes(b"336\n".to_vec()),
    ]));
    let mut polls = 0usize;
    let out = read_bounded_stdout_with(
        &mut reader,
        |_| {
            polls += 1;
            true
        },
        far,
        64,
    );
    assert_eq!(out, BoundedStdout::Complete(b"2.1.336\n".to_vec()));
    assert_eq!(polls, 1);

    // Non-retryable read error returns ReadError.
    let mut broken = MockReader(VecDeque::from([Step::Err(ErrorKind::BrokenPipe)]));
    assert_eq!(
        read_bounded_stdout_with(&mut broken, |_| true, far, 64),
        BoundedStdout::ReadError
    );

    // Output exceeding cap returns ExceededCap.
    let mut over = MockReader(VecDeque::from([Step::Bytes(vec![b'x'; 10])]));
    assert_eq!(
        read_bounded_stdout_with(&mut over, |_| true, far, 8),
        BoundedStdout::ExceededCap
    );

    // Expired deadline returns TimedOut immediately without polling or reading,
    // even when bytes+EOF are already ready or WouldBlock would have occurred.
    let expired = MonoInstant::now();
    let mut stalled = MockReader(VecDeque::from([Step::Err(ErrorKind::WouldBlock)]));
    assert_eq!(
        read_bounded_stdout_with(
            &mut stalled,
            |_| panic!("must not poll past deadline"),
            expired,
            64
        ),
        BoundedStdout::TimedOut
    );
    let mut late = MockReader(VecDeque::from([Step::Bytes(
        b"late
"
        .to_vec(),
    )]));
    assert_eq!(
        read_bounded_stdout_with(
            &mut late,
            |_| panic!("must not poll past deadline"),
            expired,
            64
        ),
        BoundedStdout::TimedOut
    );

    // Steady trickle that never returns WouldBlock still stops at the deadline
    // well before reaching the byte cap.
    struct TrickleReader {
        step: Duration,
        reads: usize,
    }
    impl Read for TrickleReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(self.step);
            self.reads += 1;
            buf[0] = b'a';
            Ok(1)
        }
    }
    let mut trickle = TrickleReader {
        step: Duration::from_millis(5),
        reads: 0,
    };
    assert_eq!(
        read_bounded_stdout_with(
            &mut trickle,
            |_| panic!("trickle never yields WouldBlock"),
            MonoInstant::now().saturating_add(Duration::from_millis(25)),
            1024,
        ),
        BoundedStdout::TimedOut
    );
    assert!(trickle.reads < 1024, "trickle must time out before cap");
}

#[test]
fn wait_bounded_exit_with_handles_retry_timeout_and_error() {
    let ok_status = std::process::Command::new("true").status().unwrap();
    let mut calls = 0usize;
    let status = wait_bounded_exit_with(
        || {
            calls += 1;
            if calls == 1 {
                Ok(None)
            } else {
                Ok(Some(ok_status))
            }
        },
        MonoInstant::now().saturating_add(Duration::from_secs(1)),
    );
    assert_eq!(status, Some(ok_status));
    assert_eq!(calls, 2);

    // Expired deadline returns None.
    let timed_out = wait_bounded_exit_with(|| Ok(None), MonoInstant::now());
    assert_eq!(timed_out, None);

    // Wait error returns None.
    let errored = wait_bounded_exit_with(
        || Err(io::Error::other("wait failed")),
        MonoInstant::now().saturating_add(Duration::from_secs(1)),
    );
    assert_eq!(errored, None);
}

fn assert_probe_aborts_and_reaps(
    dir: &Path,
    name: &str,
    body: &str,
    limits: VersionProbeLimits,
    max_elapsed: Duration,
) {
    let workdir = dir.to_str().unwrap();
    let pid_file = dir.join(format!("{name}.pid"));
    let script = executable(
        dir,
        name,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$$\" > {}\n{body}\n",
            shell_quote(&pid_file.to_string_lossy())
        ),
    );
    let started = Instant::now();
    let res = observed_version_bounded(
        VersionProbeCommand {
            command: &[script, "--version".into()],
            workdir,
            env: &[],
            bindings: &[],
        },
        limits,
    );
    assert_eq!(res, None, "{name}: must abort as unreadable");
    assert!(
        started.elapsed() < max_elapsed,
        "{name}: took {:?}, expected < {max_elapsed:?}",
        started.elapsed()
    );
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!pid_exists(pid), "{name}: pid {pid} must be reaped");
}

#[test]
fn observed_version_bounded_kills_and_reaps_hung_and_over_cap_probes() {
    let dir = tempfile::tempdir().unwrap();
    let short_deadline = VersionProbeLimits {
        deadline: Duration::from_millis(150),
        output_cap: 1024,
    };
    assert_probe_aborts_and_reaps(
        dir.path(),
        "hung-probe",
        "exec sleep 30",
        short_deadline,
        Duration::from_secs(3),
    );
    assert_probe_aborts_and_reaps(
        dir.path(),
        "chatty-probe",
        "while true; do printf '0123456789abcdef'; done",
        VersionProbeLimits {
            deadline: Duration::from_secs(5),
            output_cap: 256,
        },
        Duration::from_secs(2),
    );
    assert_probe_aborts_and_reaps(
        dir.path(),
        "eof-hang-probe",
        "printf '1.2.3\\n'\nexec >&-\nexec sleep 30",
        short_deadline,
        Duration::from_secs(3),
    );
}

#[test]
fn observed_version_stays_in_callers_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let pgid_file = dir.path().join("probe.pgid");
    let script = executable(
        dir.path(),
        "pgid-probe",
        &format!(
            "#!/bin/sh\nps -o pgid= -p \"$$\" > {}\nprintf '2.1.266 (Claude Code)\\n'\n",
            shell_quote(&pgid_file.to_string_lossy())
        ),
    );
    let observed = observed_version_bounded(
        VersionProbeCommand {
            command: &[script, "--version".into()],
            workdir,
            env: &[],
            bindings: &[],
        },
        VersionProbeLimits::DEFAULT,
    );
    assert_eq!(observed.as_deref(), Some("2.1.266"));
    // SAFETY: `getpgid(0)` reads the current process's process group id.
    let own_pgid = unsafe { libc::getpgid(0) };
    let probe_pgid: i32 = std::fs::read_to_string(&pgid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(
        probe_pgid, own_pgid,
        "version probe must inherit the caller's process group so process::attempts does not reap it as a stray"
    );
}

#[test]
fn observed_version_clean_captures_stderr_and_handles_spawn_errors() {
    use std::collections::BTreeMap;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = BTreeMap::new();

    for command in [vec![], vec![root.join("missing").display().to_string()]] {
        assert!(matches!(
            observed_version_clean(&command, root, &env, &[], None),
            CleanVersionProbe::NotSpawned
        ));
    }

    let ok = executable(
        root,
        "clean-ok",
        "#!/bin/sh
printf 'warning on stderr\n' >&2
printf 'opencode v2.5.1\n'
",
    );
    let CleanVersionProbe::Spawned { version, stderr } =
        observed_version_clean(std::slice::from_ref(&ok), root, &env, &[], None)
    else {
        panic!("expected spawned probe");
    };
    assert_eq!(version.as_deref(), Some("2.5.1"));
    assert_eq!(stderr.bytes(), b"warning on stderr\n");
    assert!(matches!(stderr.end(), StderrEnd::Eof));

    // A stderr capture failure after spawn reports StderrCaptureFailed, never NotSpawned.
    let failed = observed_version_clean_with(
        &[ok],
        root,
        &env,
        &[],
        VersionProbeLimits::DEFAULT,
        None,
        |_| Err(io::Error::new(ErrorKind::WouldBlock, "thread spawn failed")),
    );
    assert!(
        matches!(&failed, CleanVersionProbe::StderrCaptureFailed(err) if err.kind() == ErrorKind::WouldBlock),
        "unexpected outcome: {failed:?}"
    );

    let fail = executable(
        root,
        "clean-fail",
        "#!/bin/sh
printf 'bad config\n' >&2
exit 1
",
    );
    let CleanVersionProbe::Spawned { version, stderr } =
        observed_version_clean(&[fail], root, &env, &[], None)
    else {
        panic!("expected spawned probe");
    };
    assert_eq!(version, None);
    assert_eq!(stderr.bytes(), b"bad config\n");
    assert!(matches!(stderr.end(), StderrEnd::Eof));
}

#[test]
fn observed_version_clean_bounds_stderr_and_joins_slow_drain_on_normal_exit() {
    use std::collections::BTreeMap;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = BTreeMap::new();

    // Descendant holding stderr past the remaining deadline ends Incomplete within the bound.
    let pid_file = root.join("descendant.pid");
    let script = format!(
        "#!/bin/sh\nsleep 4 </dev/null >/dev/null &\nprintf '%s\\n' \"$!\" > {}\nprintf 'warning on stderr\\n' >&2\nprintf 'opencode v2.5.1\\n'\n",
        shell_quote(&pid_file.display().to_string())
    );
    let bin = executable(root, "clean-descendant", &script);
    let guard = DescendantGuard {
        pid_file: &pid_file,
    };
    let started = Instant::now();
    let CleanVersionProbe::Spawned { version, stderr } = observed_version_clean_with(
        &[bin],
        root,
        &env,
        &[],
        VersionProbeLimits {
            deadline: Duration::from_millis(250),
            output_cap: VERSION_PROBE_OUTPUT_CAP,
        },
        None,
        super::spawn_stderr_thread,
    ) else {
        panic!("expected spawned probe");
    };
    let elapsed = started.elapsed();
    let pid = guard
        .kill_and_wait()
        .expect("descendant PID file must be recorded");
    assert_eq!(test_kill_process(pid), Err(rustix::io::Errno::SRCH));
    assert_eq!(version.as_deref(), Some("2.5.1"));
    assert!(
        elapsed < Duration::from_secs(2),
        "version probe stderr join must be bounded even when a descendant inherits stderr (took {elapsed:?})"
    );
    assert_eq!(stderr.bytes(), b"warning on stderr\n");
    assert!(matches!(stderr.end(), StderrEnd::Incomplete));

    // Slow-draining stderr on a normal exit (250ms > 100ms settle, < 5s deadline) is read whole.
    let slow = executable(
        root,
        "clean-slow-stderr",
        "#!/bin/sh\n(sleep 0.25; printf 'last stderr line\\n' >&2) </dev/null >/dev/null &\nprintf 'first line\\n' >&2\nprintf 'opencode v2.5.1\\n'\n",
    );
    let CleanVersionProbe::Spawned { version, stderr } =
        observed_version_clean(&[slow], root, &env, &[], None)
    else {
        panic!("expected spawned probe");
    };
    assert_eq!(version.as_deref(), Some("2.5.1"));
    assert!(matches!(stderr.end(), StderrEnd::Eof));
    assert_eq!(stderr.bytes(), b"first line\nlast stderr line\n");
}

#[test]
fn bounded_deadline_and_clean_probe_version_cover_all_bounds_and_variants() {
    let started = MonoInstant::from_millis(50_000);
    let local = Duration::from_secs(30);

    // Without an attempt deadline, uses the full local limit.
    assert_eq!(
        bounded_deadline(started, local, None),
        started.saturating_add(local)
    );
    // Long attempt deadline caps at local limit.
    assert_eq!(
        bounded_deadline(
            started,
            local,
            Some(started.saturating_add(Duration::from_secs(3600)))
        ),
        started.saturating_add(local)
    );
    // Tight attempt deadline clamps to the remaining wall clock.
    assert_eq!(
        bounded_deadline(
            started,
            local,
            Some(started.saturating_add(Duration::from_secs(2)))
        ),
        started.saturating_add(Duration::from_secs(2))
    );
    // Exhausted or already-past attempt deadline yields no usable time past started.
    assert_eq!(bounded_deadline(started, local, Some(started)), started);
    assert_eq!(
        bounded_deadline(
            started,
            local,
            Some(started.saturating_sub(Duration::from_secs(5)))
        ),
        started.saturating_sub(Duration::from_secs(5))
    );

    // CleanVersionProbe::version extracts version only from Spawned.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = std::collections::BTreeMap::new();
    let ok = executable(
        root,
        "clean-ver",
        "#!/bin/sh
printf 'opencode v2.5.1\n'
",
    );
    let spawned = observed_version_clean(&[ok], root, &env, &[], None);
    assert_eq!(spawned.version().as_deref(), Some("2.5.1"));
    assert_eq!(CleanVersionProbe::NotSpawned.version(), None);
    assert_eq!(
        CleanVersionProbe::Halted(super::VersionProbeHalt::TimedOut).version(),
        None
    );
    assert_eq!(
        CleanVersionProbe::StderrCaptureFailed(io::Error::new(ErrorKind::WouldBlock, "e"))
            .version(),
        None
    );
    assert_eq!(
        super::VersionProbeHalt::TimedOut.to_string(),
        "deadline elapsed"
    );
    assert_eq!(
        super::VersionProbeHalt::StdoutCap.to_string(),
        "stdout exceeded 8192-byte cap"
    );
    assert_eq!(
        super::VersionProbeHalt::StdoutRead.to_string(),
        "stdout read failed"
    );
    assert_eq!(
        super::VersionProbeHalt::Signalled(libc::SIGKILL).to_string(),
        format!("terminated by signal {}", libc::SIGKILL)
    );

    // Clean probe honours a tight attempt_deadline before the 5 s local limit.
    let hung = executable(
        root,
        "clean-attempt-bound",
        "#!/bin/sh
exec sleep 10
",
    );
    let t0 = MonoInstant::now();
    let probe = observed_version_clean(
        &[hung],
        root,
        &env,
        &[],
        Some(t0.saturating_add(Duration::from_millis(200))),
    );
    let elapsed = MonoInstant::now().saturating_duration_since(t0);
    assert!(
        elapsed < Duration::from_secs(2),
        "clean version probe must stop within attempt_deadline (took {elapsed:?})"
    );
    assert_eq!(probe.version(), None);
}

#[test]
fn observed_version_clean_reports_halted_probes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = std::collections::BTreeMap::new();

    // A halted probe (deadline elapsed) returns Halted(TimedOut) rather than Spawned { None, Eof }.
    let hung = executable(root, "clean-hung", "#!/bin/sh\nexec sleep 10\n");
    let probe = observed_version_clean_with(
        &[hung],
        root,
        &env,
        &[],
        VersionProbeLimits {
            deadline: Duration::from_millis(150),
            output_cap: VERSION_PROBE_OUTPUT_CAP,
        },
        None,
        super::spawn_stderr_thread,
    );
    assert!(
        matches!(
            probe,
            CleanVersionProbe::Halted(super::VersionProbeHalt::TimedOut)
        ),
        "expected Halted(TimedOut), got {probe:?}"
    );

    // A probe halted for exceeding the stdout cap returns Halted(StdoutCap).
    let loud = executable(
        root,
        "clean-loud",
        "#!/bin/sh\nwhile true; do printf 'opencode v2.5.1-padding-padding\n'; done\n",
    );
    let probe = observed_version_clean_with(
        &[loud],
        root,
        &env,
        &[],
        VersionProbeLimits {
            deadline: Duration::from_secs(2),
            output_cap: 128,
        },
        None,
        super::spawn_stderr_thread,
    );
    assert!(
        matches!(
            probe,
            CleanVersionProbe::Halted(super::VersionProbeHalt::StdoutCap)
        ),
        "expected Halted(StdoutCap), got {probe:?}"
    );

    // A probe killed by a signal (SIGKILL, SIGTERM) returns Halted(Signalled(sig)).
    for (name, sig_flag, expected_sig) in [
        ("clean-sigkill", "KILL", libc::SIGKILL),
        ("clean-sigterm", "TERM", libc::SIGTERM),
    ] {
        let signalled = executable(
            root,
            name,
            &format!(
                "#!/bin/sh
kill -{sig_flag} $$
"
            ),
        );
        let probe = observed_version_clean(&[signalled], root, &env, &[], None);
        assert!(
            matches!(
                probe,
                CleanVersionProbe::Halted(super::VersionProbeHalt::Signalled(sig))
                    if sig == expected_sig
            ),
            "{name}: expected Halted(Signalled({expected_sig})), got {probe:?}"
        );
    }

    // A normal non-zero exit still returns Spawned { version: None, stderr: Eof } so
    // check_logs inspects the complete stderr before clearing config.
    let nonzero = executable(
        root,
        "clean-exit1",
        "#!/bin/sh
exit 1
",
    );
    let probe = observed_version_clean(&[nonzero], root, &env, &[], None);
    assert!(
        matches!(
            probe,
            CleanVersionProbe::Spawned { version: None, ref stderr }
                if matches!(stderr.end(), crate::adapters::stderr::StderrEnd::Eof)
        ),
        "expected Spawned(None, Eof) on normal exit 1, got {probe:?}"
    );
}

#[test]
fn finish_bounded_version_reports_read_error_and_signal_after_stdout_eof() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // finish_bounded_version maps BoundedStdout::ReadError to Halted(StdoutRead) and stops the child.
    let sleeper = executable(root, "clean-read-err", "#!/bin/sh\nexec sleep 10\n");
    let mut cmd = std::process::Command::new(&sleeper);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = crate::process::spawned::spawn(&mut cmd).unwrap();
    let read_err = super::version::finish_bounded_version(
        &mut child,
        BoundedStdout::ReadError,
        MonoInstant::now().saturating_add(Duration::from_secs(1)),
    );
    assert_eq!(read_err, Err(super::VersionProbeHalt::StdoutRead));

    // finish_bounded_version also reports Signalled(sig) when stdout reached EOF
    // before the probe died by a signal.
    let sig_after_eof = executable(root, "clean-sig-eof", "#!/bin/sh\nkill -TERM $$\n");
    let mut cmd = std::process::Command::new(&sig_after_eof);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = crate::process::spawned::spawn(&mut cmd).unwrap();
    let sig_err = super::version::finish_bounded_version(
        &mut child,
        BoundedStdout::Complete(Vec::new()),
        MonoInstant::now().saturating_add(Duration::from_secs(2)),
    );
    assert_eq!(
        sig_err,
        Err(super::VersionProbeHalt::Signalled(libc::SIGTERM))
    );
}

struct DescendantGuard<'a> {
    pid_file: &'a Path,
}

impl DescendantGuard<'_> {
    fn kill_and_wait(&self) -> Option<Pid> {
        let pid_text = std::fs::read_to_string(self.pid_file).ok()?;
        let raw = pid_text.trim().parse::<i32>().ok()?;
        let pid = Pid::from_raw(raw)?;
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        let until = MonoInstant::now().saturating_add(Duration::from_secs(2));
        while MonoInstant::now() < until {
            // Another test's Git question makes this process a subreaper, and
            // the descendant is then its own zombie to reap (#1088).
            let _ = rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::NOHANG);
            match test_kill_process(pid) {
                Err(rustix::io::Errno::SRCH) => break,
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        Some(pid)
    }
}

impl Drop for DescendantGuard<'_> {
    fn drop(&mut self) {
        let _ = self.kill_and_wait();
    }
}

#[test]
fn observed_version_clean_reports_sigterm_immediately_when_descendant_holds_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = std::collections::BTreeMap::new();
    // G3: A probe killed by SIGTERM while a background descendant holds stdout
    // refuses immediately with Halted(Signalled(15)) well before the deadline.
    let mut blocked = MockReader(VecDeque::from([
        Step::Err(ErrorKind::WouldBlock),
        Step::Err(ErrorKind::WouldBlock),
    ]));
    let mut checks = 0usize;
    let sig = read_probe_stdout_with(
        &mut blocked,
        |_| true,
        || {
            checks += 1;
            (checks >= 2).then_some(libc::SIGTERM)
        },
        MonoInstant::now().saturating_add(Duration::from_secs(5)),
        64,
    );
    assert_eq!(sig, Err(libc::SIGTERM));

    let held_pid = root.join("held-stdout.pid");
    let held_sigterm = executable(
        root,
        "clean-sigterm-held-stdout",
        &format!(
            "#!/bin/sh\nsleep 10 </dev/null 2>/dev/null &\nprintf '%s\\n' \"$!\" > {}\nkill -TERM $$\n",
            shell_quote(&held_pid.display().to_string()),
        ),
    );
    let guard = DescendantGuard {
        pid_file: &held_pid,
    };
    let t0 = MonoInstant::now();
    let probe = observed_version_clean(&[held_sigterm], root, &env, &[], None);
    let elapsed = MonoInstant::now().saturating_duration_since(t0);
    assert!(
        matches!(
            probe,
            CleanVersionProbe::Halted(super::VersionProbeHalt::Signalled(sig))
                if sig == libc::SIGTERM
        ),
        "held-stdout SIGTERM must return Halted(Signalled(15)), got {probe:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "held-stdout SIGTERM must refuse well before the 5 s deadline (took {elapsed:?})"
    );
    let pid = guard
        .kill_and_wait()
        .expect("descendant PID file must contain the formatted background PID");
    assert_eq!(
        test_kill_process(pid),
        Err(rustix::io::Errno::SRCH),
        "held-stdout descendant {pid:?} must be cleaned up"
    );

    let panic_pid_file = root.join("panic-child.pid");
    let panic_child = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            r#"sleep 10 </dev/null >/dev/null 2>&1 & printf '%s\n' "$!""#,
        ])
        .output()
        .unwrap();
    assert!(panic_child.status.success());
    let panic_pid = Pid::from_raw(
        String::from_utf8(panic_child.stdout)
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap(),
    )
    .expect("spawned sleeper PID must be positive");
    std::fs::write(&panic_pid_file, format!("{}\n", panic_pid.as_raw_nonzero())).unwrap();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = DescendantGuard {
            pid_file: &panic_pid_file,
        };
        panic!("simulated assertion failure");
    }));
    assert!(unwound.is_err(), "simulated assertion failure must unwind");
    assert_eq!(
        test_kill_process(panic_pid),
        Err(rustix::io::Errno::SRCH),
        "DescendantGuard must clean up the background child even on assertion failure"
    );
}

#[test]
fn probe_and_export_read_paths_share_consistent_deadline_expiry() {
    use std::cell::Cell;

    let base = MonoInstant::from_millis(80_000);
    let deadline = base.saturating_add(Duration::from_millis(500));

    let expired_cases = || {
        [
            VecDeque::new(),
            VecDeque::from([Step::Err(ErrorKind::WouldBlock)]),
            VecDeque::from([Step::Bytes(b"late\n".to_vec())]),
        ]
    };
    for (export_steps, probe_steps) in expired_cases().into_iter().zip(expired_cases()) {
        let mut export_late = MockReader(export_steps);
        assert_eq!(
            read_bounded_stdout_on(
                &mut export_late,
                |_| panic!("export must not poll at expired deadline"),
                || deadline,
                deadline,
                64,
            ),
            BoundedStdout::TimedOut
        );
        let mut probe_late = MockReader(probe_steps);
        assert_eq!(
            read_probe_stdout_on(
                &mut probe_late,
                |_| panic!("probe must not poll at expired deadline"),
                || None,
                || deadline,
                deadline,
                64,
            ),
            Ok(BoundedStdout::TimedOut)
        );
    }

    let mut probe_signalled = MockReader(VecDeque::from([Step::Err(ErrorKind::WouldBlock)]));
    assert_eq!(
        read_probe_stdout_on(
            &mut probe_signalled,
            |_| panic!("signalled probe must not poll"),
            || Some(libc::SIGTERM),
            || deadline,
            deadline,
            64,
        ),
        Err(libc::SIGTERM)
    );

    for is_probe in [false, true] {
        let clock = Cell::new(base);
        let mut reader = MockReader(VecDeque::from([
            Step::Err(ErrorKind::WouldBlock),
            Step::Bytes(b"too late".to_vec()),
        ]));
        if is_probe {
            assert_eq!(
                read_probe_stdout_on(
                    &mut reader,
                    |slice| {
                        assert_eq!(slice, Duration::from_millis(50));
                        clock.set(deadline);
                        true
                    },
                    || None,
                    || clock.get(),
                    deadline,
                    64,
                ),
                Ok(BoundedStdout::TimedOut)
            );
        } else {
            assert_eq!(
                read_bounded_stdout_on(
                    &mut reader,
                    |slice| {
                        assert_eq!(slice, Duration::from_millis(50));
                        clock.set(deadline);
                        true
                    },
                    || clock.get(),
                    deadline,
                    64,
                ),
                BoundedStdout::TimedOut
            );
        }
    }
}

#[test]
fn observed_version_clean_refuses_already_expired_attempt_deadline_before_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let marker = root.join("probe.spawned");
    let script = executable(
        root,
        "never-spawned-probe",
        &format!(
            "#!/bin/sh\n: > {}\nprintf 'opencode v2.5.1\\n'\n",
            shell_quote(&marker.display().to_string()),
        ),
    );
    let env = std::collections::BTreeMap::new();
    let expired = MonoInstant::now();
    let probe = observed_version_clean(&[script], root, &env, &[], Some(expired));
    assert!(
        matches!(
            probe,
            CleanVersionProbe::Halted(super::VersionProbeHalt::TimedOut)
        ),
        "expired attempt_deadline must return Halted(TimedOut) before spawn, got {probe:?}"
    );
    assert!(
        !marker.exists(),
        "expired attempt_deadline must not spawn the version probe"
    );
    let missing = root.join("missing-probe").display().to_string();
    let missing_probe = observed_version_clean(&[missing], root, &env, &[], Some(expired));
    assert!(
        matches!(
            missing_probe,
            CleanVersionProbe::Halted(super::VersionProbeHalt::TimedOut)
        ),
        "expired attempt_deadline must return Halted(TimedOut) even before binary lookup, got {missing_probe:?}"
    );
}
