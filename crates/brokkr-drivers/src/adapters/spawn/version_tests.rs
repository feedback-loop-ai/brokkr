//! Tests for bounded `--version` probe wall-clock deadline, stdout output cap,
//! process reaping, and relative program resolution (#1240 H1, M2).

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::process::{test_kill_process, Pid};

use super::version::{
    observed_version_bounded, observed_version_clean, planning_probe_workdir,
    read_bounded_stdout_with, resolve_program, wait_bounded_exit_with, VersionProbeCommand,
    VersionProbeLimits,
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
    let far = Instant::now() + Duration::from_secs(5);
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
    assert_eq!(out, Some(b"2.1.336\n".to_vec()));
    assert_eq!(polls, 1);

    // Non-retryable read error returns None.
    let mut broken = MockReader(VecDeque::from([Step::Err(ErrorKind::BrokenPipe)]));
    assert_eq!(
        read_bounded_stdout_with(&mut broken, |_| true, far, 64),
        None
    );

    // Output exceeding cap returns None.
    let mut over = MockReader(VecDeque::from([Step::Bytes(vec![b'x'; 10])]));
    assert_eq!(read_bounded_stdout_with(&mut over, |_| true, far, 8), None);

    // Expired deadline on WouldBlock returns None immediately without polling.
    let expired = Instant::now();
    let mut stalled = MockReader(VecDeque::from([Step::Err(ErrorKind::WouldBlock)]));
    assert_eq!(
        read_bounded_stdout_with(
            &mut stalled,
            |_| panic!("must not poll past deadline"),
            expired,
            64
        ),
        None
    );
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
        Instant::now() + Duration::from_secs(1),
    );
    assert_eq!(status, Some(ok_status));
    assert_eq!(calls, 2);

    // Expired deadline returns None.
    let timed_out = wait_bounded_exit_with(|| Ok(None), Instant::now());
    assert_eq!(timed_out, None);

    // Wait error returns None.
    let errored = wait_bounded_exit_with(
        || Err(io::Error::other("wait failed")),
        Instant::now() + Duration::from_secs(1),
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
            observed_version_clean(&command, root, &env, &[]),
            (None, None)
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
    let (version, stderr) = observed_version_clean(&[ok], root, &env, &[]);
    assert_eq!(version.as_deref(), Some("2.5.1"));
    let stderr = stderr.unwrap();
    assert_eq!(stderr.bytes(), b"warning on stderr\n");
    assert!(matches!(stderr.end(), StderrEnd::Eof));

    let fail = executable(
        root,
        "clean-fail",
        "#!/bin/sh
printf 'bad config\n' >&2
exit 1
",
    );
    let (version, stderr) = observed_version_clean(&[fail], root, &env, &[]);
    assert_eq!(version, None);
    let stderr = stderr.unwrap();
    assert_eq!(stderr.bytes(), b"bad config\n");
    assert!(matches!(stderr.end(), StderrEnd::Eof));
}

#[test]
fn observed_version_clean_bounds_stderr_when_a_descendant_inherits_it() {
    use std::collections::BTreeMap;

    struct KillOnDrop(Option<i32>);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if let Some(pid) = self.0.and_then(Pid::from_raw) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pid_file = root.join("descendant.pid");
    let script = format!(
        "#!/bin/sh\nsleep 4 </dev/null >/dev/null &\nprintf '%s\\n' \"$!\" > {}\nprintf 'warning on stderr\\n' >&2\nprintf 'opencode v2.5.1\\n'\n",
        shell_quote(&pid_file.display().to_string())
    );
    let bin = executable(root, "clean-descendant", &script);
    let env = BTreeMap::new();
    let started = Instant::now();
    let (version, stderr) = observed_version_clean(&[bin], root, &env, &[]);
    let elapsed = started.elapsed();
    let _guard = KillOnDrop(
        std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|s| s.trim().parse().ok()),
    );
    assert_eq!(version.as_deref(), Some("2.5.1"));
    assert!(
        elapsed < Duration::from_secs(2),
        "version probe stderr join must be bounded even when a descendant inherits stderr (took {elapsed:?})"
    );
    let stderr = stderr.unwrap();
    assert_eq!(stderr.bytes(), b"warning on stderr\n");
    assert!(matches!(stderr.end(), StderrEnd::Incomplete));
}
