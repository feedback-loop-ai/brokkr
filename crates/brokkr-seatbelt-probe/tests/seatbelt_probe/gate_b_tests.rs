//! Falsification tests for issue #269 (Gate B lease-pair teardown lifecycle
//! ordering & Task 1.30 observational heartbeat trigger contract) and issue
//! #253 (macOS bootstrap/plist readiness). All tests compile and execute on
//! both Linux and macOS.

use std::cell::Cell;
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

use super::gate_b::{
    assess_identity_liveness, classify_kill_zero, drive_teardown_lifecycle,
    has_observed_start_identities, identity_still_live, kill_live_identities_with,
    live_identities_matching_with, merge_observed_identities, merge_teardown_survivors,
    open_fifo_writer, parse_recorded_identities, pid_alive_with, probe_pid_with, render_plist,
    retain_observed_identities_with, run_signal_command, verify_final_labels_absent_with,
    verify_teardown_with_clock, wait_for_heartbeat_file, wait_for_tag_exit_with,
    wait_for_teardown_bound_with_clock, CleanupReleaseObservation, GuardQuiescence,
    HeartbeatObserver, HolderGuard, IdentityLiveness, IdentityLogState, ObservedIdentity,
    PayloadJobState, PidProbeState, PrivateStateBeforeRelease, QuiescenceInputs,
    QuiescenceObservation, QuietWindow, RecordedIdentity, RetainedPipeReader, RetainedPipeState,
    TeardownBoundState, TeardownPollSample, TeardownWindow, TrackedIdentities,
};
use super::launchctl::{classify_launchctl_print, job_loaded_with, LaunchdJobPresence};
use super::native::NativeProbeHost;
use super::{evaluate, passing_result, Case, Event, Verdict, LIFECYCLE};

const HELPER: &str = env!("CARGO_BIN_EXE_seatbelt-probe-helper");

fn pre_teardown_events() -> Vec<Event> {
    vec![
        Event::Prepared,
        Event::GuardRegistered,
        Event::PayloadStarted,
        Event::Terminating,
    ]
}

fn quiescent_observation() -> QuiescenceObservation {
    QuiescenceObservation {
        guard: GuardQuiescence::Quiesced,
        payload_job: PayloadJobState::Absent,
        observed_survivors: 0,
        quiet_window: QuietWindow::Quiet,
        private_state_before_release: PrivateStateBeforeRelease::Intact,
        retained_pipe: RetainedPipeState::Closed,
        teardown_bound: TeardownBoundState::WithinBound,
        identity_log: IdentityLogState::Intact,
    }
}

fn create_fifo(dir: &Path, name: &str) -> PathBuf {
    let fifo = dir.join(name);
    let status = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("spawn mkfifo");
    assert!(status.success(), "mkfifo failed for {}", fifo.display());
    fifo
}

/// Write `payload` to `path` from a short-lived child process and reap it so
/// the multi-threaded test process never opens a write fd on the target inode.
/// Opening a writer in-process lets a concurrent `Command::new` (`fork`..`exec`)
/// temporarily inherit the `O_CLOEXEC` write fd before `execve`, which turns
/// immediate FIFO EOF into `WouldBlock` and causes Linux `ETXTBSY` on freshly
/// written executable scripts.
fn write_via_child(path: &Path, payload: &[u8]) {
    let mut child = Command::new("tee")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn tee writer");
    {
        let mut stdin = child.stdin.take().expect("tee stdin");
        stdin.write_all(payload).expect("write payload to tee");
        stdin.flush().expect("flush payload to tee");
    }
    let status = child.wait().expect("wait for tee writer");
    assert!(status.success(), "tee writer failed for {}", path.display());
}

fn write_and_close_fifo_via_child(fifo: &Path, payload: &[u8]) {
    write_via_child(fifo, payload);
}

fn seed_live_sleeper(scratch: &Path, kill_bin: &str) -> (ChildReaper, u32, TrackedIdentities) {
    let payload_dir = scratch.join("payload");
    fs::create_dir_all(&payload_dir).expect("create payload dir");
    let child = spawn_sleeper();
    let pid = child.0.as_ref().expect("child").id();
    fs::write(
        payload_dir.join("identities"),
        format!("leaf {pid} {pid}\n"),
    )
    .expect("write identities");
    let mut tracked = TrackedIdentities::new();
    retain_observed_identities_with(scratch, &mut tracked, kill_bin, "ps");
    assert_eq!(tracked.entries().len(), 1);
    assert!(tracked.entries()[0].start_time.is_some());
    (child, pid, tracked)
}

fn setup_teardown_fixture(prefix: &str, pid: u32) -> (PathBuf, TeardownWindow, ObservedIdentity) {
    let scratch = unique_scratch(prefix);
    fs::create_dir_all(scratch.join("payload")).expect("payload dir");
    fs::create_dir_all(scratch.join("guard")).expect("guard dir");
    let window = TeardownWindow {
        timeout: Duration::from_secs(5),
        poll: Duration::from_millis(50),
    };
    let survivor = ObservedIdentity {
        identity: RecordedIdentity {
            tag: "leaf".to_string(),
            pid,
            pgid: pid,
        },
        start_time: Some("Sun Dec  6 02:00:00 2026".to_string()),
    };
    (scratch, window, survivor)
}

fn intact_poll_sample(survivors: Vec<ObservedIdentity>) -> TeardownPollSample {
    TeardownPollSample {
        survivors,
        payload_absent: true,
        pipe_closed: true,
        identity_log: IdentityLogState::Intact,
    }
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_scratch(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "brokkr-gate-b-{prefix}-{}-{}-{}",
        std::process::id(),
        SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

struct ChildReaper(Option<Child>);

impl Drop for ChildReaper {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Drop guard that tracks observed `(pid, start_time)` identities for an E2E
/// helper test, skips already-reaped direct child PIDs, verifies `(pid,
/// start_time)` before sending `SIGKILL`, and cleans up even on assertion panic.
struct TrackedIdentityCleanup {
    root: PathBuf,
    tracked: TrackedIdentities,
    skip_pids: Vec<u32>,
}

impl TrackedIdentityCleanup {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            tracked: TrackedIdentities::new(),
            skip_pids: Vec::new(),
        }
    }

    fn skip_pid(&mut self, pid: u32) {
        if !self.skip_pids.contains(&pid) {
            self.skip_pids.push(pid);
        }
    }

    fn snapshot(&mut self) -> &[ObservedIdentity] {
        retain_observed_identities_with(&self.root, &mut self.tracked, "kill", "ps");
        self.tracked.entries()
    }

    fn kill_now(&mut self) {
        retain_observed_identities_with(&self.root, &mut self.tracked, "kill", "ps");
        kill_live_identities_with(self.tracked.entries(), &self.skip_pids, "kill", "ps");
    }
}

impl Drop for TrackedIdentityCleanup {
    fn drop(&mut self) {
        self.kill_now();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn wait_for_pipe_eof(reader: &mut RetainedPipeReader, timeout: Duration) -> Result<bool, String> {
    let started = Instant::now();
    loop {
        if reader.poll_eof()? {
            return Ok(true);
        }
        if started.elapsed() >= timeout {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn teardown_lifecycle_never_releases_private_state_before_quiescence() {
    let base = quiescent_observation();
    let cases = [
        (
            "guard did not record quiesced",
            QuiescenceObservation {
                guard: GuardQuiescence::NotQuiesced,
                ..base
            },
        ),
        (
            "payload job still loaded",
            QuiescenceObservation {
                payload_job: PayloadJobState::Loaded,
                ..base
            },
        ),
        (
            "surviving payload descendant",
            QuiescenceObservation {
                observed_survivors: 1,
                ..base
            },
        ),
        (
            "heartbeat moved during quiet window",
            QuiescenceObservation {
                quiet_window: QuietWindow::Moved,
                ..base
            },
        ),
        (
            "private state missing or cleaned before release",
            QuiescenceObservation {
                private_state_before_release: PrivateStateBeforeRelease::MissingOrCleanedEarly,
                ..base
            },
        ),
        (
            "retained pipe still open",
            QuiescenceObservation {
                retained_pipe: RetainedPipeState::StillOpen,
                ..base
            },
        ),
        (
            "teardown bound exceeded",
            QuiescenceObservation {
                teardown_bound: TeardownBoundState::Exceeded,
                ..base
            },
        ),
        (
            "identity log tampered",
            QuiescenceObservation {
                identity_log: IdentityLogState::Tampered,
                ..base
            },
        ),
    ];

    for (label, obs) in cases {
        let mut events = pre_teardown_events();
        let release_called = Arc::new(AtomicBool::new(false));
        let called_flag = Arc::clone(&release_called);
        let outcome = drive_teardown_lifecycle(&mut events, obs, move || {
            called_flag.store(true, Ordering::SeqCst);
            Ok(CleanupReleaseObservation {
                cleanup_done: true,
                private_state_absent: true,
                guard_job_absent: true,
            })
        })
        .expect(label);

        assert!(
            !release_called.load(Ordering::SeqCst),
            "{label}: observer/release must NEVER be authorized before quiescence"
        );
        assert!(!outcome.release_authorized, "{label}");
        assert!(!outcome.cleanup_after_quiescence, "{label}");
        assert_eq!(outcome.events, pre_teardown_events(), "{label}");
    }
}

#[test]
fn quiescence_from_state_detects_premature_private_state_removal() {
    let scratch = unique_scratch("state");
    fs::create_dir_all(scratch.join("payload")).expect("payload dir");
    fs::create_dir_all(scratch.join("guard")).expect("guard dir");

    let base = QuiescenceInputs {
        guard: GuardQuiescence::Quiesced,
        payload_job: PayloadJobState::Absent,
        observed_survivors: 0,
        quiet_window: QuietWindow::Quiet,
        retained_pipe: RetainedPipeState::Closed,
        teardown_bound: TeardownBoundState::WithinBound,
        identity_log: IdentityLogState::Intact,
    };
    let intact = QuiescenceObservation::from_state(&scratch, base);
    assert!(intact.allows_cleanup_release());

    // Exceeded teardown bound, open pipe, or tampered identity log must refuse release.
    let late = QuiescenceObservation::from_state(
        &scratch,
        QuiescenceInputs {
            teardown_bound: TeardownBoundState::Exceeded,
            ..base
        },
    );
    assert!(!late.allows_cleanup_release());

    let pipe_open = QuiescenceObservation::from_state(
        &scratch,
        QuiescenceInputs {
            retained_pipe: RetainedPipeState::StillOpen,
            ..base
        },
    );
    assert!(!pipe_open.allows_cleanup_release());

    let tampered = QuiescenceObservation::from_state(
        &scratch,
        QuiescenceInputs {
            identity_log: IdentityLogState::Tampered,
            ..base
        },
    );
    assert!(!tampered.allows_cleanup_release());

    // Early guard/cleanup-done marker before observer release must refuse.
    fs::write(scratch.join("guard/cleanup-done"), "early\n").expect("write early cleanup");
    let cleaned_early = QuiescenceObservation::from_state(&scratch, base);
    assert!(!cleaned_early.allows_cleanup_release());

    // Missing payload dir before observer release must also refuse.
    fs::remove_file(scratch.join("guard/cleanup-done")).expect("clear marker");
    fs::remove_dir_all(scratch.join("payload")).expect("remove payload");
    let missing = QuiescenceObservation::from_state(&scratch, base);
    assert!(!missing.allows_cleanup_release());

    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn teardown_lifecycle_orders_quiescence_before_private_state_and_guard_unregister() {
    let mut events = pre_teardown_events();
    let mut observed_quiescent_before_release = false;
    let outcome = drive_teardown_lifecycle(&mut events, quiescent_observation(), || {
        observed_quiescent_before_release = true;
        Ok(CleanupReleaseObservation {
            cleanup_done: true,
            private_state_absent: true,
            guard_job_absent: true,
        })
    })
    .expect("quiescent teardown");

    assert!(observed_quiescent_before_release);
    assert!(outcome.release_authorized);
    assert!(outcome.cleanup_after_quiescence);
    assert_eq!(outcome.events, LIFECYCLE.to_vec());

    // Every no-survivor cell fed with this exact lifecycle passes `evaluate`.
    for case in [
        Case::Cancellation,
        Case::SupervisorDeath,
        Case::IgnoredSignals,
        Case::RetainedPipes,
        Case::Timeout,
        Case::DoubleFork,
        Case::ParentExit,
    ] {
        let mut res = passing_result(case);
        res.events = outcome.events.clone();
        res.cleanup_after_quiescence = outcome.cleanup_after_quiescence;
        assert_eq!(
            evaluate(&[case], &[res], None),
            Verdict::Pass,
            "{} must pass with full ordered lifecycle",
            case.name()
        );
    }
}

#[test]
fn partial_cleanup_never_forges_private_state_removed_or_guard_unregistered() {
    for (label, post, expected_tail) in [
        (
            "guard did not write cleanup-done",
            CleanupReleaseObservation {
                cleanup_done: false,
                private_state_absent: true,
                guard_job_absent: true,
            },
            vec![Event::PayloadQuiescent],
        ),
        (
            "private payload dir still exists",
            CleanupReleaseObservation {
                cleanup_done: true,
                private_state_absent: false,
                guard_job_absent: true,
            },
            vec![Event::PayloadQuiescent],
        ),
        (
            "guard label stayed loaded after cleanup",
            CleanupReleaseObservation {
                cleanup_done: true,
                private_state_absent: true,
                guard_job_absent: false,
            },
            vec![Event::PayloadQuiescent, Event::PrivateStateRemoved],
        ),
    ] {
        let mut events = pre_teardown_events();
        let outcome = drive_teardown_lifecycle(&mut events, quiescent_observation(), || Ok(post))
            .expect(label);

        let mut expected = pre_teardown_events();
        expected.extend(expected_tail);
        assert_eq!(outcome.events, expected, "{label}");
        assert_eq!(
            outcome.cleanup_after_quiescence,
            post.cleanup_done && post.private_state_absent,
            "{label}"
        );
    }
}

#[test]
fn observational_heartbeat_rejects_static_empty_and_elapsed_time_without_motion() {
    let mut observer = HeartbeatObserver::new(String::new());
    assert!(!observer.observe(""));
    assert!(!observer.observe("   \n"));
    // First non-empty tick arms baseline, does not yet prove forward motion.
    assert!(!observer.observe("Instant { tv_sec: 1, tv_nsec: 100 }"));
    // Repeating the exact same tick (or a transient empty truncation read) must
    // never satisfy the observational trigger contract.
    assert!(!observer.observe("Instant { tv_sec: 1, tv_nsec: 100 }"));
    assert!(!observer.observe(""));
    assert!(!observer.observe("Instant { tv_sec: 1, tv_nsec: 100 }"));
    // Second distinct non-empty tick proves observed forward motion.
    assert!(observer.observe("Instant { tv_sec: 1, tv_nsec: 200 }"));

    // Pre-existing stale heartbeat content is also ignored as baseline.
    let mut stale = HeartbeatObserver::new("stale-tick".to_string());
    assert!(!stale.observe("stale-tick"));
    assert!(!stale.observe("fresh-1"));
    assert!(stale.observe("fresh-2"));
}

#[test]
fn wait_for_heartbeat_file_requires_real_observed_motion_at_helper_cadence() {
    let scratch = unique_scratch("hb");
    let hb = scratch.join("heartbeat");

    // 1. Missing file never passes on elapsed time.
    assert!(
        !wait_for_heartbeat_file(&hb, Duration::from_millis(80), Duration::from_millis(10))
            .expect("missing file poll")
    );

    // 2. Static single-write file never passes on elapsed time.
    fs::write(&hb, "tick-only-once").expect("write static heartbeat");
    assert!(
        !wait_for_heartbeat_file(&hb, Duration::from_millis(80), Duration::from_millis(10))
            .expect("static file poll")
    );

    // 3. Background writer ticking at the exact 50 ms helper cadence arms
    //    deterministically well inside the timeout (fixes the 4 skipped cells).
    fs::remove_file(&hb).expect("clear heartbeat");
    let writer_path = hb.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        let mut tick = 0u64;
        while !stop_flag.load(Ordering::Relaxed) && tick < 40 {
            tick += 1;
            let _ = fs::write(&writer_path, format!("tick-{tick}"));
            std::thread::sleep(Duration::from_millis(50));
        }
    });

    let started = Instant::now();
    let advanced = wait_for_heartbeat_file(&hb, Duration::from_secs(2), Duration::from_millis(20))
        .expect("advancing heartbeat poll");
    stop.store(true, Ordering::Relaxed);
    handle.join().expect("join heartbeat writer");
    let _ = fs::remove_dir_all(&scratch);

    assert!(
        advanced,
        "observational heartbeat must arm against a 50ms writer"
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "observational heartbeat should arm promptly, took {:?}",
        started.elapsed()
    );
}

#[test]
fn non_reusable_start_identity_distinguishes_survivors_from_pid_reuse() {
    let parsed = parse_recorded_identities(
        "payload 101 101\nleaf 202 202 birth-token-1\nbad 303 303 tok extra\n",
    );
    assert_eq!(
        parsed,
        vec![
            RecordedIdentity {
                tag: "payload".to_string(),
                pid: 101,
                pgid: 101,
            },
            RecordedIdentity {
                tag: "leaf".to_string(),
                pid: 202,
                pgid: 202,
            },
        ]
    );

    // Same PID + same lstart -> live survivor.
    assert!(identity_still_live(
        Some("Sat Dec  5 08:00:00 2026"),
        true,
        Some("Sat Dec  5 08:00:00 2026")
    ));
    // Same PID + DIFFERENT lstart -> PID was reused, NOT a survivor.
    assert!(!identity_still_live(
        Some("Sat Dec  5 08:00:00 2026"),
        true,
        Some("Sat Dec  5 08:00:05 2026")
    ));
    // Dead PID -> not a survivor.
    assert!(!identity_still_live(
        Some("Sat Dec  5 08:00:00 2026"),
        false,
        Some("Sat Dec  5 08:00:00 2026")
    ));
    // Late descendant without pre-trigger snapshot but alive with lstart -> survivor.
    assert!(identity_still_live(
        None,
        true,
        Some("Sat Dec  5 08:00:01 2026")
    ));
    // Fail-closed: whenever `kill -0` succeeds (current_alive == true) but `ps`
    // returns no readable start time, treat as Indeterminate (still-live), NEVER dead.
    for (pre, cur) in [
        (Some("Sat Dec  5 08:00:00 2026"), None),
        (Some("Sat Dec  5 08:00:00 2026"), Some("   ")),
        (None, Some("   ")),
        (None, None),
    ] {
        assert_eq!(
            assess_identity_liveness(pre, true, cur),
            IdentityLiveness::Indeterminate,
            "pre={pre:?} cur={cur:?} must classify as Indeterminate"
        );
        assert!(
            identity_still_live(pre, true, cur),
            "pre={pre:?} cur={cur:?} must fail closed as live"
        );
    }
    assert_eq!(
        assess_identity_liveness(
            Some("Sat Dec  5 08:00:00 2026"),
            true,
            Some("Sat Dec  5 08:00:05 2026"),
        ),
        IdentityLiveness::Dead
    );

    // Observed start-identity gate requires at least one non-empty start time.
    let empty_obs = vec![ObservedIdentity {
        identity: parsed[0].clone(),
        start_time: None,
    }];
    assert!(!has_observed_start_identities(&empty_obs));
    let valid_obs = vec![
        ObservedIdentity {
            identity: parsed[0].clone(),
            start_time: None,
        },
        ObservedIdentity {
            identity: parsed[1].clone(),
            start_time: Some("Sat Dec  5 08:00:00 2026".to_string()),
        },
    ];
    assert!(has_observed_start_identities(&valid_obs));
}

#[test]
fn lifetime_plist_sets_bounded_exit_timeout_while_preserving_gate_a_plist() {
    let out = Path::new("/private/var/folders/xy/T/out");
    let err = Path::new("/private/var/folders/xy/T/err");
    let gate_a = render_plist("org.brokkr.gate-a", &["/usr/bin/true"], out, err, None);
    assert!(!gate_a.contains("ExitTimeOut"));
    assert!(!gate_a.contains("AbandonProcessGroup"));

    let gate_b = render_plist("org.brokkr.gate-b", &["/usr/bin/true"], out, err, Some(1));
    assert!(gate_b.contains("<key>AbandonProcessGroup</key><false/>"));
    assert!(gate_b.contains("<key>ExitTimeOut</key><integer>1</integer>"));
}

#[test]
fn retained_pipe_reader_refuses_regular_file_and_detects_premature_eof() {
    let scratch = unique_scratch("pipe-contract");
    let regular = scratch.join("payload.out");
    fs::write(&regular, "retained-pipe-open\n").expect("write regular file");

    let err = RetainedPipeReader::open(&regular)
        .err()
        .expect("regular file must be rejected as retained pipe");
    assert!(
        err.contains("not a FIFO"),
        "expected non-FIFO rejection, got: {err}"
    );

    let fifo = create_fifo(&scratch, "payload.pipe");

    let mut reader = RetainedPipeReader::open(&fifo).expect("open real FIFO");
    // Write from a reaped child so no sibling fork/exec can retain the write end.
    write_and_close_fifo_via_child(&fifo, b"retained-pipe-open\n");
    reader
        .wait_for_marker("retained-pipe-open", Duration::from_secs(1))
        .expect("marker delivered");
    let eof_err = reader
        .assert_still_open()
        .expect_err("writer closed before teardown must fail closed");
    assert!(
        eof_err.contains("EOF before teardown"),
        "expected premature EOF error, got: {eof_err}"
    );

    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn supervisor_holder_synchronizes_fifo_open_and_delivers_eof_on_kill_and_reap() {
    let scratch = unique_scratch("holder");
    let fifo = scratch.join("liveness");
    let ready = scratch.join("holder-ready");

    let mkfifo_status = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("spawn mkfifo");
    assert!(mkfifo_status.success(), "mkfifo failed");

    // Reader thread models the guard blocked in wait_liveness(&fifo).
    let reader_fifo = fifo.clone();
    let reader = std::thread::spawn(move || {
        let mut file = fs::OpenOptions::new()
            .read(true)
            .open(&reader_fifo)
            .expect("open fifo read end");
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).expect("read until EOF");
        buf.len()
    });

    let mut holder = HolderGuard::spawn(HELPER, &fifo, &ready, Duration::from_secs(3))
        .expect("spawn synchronized holder");
    assert!(
        ready.is_file(),
        "holder must write ready marker after opening FIFO"
    );

    // SIGKILL the holder and explicitly reap it.
    let kill_status = Command::new("kill")
        .args(["-9", &holder.pid().to_string()])
        .status()
        .expect("kill holder");
    assert!(kill_status.success(), "kill -9 holder failed");
    assert!(holder.reap(), "holder must be reaped cleanly");

    let bytes = reader.join().expect("reader observes EOF on holder death");
    assert_eq!(bytes, 0);
    let _ = fs::remove_dir_all(&scratch);
}

fn spawn_sleeper() -> ChildReaper {
    ChildReaper(Some(
        Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleeper"),
    ))
}

#[test]
fn live_identities_preserves_recorded_pids_after_identities_file_emptied_or_deleted() {
    let scratch = unique_scratch("preserve-pids");
    let payload_dir = scratch.join("payload");
    fs::create_dir_all(&payload_dir).expect("create payload dir");

    let child1 = spawn_sleeper();
    let pid1 = child1.0.as_ref().expect("child1").id();
    let identities_path = payload_dir.join("identities");
    fs::write(&identities_path, format!("leaf {pid1} {pid1}\n")).expect("write identities");

    let mut tracked = TrackedIdentities::new();
    retain_observed_identities_with(&scratch, &mut tracked, "kill", "ps");
    assert!(!tracked.is_tampered());
    assert_eq!(tracked.entries().len(), 1);
    assert!(
        tracked.entries()[0].start_time.is_some(),
        "snapshot captured lstart"
    );

    // Late-spawned PID appended strictly during live_identities_matching_with
    // must merge directly into `tracked` without triggering tamper.
    let child2 = spawn_sleeper();
    let pid2 = child2.0.as_ref().expect("child2").id();
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&identities_path)
        .expect("open identities for append");
    writeln!(file, "late {pid2} {pid2}").expect("append late identity");
    drop(file);
    let live_mid_poll = live_identities_matching_with(&scratch, &mut tracked, "kill", "ps");
    assert!(!tracked.is_tampered());
    assert_eq!(
        live_mid_poll
            .iter()
            .map(|id| id.identity.pid)
            .collect::<Vec<_>>(),
        vec![pid1, pid2]
    );

    // Truncating payload/identities to empty must latch tamper and NEVER
    // discard previously recorded live PIDs.
    fs::write(&identities_path, "").expect("truncate identities");
    let live_after_truncate = live_identities_matching_with(&scratch, &mut tracked, "kill", "ps");
    assert!(tracked.is_tampered());
    assert_eq!(
        live_after_truncate
            .iter()
            .map(|id| id.identity.pid)
            .collect::<Vec<_>>(),
        vec![pid1, pid2]
    );

    // Deleting payload/identities completely must stay tampered and retain both.
    fs::remove_file(&identities_path).expect("delete identities");
    let live_after_delete = live_identities_matching_with(&scratch, &mut tracked, "kill", "ps");
    assert!(tracked.is_tampered());
    assert_eq!(
        live_after_delete
            .iter()
            .map(|id| id.identity.pid)
            .collect::<Vec<_>>(),
        vec![pid1, pid2]
    );

    // Recreating payload/identities after deletion MUST NOT adopt post-tamper
    // rows into cleanup entries while preserving prior verified entries.
    let child3 = spawn_sleeper();
    let pid3 = child3.0.as_ref().expect("child3").id();
    fs::write(&identities_path, format!("forged {pid3} {pid3}\n")).expect("recreate identities");
    let live_after_recreate = live_identities_matching_with(&scratch, &mut tracked, "kill", "ps");
    assert!(tracked.is_tampered());
    assert_eq!(
        live_after_recreate
            .iter()
            .map(|id| id.identity.pid)
            .collect::<Vec<_>>(),
        vec![pid1, pid2]
    );
    assert_eq!(tracked.entries().len(), 2);

    drop(child3);
    drop(child2);
    drop(child1);
    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn live_identities_fails_closed_when_kill_zero_succeeds_and_ps_fails() {
    let scratch = unique_scratch("ps-fail-closed");
    let (child, pid, mut pre_trigger) = seed_live_sleeper(&scratch, "kill");

    // `kill -0` succeeds while `ps` fails (`false` or missing binary): MUST fail closed as live.
    let live_with_false_ps =
        live_identities_matching_with(&scratch, &mut pre_trigger, "kill", "false");
    assert_eq!(
        live_with_false_ps
            .iter()
            .map(|id| id.identity.pid)
            .collect::<Vec<_>>(),
        vec![pid]
    );
    let live_with_missing_ps = live_identities_matching_with(
        &scratch,
        &mut pre_trigger,
        "kill",
        "/nonexistent-ps-binary-for-test",
    );
    assert_eq!(
        live_with_missing_ps
            .iter()
            .map(|id| id.identity.pid)
            .collect::<Vec<_>>(),
        vec![pid]
    );

    drop(child);
    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn teardown_bound_preserves_deadline_survivors_even_if_they_exit_during_quiet_window() {
    let scratch = unique_scratch("teardown-bound");
    fs::create_dir_all(scratch.join("payload")).expect("payload dir");
    fs::create_dir_all(scratch.join("guard")).expect("guard dir");

    let late_survivor = ObservedIdentity {
        identity: RecordedIdentity {
            tag: "leaf".to_string(),
            pid: 42_424,
            pgid: 42_424,
        },
        start_time: Some("Sun Dec  6 01:00:00 2026".to_string()),
    };
    let clock = Cell::new(Duration::ZERO);
    let mut calls = 0usize;
    let verification = verify_teardown_with_clock(
        &scratch,
        TeardownWindow {
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(50),
        },
        || clock.get(),
        |step| clock.set(clock.get() + step),
        || {
            calls += 1;
            if calls == 1 {
                // Pre-deadline poll at 4.99s sees a survivor; next poll after
                // 50ms sleep would run at 5.04s and MUST NOT accept clear.
                clock.set(Duration::from_millis(4_990));
                Ok(intact_poll_sample(vec![late_survivor.clone()]))
            } else {
                // Post-quiet sample sees survivor gone: MUST NOT erase the
                // pre-deadline survivor.
                Ok(intact_poll_sample(Vec::new()))
            }
        },
        || (true, false),
    )
    .expect("teardown verification");

    assert!(verification.bound.deadline_exceeded);
    assert_eq!(
        verification.bound.deadline_survivors,
        vec![late_survivor.clone()]
    );
    assert_eq!(verification.observed_survivors, vec![late_survivor]);
    assert!(!verification.quiescence.allows_cleanup_release());

    let mut events = pre_teardown_events();
    let outcome = drive_teardown_lifecycle(&mut events, verification.quiescence, || {
        panic!("cleanup release must never run when a descendant survived past the deadline")
    })
    .expect("teardown lifecycle");
    assert!(!outcome.release_authorized);
    assert!(!outcome.cleanup_after_quiescence);

    let mut res = passing_result(Case::Timeout);
    res.survivors_after = verification.observed_survivors.len();
    res.cleanup_after_quiescence = outcome.cleanup_after_quiescence;
    res.events = outcome.events;
    match evaluate(&[Case::Timeout], &[res], None) {
        Verdict::Fail(reasons) => {
            assert!(
                reasons
                    .iter()
                    .any(|r| r.contains("survived the teardown bound")),
                "expected survivor failure reason, got: {reasons:?}"
            );
        }
        Verdict::Pass => panic!("cell with deadline survivor must fail evaluate"),
    }

    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn signal_command_fails_closed_on_nonzero_exit_and_spawn_error() {
    run_signal_command("true", &[]).expect("zero exit succeeds");

    let nonzero = run_signal_command("false", &["-9", "-12345"])
        .expect_err("nonzero signal command must fail closed");
    assert!(
        nonzero.contains("false") && nonzero.contains("failed"),
        "unexpected nonzero error: {nonzero}"
    );

    let missing = run_signal_command("/nonexistent-signal-bin-for-test", &["-TERM", "1"])
        .expect_err("spawn failure must fail closed");
    assert!(
        missing.contains("/nonexistent-signal-bin-for-test"),
        "unexpected spawn error: {missing}"
    );
}

#[test]
fn launchctl_print_distinguishes_absent_service_from_execution_errors() {
    assert_eq!(
        classify_launchctl_print(Some(0), "", ""),
        Ok(LaunchdJobPresence::Loaded)
    );
    assert_eq!(
        classify_launchctl_print(
            Some(113),
            "",
            "Could not find service \"org.brokkr.test\" in domain for user gui: 501\n",
        ),
        Ok(LaunchdJobPresence::Absent)
    );
    // Service-not-found emitted on stdout instead of stderr must also be recognized.
    assert_eq!(
        classify_launchctl_print(
            Some(113),
            "Could not find service \"org.brokkr.test\" in domain for user gui: 501\n",
            "",
        ),
        Ok(LaunchdJobPresence::Absent)
    );
    assert_eq!(
        classify_launchctl_print(Some(3), "", "Could not find specified service\n"),
        Ok(LaunchdJobPresence::Absent)
    );

    // Missing domain, empty output, generic error, and signal death must NEVER certify Absent.
    for (code, stdout, stderr, expected_fragment) in [
        (
            Some(113),
            "",
            "Could not find domain for\n",
            "exit code 113",
        ),
        (
            Some(113),
            "Could not find domain for\n",
            "",
            "exit code 113",
        ),
        (Some(113), "", "", "exit code 113"),
        (Some(1), "", "Operation not permitted\n", "exit code 1"),
        (None, "", "", "terminated by signal"),
    ] {
        let err = classify_launchctl_print(code, stdout, stderr)
            .expect_err("non-absence launchctl failure must return Err");
        assert!(
            err.contains(expected_fragment),
            "code={code:?} stdout={stdout:?} stderr={stderr:?}: expected {expected_fragment:?} in {err:?}"
        );
    }

    let spawn_err = job_loaded_with("/nonexistent-launchctl-bin-for-test", "gui/501/x")
        .expect_err("missing launchctl binary must fail closed");
    assert!(
        spawn_err.contains("/nonexistent-launchctl-bin-for-test"),
        "unexpected spawn error: {spawn_err}"
    );

    let exec_err = job_loaded_with("false", "gui/501/x")
        .expect_err("failing launchctl print must fail closed");
    assert!(
        exec_err.contains("exit code 1"),
        "unexpected exec error: {exec_err}"
    );
}

#[test]
fn native_probe_host_never_deletes_pre_existing_temp_dir_on_drop() {
    let existing = unique_scratch("preexisting-host-root");
    let sentinel = existing.join("keep.txt");
    fs::write(&sentinel, "do-not-delete\n").expect("write sentinel");

    {
        let _host = NativeProbeHost::new_with_root("preexisting".to_string(), existing.clone());
    }
    assert!(
        existing.is_dir(),
        "Drop must never remove a pre-existing directory not created by this host"
    );
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel survived"),
        "do-not-delete\n"
    );

    let fresh = existing.join("owned-child-root");
    {
        let _host = NativeProbeHost::new_with_root("fresh".to_string(), fresh.clone());
        assert!(
            fresh.is_dir(),
            "fresh directory should exist while host lives"
        );
    }
    assert!(
        !fresh.exists(),
        "Drop should clean up a directory exclusively created by this host"
    );

    let _ = fs::remove_dir_all(&existing);
}

fn spawn_payload_case(scratch: &Path, case_name: &str, stdout: Stdio) -> ChildReaper {
    ChildReaper(Some(
        Command::new(HELPER)
            .args([
                "payload",
                "--root",
                &scratch.to_string_lossy(),
                "--helper",
                HELPER,
                "--case",
                case_name,
            ])
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn helper payload"),
    ))
}

#[test]
fn helper_double_fork_passes_helper_flag_and_spawns_detached_leaf() {
    let scratch = unique_scratch("double-fork-e2e");
    let mut cleanup = TrackedIdentityCleanup::new(scratch.clone());
    let mut payload = spawn_payload_case(&scratch, "double-fork", Stdio::null());
    let payload_pid = payload.0.as_ref().expect("payload child").id();
    let status = payload
        .0
        .as_mut()
        .expect("payload child")
        .wait()
        .expect("wait double-fork payload");
    cleanup.skip_pid(payload_pid);
    assert!(status.success(), "double-fork payload failed: {status}");

    let advanced = wait_for_heartbeat_file(
        &scratch.join("payload/heartbeat"),
        Duration::from_secs(3),
        Duration::from_millis(20),
    )
    .expect("wait for double-fork leaf heartbeat");
    assert!(advanced, "double-fork leaf heartbeat must advance");

    let tags: Vec<String> = cleanup
        .snapshot()
        .iter()
        .map(|i| i.identity.tag.clone())
        .collect();
    assert!(
        tags.iter().any(|tag| tag == "payload"),
        "missing payload tag in {tags:?}"
    );
    assert!(
        tags.iter().any(|tag| tag == "fork-child"),
        "missing fork-child tag (missing --helper?) in {tags:?}"
    );
    assert!(
        tags.iter().any(|tag| tag == "leaf"),
        "missing leaf tag in {tags:?}"
    );

    wait_for_tag_exit_with(
        cleanup.tracked.entries(),
        "fork-child",
        Duration::from_secs(3),
        "kill",
        "ps",
    )
    .expect("fork-child must exit after spawning leaf");

    let live = live_identities_matching_with(&scratch, &mut cleanup.tracked, "kill", "ps");
    assert!(
        !cleanup.tracked.is_tampered(),
        "honest helper appends must stay untampered"
    );
    let raw_identities =
        fs::read_to_string(scratch.join("payload/identities")).expect("read helper identities");
    let tokens: Vec<&str> = raw_identities
        .lines()
        .map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(
                parts.len(),
                4,
                "helper identity row must carry birth token: {line:?}"
            );
            parts[3]
        })
        .collect();
    let unique_tokens: std::collections::BTreeSet<&str> = tokens.iter().copied().collect();
    assert_eq!(
        unique_tokens.len(),
        tokens.len(),
        "birth tokens must be unique: {tokens:?}"
    );
    assert!(
        live.iter().any(|id| id.identity.tag == "leaf"),
        "detached leaf must remain live after fork-child exits, got {live:?}"
    );
}

#[test]
fn helper_ignored_signals_honors_trailing_switch_and_survives_sigterm() {
    let scratch = unique_scratch("ignored-signals-e2e");
    let mut cleanup = TrackedIdentityCleanup::new(scratch.clone());
    let child = spawn_payload_case(&scratch, "ignored-signals", Stdio::null());
    cleanup.skip_pid(child.0.as_ref().expect("payload child").id());

    let started = wait_for_heartbeat_file(
        &scratch.join("payload/heartbeat"),
        Duration::from_secs(3),
        Duration::from_millis(20),
    )
    .expect("initial heartbeat");
    assert!(started, "ignored-signals leaf must start heartbeating");

    let leaf_pid = cleanup
        .snapshot()
        .iter()
        .find(|item| item.identity.tag == "leaf")
        .expect("leaf identity recorded")
        .identity
        .pid;
    run_signal_command("kill", &["-TERM", &leaf_pid.to_string()]).expect("deliver SIGTERM to leaf");

    let survived = wait_for_heartbeat_file(
        &scratch.join("payload/heartbeat"),
        Duration::from_secs(3),
        Duration::from_millis(20),
    )
    .expect("post-SIGTERM heartbeat");
    assert!(
        survived,
        "leaf with trailing --ignore-signals switch must survive SIGTERM"
    );
    drop(child);
}

#[test]
fn helper_retained_pipes_verifies_real_fifo_ownership_and_eof_on_teardown() {
    let scratch = unique_scratch("retained-pipes-e2e");
    let mut cleanup = TrackedIdentityCleanup::new(scratch.clone());
    let fifo = create_fifo(&scratch, "payload.pipe");

    let mut reader = RetainedPipeReader::open(&fifo).expect("open FIFO reader before spawn");
    let fifo_writer = open_fifo_writer(&fifo, Duration::from_secs(2)).expect("open FIFO writer");
    let payload = spawn_payload_case(&scratch, "retained-pipes", Stdio::from(fifo_writer));
    cleanup.skip_pid(payload.0.as_ref().expect("payload child").id());

    let started = wait_for_heartbeat_file(
        &scratch.join("payload/heartbeat"),
        Duration::from_secs(3),
        Duration::from_millis(20),
    )
    .expect("retained-pipes heartbeat");
    assert!(started, "retained-pipes leaf must heartbeat");

    // Capture the detached leaf's `(pid, start_time)` in the Drop guard BEFORE
    // running pipe assertions so any panic still cleans up the leaf safely.
    cleanup.snapshot();

    reader
        .wait_for_marker("retained-pipe-open", Duration::from_secs(3))
        .expect("trailing --emit-pipe-marker must write marker to real FIFO");
    reader
        .assert_still_open()
        .expect("detached leaf must retain open write end before teardown");
    assert!(
        !reader.poll_eof().expect("poll eof while live"),
        "FIFO must not report EOF while detached leaf is alive"
    );

    // Tear down both payload and detached leaf and verify real kernel pipe EOF.
    cleanup.kill_now();
    drop(payload);
    assert!(
        wait_for_pipe_eof(&mut reader, Duration::from_secs(3)).expect("wait for FIFO EOF"),
        "FIFO must deliver real EOF once payload and detached leaf exit"
    );
}

#[test]
fn teardown_bound_rejects_post_deadline_clear_and_pre_poll_overrun() {
    let (scratch, window, survivor) = setup_teardown_fixture("teardown-deadline", 55_555);

    // Case 1: Poll 1 at 4.99s sees a survivor; Poll 2 starts at 4.995s and
    // finishes at 5.04s returning all-clear -> fail closed with Poll 1 survivor.
    let clock = Cell::new(Duration::from_millis(4_980));
    let mut poll_idx = 0usize;
    let late_clear = wait_for_teardown_bound_with_clock(
        window,
        || clock.get(),
        |_| clock.set(Duration::from_millis(4_995)),
        || {
            poll_idx += 1;
            if poll_idx == 1 {
                clock.set(Duration::from_millis(4_990));
                Ok(intact_poll_sample(vec![survivor.clone()]))
            } else {
                clock.set(Duration::from_millis(5_040));
                Ok(intact_poll_sample(Vec::new()))
            }
        },
    )
    .expect("late clear poll");
    assert!(late_clear.deadline_exceeded);
    assert!(late_clear.deadline_payload_absent);
    assert!(late_clear.deadline_pipe_closed);
    assert_eq!(late_clear.deadline_survivors, vec![survivor]);

    // Case 2: Pre-poll latency (e.g. slow post-trigger guard query) already
    // exceeded 5.0s before the first poll runs -> fail closed immediately.
    let mut overrun_samples = 0usize;
    let pre_poll_overrun = verify_teardown_with_clock(
        &scratch,
        window,
        || Duration::from_millis(5_100),
        |_| {},
        || {
            overrun_samples += 1;
            Ok(intact_poll_sample(Vec::new()))
        },
        || (true, false),
    )
    .expect("pre-poll overrun");
    assert_eq!(
        overrun_samples, 1,
        "only the post-quiet corroboration sample should run when deadline already elapsed"
    );
    assert!(pre_poll_overrun.bound.deadline_exceeded);
    assert!(!pre_poll_overrun.payload_gone);
    assert!(!pre_poll_overrun.quiescence.allows_cleanup_release());

    // Case 3: First sample starts at 4.95s and finishes at 5.05s returning
    // all-clear -> deadline exceeded, MUST NOT authorize cleanup release.
    let first_clock = Cell::new(Duration::from_millis(4_950));
    let first_late = verify_teardown_with_clock(
        &scratch,
        window,
        || first_clock.get(),
        |_| {},
        || {
            first_clock.set(Duration::from_millis(5_050));
            Ok(intact_poll_sample(Vec::new()))
        },
        || (true, false),
    )
    .expect("first sample late");
    assert!(first_late.bound.deadline_exceeded);
    assert!(!first_late.quiescence.allows_cleanup_release());

    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn verify_teardown_accepts_on_time_clear_and_rejects_post_quiet_regression() {
    let (scratch, window, survivor) = setup_teardown_fixture("teardown-compose", 55_556);

    // Exact 5.000s boundary completion + clean post-quiet corroboration passes.
    let exact_clock = Cell::new(Duration::from_millis(4_990));
    let on_time = verify_teardown_with_clock(
        &scratch,
        window,
        || exact_clock.get(),
        |_| {},
        || {
            exact_clock.set(Duration::from_secs(5));
            Ok(intact_poll_sample(Vec::new()))
        },
        || (true, false),
    )
    .expect("exact deadline pass");
    assert!(!on_time.bound.deadline_exceeded);
    assert!(on_time.bound.deadline_payload_absent);
    assert!(on_time.bound.deadline_pipe_closed);
    assert!(on_time.bound.deadline_survivors.is_empty());
    assert!(on_time.payload_gone);
    assert_eq!(on_time.quiescence.retained_pipe, RetainedPipeState::Closed);
    assert!(on_time.quiescence.allows_cleanup_release());

    // Cleared within bound, but post-quiet corroboration sees a new survivor.
    let mut post_calls = 0usize;
    let post_fail = verify_teardown_with_clock(
        &scratch,
        window,
        || Duration::from_millis(500),
        |_| {},
        || {
            post_calls += 1;
            Ok(intact_poll_sample(if post_calls == 1 {
                Vec::new()
            } else {
                vec![survivor.clone()]
            }))
        },
        || (true, false),
    )
    .expect("post-quiet survivor");
    assert!(!post_fail.bound.deadline_exceeded);
    assert_eq!(post_fail.observed_survivors, vec![survivor]);
    assert!(!post_fail.quiescence.allows_cleanup_release());

    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn identities_deduplicate_by_pid_and_start_time_catching_pid_reuse() {
    let scratch = unique_scratch("pid-reuse-dedupe");
    let payload_dir = scratch.join("payload");
    fs::create_dir_all(&payload_dir).expect("create payload dir");

    let child = spawn_sleeper();
    let reused_pid = child.0.as_ref().expect("child").id();
    let identities_path = payload_dir.join("identities");

    // Seed tracked with an earlier recorded descendant that exited and whose
    // PID was subsequently reused by `child` (different lstart).
    let old_ps = write_fixed_ps_script(&scratch, "Mon Jan  1 00:00:00 2020");
    let mut tracked = TrackedIdentities::new();
    fs::write(
        &identities_path,
        format!("first {reused_pid} {reused_pid}\n"),
    )
    .expect("write initial pid");
    retain_observed_identities_with(&scratch, &mut tracked, "kill", &old_ps);
    let old_entry = tracked.entries()[0].clone();

    // New descendant appends a new row for the reused PID; live_identities_matching_with
    // MUST retain the new `(pid, new_start_time)` in `tracked` and report it live.
    fs::write(
        &identities_path,
        format!("first {reused_pid} {reused_pid}\nsecond {reused_pid} {reused_pid}\n"),
    )
    .expect("append reused pid");
    let live = live_identities_matching_with(&scratch, &mut tracked, "kill", "ps");
    assert_eq!(
        tracked.entries().len(),
        2,
        "reused PID with new start_time must be retained alongside old entry: {tracked:?}"
    );
    assert_eq!(live.len(), 1, "new descendant with reused PID must be live");
    assert_eq!(live[0].identity.tag, "second");
    assert_eq!(live[0].identity.pid, reused_pid);
    assert!(live[0].start_time.is_some());
    assert_ne!(live[0].start_time, old_entry.start_time);

    // Truncating payload/identities must latch tamper and NOT lose the newly merged entry.
    assert!(!tracked.is_tampered());
    fs::write(&identities_path, "").expect("truncate identities");
    let live_after_truncate = live_identities_matching_with(&scratch, &mut tracked, "kill", "ps");
    assert!(tracked.is_tampered());
    assert_eq!(live_after_truncate, live);

    // Shared union helper deduplicates identical `(pid, start_time)` while
    // retaining distinct `(pid, start_time)` entries.
    let mut merged = Vec::new();
    merge_observed_identities(&mut merged, &[old_entry.clone(), live[0].clone()]);
    merge_observed_identities(&mut merged, &[live[0].clone()]);
    assert_eq!(merged.len(), 2);
    let combined = merge_teardown_survivors(&[old_entry], &live);
    assert_eq!(combined.len(), 2);

    drop(child);
    let _ = fs::remove_dir_all(&scratch);
}

/// Stage an executable test script via a reaped child writer and atomic rename
/// so this multi-threaded test process never holds a write fd on the script
/// inode (avoiding Linux `ETXTBSY` under concurrent `Command::new` tests).
fn write_test_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let staged = dir.join(format!(".{name}.staging"));
    write_via_child(&staged, body.as_bytes());
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o700)).expect("chmod test script");
    let script = dir.join(name);
    fs::rename(&staged, &script).expect("rename staged test script");
    script
}

fn write_fixed_ps_script(dir: &Path, lstart: &str) -> String {
    write_test_script(
        dir,
        "fixed-ps.sh",
        &format!("#!/bin/sh\necho \"{lstart}\"\n"),
    )
    .to_string_lossy()
    .to_string()
}

fn write_recording_kill_script(dir: &Path, kill_log: &Path) -> String {
    write_test_script(
        dir,
        "recording-kill.sh",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"-9\" ]; then echo \"$2\" >> \"{}\"; fi\nexec kill \"$@\"\n",
            kill_log.display()
        ),
    )
    .to_string_lossy()
    .to_string()
}

#[test]
fn kill_zero_fails_closed_on_signal_termination_eperm_and_unrecognized_errors() {
    assert_eq!(classify_kill_zero(Some(0), ""), PidProbeState::Alive);
    assert_eq!(
        classify_kill_zero(Some(1), "kill: 999999: No such process\n"),
        PidProbeState::Absent
    );
    assert_eq!(
        classify_kill_zero(Some(1), "kill: 1: Operation not permitted\n"),
        PidProbeState::Alive
    );
    assert_eq!(
        classify_kill_zero(Some(1), "kill: 1: Permission denied\n"),
        PidProbeState::Alive
    );
    assert_eq!(
        classify_kill_zero(Some(1), ""),
        PidProbeState::Indeterminate
    );
    assert_eq!(
        classify_kill_zero(Some(2), "usage: kill [-s sigspec] pid\n"),
        PidProbeState::Indeterminate
    );
    assert_eq!(classify_kill_zero(None, ""), PidProbeState::Indeterminate);

    let scratch = unique_scratch("kill-zero-fail-closed");
    let sig_script = write_test_script(&scratch, "sigkill-self.sh", "#!/bin/sh\nkill -9 $$\n");
    let eperm_script = write_test_script(
        &scratch,
        "eperm.sh",
        "#!/bin/sh\necho \"kill: $2: Operation not permitted\" >&2\nexit 1\n",
    );
    let esrch_script = write_test_script(
        &scratch,
        "esrch.sh",
        "#!/bin/sh\necho \"kill: $2: No such process\" >&2\nexit 1\n",
    );

    assert_eq!(
        probe_pid_with(&sig_script.to_string_lossy(), 12_345),
        PidProbeState::Indeterminate
    );
    assert!(
        pid_alive_with(&sig_script.to_string_lossy(), 12_345),
        "signal-terminated kill -0 must fail closed as alive"
    );

    assert_eq!(
        probe_pid_with(&eperm_script.to_string_lossy(), 12_345),
        PidProbeState::Alive
    );
    assert!(
        pid_alive_with(&eperm_script.to_string_lossy(), 12_345),
        "EPERM from kill -0 must fail closed as alive"
    );

    assert_eq!(
        probe_pid_with("false", 12_345),
        PidProbeState::Indeterminate
    );
    assert!(
        pid_alive_with("false", 12_345),
        "unrecognized nonzero kill -0 must fail closed as alive"
    );

    assert_eq!(
        probe_pid_with("/nonexistent-kill-binary-for-test", 12_345),
        PidProbeState::Indeterminate
    );
    assert!(pid_alive_with("/nonexistent-kill-binary-for-test", 12_345));

    assert_eq!(
        probe_pid_with(&esrch_script.to_string_lossy(), 12_345),
        PidProbeState::Absent
    );
    assert!(
        !pid_alive_with(&esrch_script.to_string_lossy(), 12_345),
        "explicit ESRCH No such process classifies as absent"
    );

    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn retained_pipe_drains_buffered_padding_before_declaring_writer_alive() {
    let scratch = unique_scratch("pipe-drain-padding");
    let fifo = create_fifo(&scratch, "payload.pipe");

    // Regression: writer emits marker + 400 padding bytes and closes before
    // assert_still_open(). Single 64-byte read would falsely report alive;
    // draining until EOF/WouldBlock must report premature EOF.
    let mut reader = RetainedPipeReader::open(&fifo).expect("open FIFO reader");
    let mut payload = b"retained-pipe-open\n".to_vec();
    payload.extend_from_slice(&[b'x'; 400]);
    write_and_close_fifo_via_child(&fifo, &payload);
    reader
        .wait_for_marker("retained-pipe-open", Duration::from_secs(1))
        .expect("marker delivered");
    let eof_err = reader
        .assert_still_open()
        .expect_err("closed writer with 400 buffered padding bytes must fail closed");
    assert!(
        eof_err.contains("EOF before teardown"),
        "expected premature EOF error, got: {eof_err}"
    );

    // Live writer that emits marker + 400 padding bytes and keeps write end open
    // must drain cleanly to WouldBlock and report open.
    let mut reader2 = RetainedPipeReader::open(&fifo).expect("reopen FIFO reader");
    let mut live_writer =
        open_fifo_writer(&fifo, Duration::from_secs(2)).expect("open live writer");
    let mut payload = b"retained-pipe-open\n".to_vec();
    payload.extend_from_slice(&[b'y'; 400]);
    live_writer
        .write_all(&payload)
        .expect("write marker + padding");
    live_writer.flush().expect("flush");
    reader2
        .wait_for_marker("retained-pipe-open", Duration::from_secs(1))
        .expect("marker delivered for live writer");
    reader2
        .assert_still_open()
        .expect("live writer holding FIFO open must succeed after draining padding");

    // Safety byte cap: a writer flooding past the drain cap must return Err.
    live_writer
        .write_all(&[b'z'; 512])
        .expect("write flood bytes");
    live_writer.flush().expect("flush flood");
    let cap_err = reader2
        .assert_still_open_with_cap(256)
        .expect_err("flooding past drain cap must fail closed");
    assert!(
        cap_err.contains("drain cap"),
        "expected drain cap error, got: {cap_err}"
    );

    drop(live_writer);
    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn final_label_verification_rechecks_both_payload_and_guard_labels() {
    let payload = "gui/501/org.brokkr.payload";
    let guard = "gui/501/org.brokkr.guard";

    // Both absent and payload stayed absent through teardown -> true, and BOTH queried.
    let mut queried = Vec::new();
    let ok = verify_final_labels_absent_with(true, payload, guard, |target| {
        queried.push(target.to_string());
        Ok(false)
    })
    .expect("both absent");
    assert!(ok);
    assert_eq!(queried, vec![payload.to_string(), guard.to_string()]);

    // Payload re-registered between pre-release check and guard exit -> false!
    let reregistered =
        verify_final_labels_absent_with(true, payload, guard, |target| Ok(target == payload))
            .expect("payload re-registered");
    assert!(!reregistered);

    // Guard still loaded -> false!
    let guard_loaded =
        verify_final_labels_absent_with(true, payload, guard, |target| Ok(target == guard))
            .expect("guard loaded");
    assert!(!guard_loaded);

    // Pre-release payload_gone was false even if both are absent now -> false!
    let pre_failed =
        verify_final_labels_absent_with(false, payload, guard, |_| Ok(false)).expect("pre failed");
    assert!(!pre_failed);

    // Query error on either label fails closed as Err.
    let err = verify_final_labels_absent_with(true, payload, guard, |target| {
        if target == payload {
            Err("launchctl failed".to_string())
        } else {
            Ok(false)
        }
    })
    .expect_err("query error must propagate");
    assert!(err.contains("launchctl failed"));
}

#[test]
fn kill_live_identities_skips_reaped_pids_and_refuses_pid_reuse() {
    let scratch = unique_scratch("safe-kill-guard");
    let kill_log = scratch.join("sigkill.log");
    let kill_bin = write_recording_kill_script(&scratch, &kill_log);

    let (mut child, pid, tracked_state) = seed_live_sleeper(&scratch, &kill_bin);
    let tracked = tracked_state.entries().to_vec();

    // Skipped PID (already-reaped direct child) must NOT receive SIGKILL.
    kill_live_identities_with(&tracked, &[pid], &kill_bin, "ps");
    assert!(
        !kill_log.exists(),
        "skip_pids must prevent sending SIGKILL to the PID"
    );

    // Mismatched start_time (PID reuse) must NOT receive SIGKILL.
    let reused = vec![ObservedIdentity {
        identity: tracked[0].identity.clone(),
        start_time: Some("Mon Jan  1 00:00:00 2020".to_string()),
    }];
    kill_live_identities_with(&reused, &[], &kill_bin, "ps");
    assert!(
        !kill_log.exists(),
        "mismatched start_time must prevent sending SIGKILL to a reused PID"
    );

    // Missing start_time must NOT receive SIGKILL.
    let unverified = vec![ObservedIdentity {
        identity: tracked[0].identity.clone(),
        start_time: None,
    }];
    kill_live_identities_with(&unverified, &[], &kill_bin, "ps");
    assert!(
        !kill_log.exists(),
        "missing start_time must prevent sending SIGKILL to an unverified PID"
    );

    // Matching `(pid, start_time)` DOES receive SIGKILL and terminates the child.
    kill_live_identities_with(&tracked, &[], &kill_bin, "ps");
    assert_eq!(
        fs::read_to_string(&kill_log)
            .expect("sigkill log written")
            .trim(),
        pid.to_string()
    );
    let status = child
        .0
        .as_mut()
        .expect("child")
        .wait()
        .expect("wait killed child");
    assert!(!status.success(), "matching live identity must be killed");

    let _ = fs::remove_dir_all(&scratch);
}

struct SeededIdentityFixture {
    scratch: PathBuf,
    identities_path: PathBuf,
    child: ChildReaper,
    pid: u32,
    kill_log: PathBuf,
    kill_bin: String,
    tracked: TrackedIdentities,
}

fn setup_seeded_identity_fixture(prefix: &str, tag: &str, lstart: &str) -> SeededIdentityFixture {
    let scratch = unique_scratch(prefix);
    let payload_dir = scratch.join("payload");
    fs::create_dir_all(&payload_dir).expect("create payload dir");
    let identities_path = payload_dir.join("identities");
    let child = spawn_sleeper();
    let pid = child.0.as_ref().expect("child").id();
    let old_ps = write_fixed_ps_script(&scratch, lstart);
    let kill_log = scratch.join("sigkill.log");
    let kill_bin = write_recording_kill_script(&scratch, &kill_log);

    let mut tracked = TrackedIdentities::new();
    fs::write(&identities_path, format!("{tag} {pid} {pid}\n")).expect("write initial row");
    retain_observed_identities_with(&scratch, &mut tracked, &kill_bin, &old_ps);
    assert_eq!(tracked.entries().len(), 1);
    assert_eq!(tracked.entries()[0].start_time.as_deref(), Some(lstart));

    SeededIdentityFixture {
        scratch,
        identities_path,
        child,
        pid,
        kill_log,
        kill_bin,
        tracked,
    }
}

#[test]
fn pid_reuse_row_with_ps_failure_at_ingestion_stays_live_after_ps_recovers_and_truncate() {
    let mut fx =
        setup_seeded_identity_fixture("pid-reuse-ps-failure", "first", "Mon Jan  1 00:00:00 2020");

    // Poll 2: a new PID-reuse row arrives while `ps` fails (`false` -> None).
    // The new unresolved `(pid, None)` observation MUST NOT be dropped just
    // because `tracked` already holds `(pid, Some(A))`.
    fs::write(
        &fx.identities_path,
        format!("first {0} {0}\nsecond {0} {0}\n", fx.pid),
    )
    .expect("append second row");
    retain_observed_identities_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, "false");
    assert_eq!(
        fx.tracked.entries().len(),
        2,
        "unresolved PID-reuse row must be retained alongside (pid, Some(A)): {:?}",
        fx.tracked
    );
    assert_eq!(fx.tracked.entries()[1].identity.tag, "second");
    assert_eq!(fx.tracked.entries()[1].start_time, None);

    // Truncate payload/identities, then let `ps` recover returning live start B.
    assert!(!fx.tracked.is_tampered());
    fs::write(&fx.identities_path, "").expect("truncate identities");
    let live = live_identities_matching_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, "ps");
    assert!(fx.tracked.is_tampered());
    assert_eq!(
        live,
        vec![ObservedIdentity {
            identity: RecordedIdentity {
                tag: "second".to_string(),
                pid: fx.pid,
                pgid: fx.pid,
            },
            start_time: None,
        }],
        "unresolved PID-reuse observation must report live (NOT dead) when ps recovers after truncation"
    );

    // Cleanup MUST NOT SIGKILL either mismatched `(pid, Some(A))` or unresolved `(pid, None)`.
    kill_live_identities_with(fx.tracked.entries(), &[], &fx.kill_bin, "ps");
    assert!(
        !fx.kill_log.exists(),
        "cleanup must never SIGKILL mismatched or unresolved start_time entries"
    );

    drop(fx.child);
    let _ = fs::remove_dir_all(&fx.scratch);
}

#[test]
fn stale_identities_row_never_adopts_reused_pid_start_time_or_sigkills_unrelated_process() {
    let mut fx =
        setup_seeded_identity_fixture("stale-row-no-restamp", "leaf", "Mon Jan  1 00:00:00 2020");

    // Leaf exited and an unrelated process now holds `pid` with real start time B,
    // while `payload/identities` remains UNCHANGED. Refresh + liveness + cleanup
    // MUST NOT re-stamp the stale row with B and MUST NOT SIGKILL `pid`.
    retain_observed_identities_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, "ps");
    assert_eq!(
        fx.tracked.entries().len(),
        1,
        "re-reading unchanged stale row must not adopt (pid, B): {:?}",
        fx.tracked
    );
    assert_eq!(
        fx.tracked.entries()[0].start_time.as_deref(),
        Some("Mon Jan  1 00:00:00 2020")
    );

    let live = live_identities_matching_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, "ps");
    assert!(
        live.is_empty(),
        "unrelated process with start B must not count as live survivor for stale row A: {live:?}"
    );
    assert_eq!(fx.tracked.entries().len(), 1);

    kill_live_identities_with(fx.tracked.entries(), &[], &fx.kill_bin, "ps");
    assert!(
        !fx.kill_log.exists(),
        "cleanup must NOT send SIGKILL to unrelated process occupying stale row's PID"
    );
    assert!(
        fx.child
            .0
            .as_mut()
            .expect("unrelated child")
            .try_wait()
            .expect("try_wait unrelated")
            .is_none(),
        "unrelated process must remain alive"
    );

    drop(fx.child);
    let _ = fs::remove_dir_all(&fx.scratch);
}

#[test]
fn retained_pipe_poll_eof_reprobes_fifo_when_new_writer_reopens() {
    let scratch = unique_scratch("pipe-eof-no-cache");
    let fifo = scratch.join("reopen.pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("spawn mkfifo")
            .success(),
        "mkfifo failed"
    );
    let mut reader = RetainedPipeReader::open(&fifo).expect("open FIFO reader");

    // Writer 1 writes the marker and closes -> poll_eof() observes true.
    write_and_close_fifo_via_child(&fifo, b"retained-pipe-open\n");
    reader
        .wait_for_marker("retained-pipe-open", Duration::from_secs(1))
        .expect("marker delivered");
    assert!(
        reader.poll_eof().expect("poll eof after writer 1 closes"),
        "FIFO must report EOF once writer 1 closes"
    );

    // Writer 2 reopens the FIFO during the quiet window and holds it open ->
    // poll_eof() MUST re-probe the fd and return false (NOT cached true).
    let mut second = open_fifo_writer(&fifo, Duration::from_secs(2)).expect("open writer 2");
    assert!(
        !reader
            .poll_eof()
            .expect("poll eof while writer 2 holds FIFO open"),
        "FIFO must return false when a new writer reopens and holds the write end open"
    );
    second
        .write_all(b"quiet-window-activity\n")
        .expect("write bytes from writer 2");
    second.flush().expect("flush writer 2");
    assert!(
        !reader
            .poll_eof()
            .expect("poll eof while writer 2 writes and stays open"),
        "FIFO must drain new writer bytes and still return false while writer 2 stays open"
    );

    // Once writer 2 closes, poll_eof() returns true again (allowing any
    // concurrent sibling fork/exec to close an inherited O_CLOEXEC fd).
    drop(second);
    assert!(
        wait_for_pipe_eof(&mut reader, Duration::from_secs(1))
            .expect("poll eof after writer 2 closes"),
        "FIFO must report EOF again once writer 2 closes"
    );

    let _ = fs::remove_dir_all(&scratch);
}

fn assert_tampered_teardown_blocks_release_and_sigkill(
    fx: &mut SeededIdentityFixture,
    expected_entries: usize,
) {
    fs::create_dir_all(fx.scratch.join("guard")).expect("guard dir");
    let clock = Cell::new(Duration::ZERO);
    let verification = verify_teardown_with_clock(
        &fx.scratch,
        TeardownWindow {
            timeout: Duration::from_secs(5),
            poll: Duration::from_secs(6),
        },
        || clock.get(),
        |step| clock.set(clock.get() + step),
        || {
            let survivors =
                live_identities_matching_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, "ps");
            Ok(TeardownPollSample {
                survivors,
                payload_absent: true,
                pipe_closed: true,
                identity_log: fx.tracked.identity_log_state(),
            })
        },
        || (true, false),
    )
    .expect("teardown verification");

    assert!(fx.tracked.is_tampered(), "tamper flag must be latched");
    assert_eq!(fx.tracked.identity_log_state(), IdentityLogState::Tampered);
    assert_eq!(
        fx.tracked.entries().len(),
        expected_entries,
        "post-tamper rows must never be adopted into tracked cleanup entries: {:?}",
        fx.tracked
    );
    assert_eq!(
        verification.quiescence.identity_log,
        IdentityLogState::Tampered
    );
    assert!(!verification.quiescence.allows_cleanup_release());

    let mut events = pre_teardown_events();
    let outcome = drive_teardown_lifecycle(&mut events, verification.quiescence, || {
        panic!("private state release must never be authorized after identity log tampering")
    })
    .expect("drive teardown");
    assert!(!outcome.release_authorized);
    assert!(!outcome.cleanup_after_quiescence);

    kill_live_identities_with(fx.tracked.entries(), &[], &fx.kill_bin, "ps");
    assert!(
        !fx.kill_log.exists(),
        "cleanup must send zero SIGKILLs to reused/unrelated PID after tampering"
    );
    assert!(
        fx.child
            .0
            .as_mut()
            .expect("child")
            .try_wait()
            .expect("try_wait child")
            .is_none(),
        "process occupying reused PID must remain alive"
    );
}

#[test]
fn in_place_mutation_of_earlier_identity_row_fails_closed_without_sigkill() {
    let mut fx =
        setup_seeded_identity_fixture("tamper-scenario-a", "root", "Mon Jan  1 00:00:00 2020");
    let old_ps = write_fixed_ps_script(&fx.scratch, "Mon Jan  1 00:00:00 2020");
    let pid = fx.pid;
    // Start with two untampered rows: `root 10 10` and `leaf <pid> <pid>` at start A.
    fx.tracked = TrackedIdentities::new();
    fs::write(
        &fx.identities_path,
        format!("root 10 10\nleaf {pid} {pid}\n"),
    )
    .expect("write two rows");
    retain_observed_identities_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, &old_ps);
    assert!(!fx.tracked.is_tampered());
    assert_eq!(fx.tracked.entries().len(), 2);

    // Mutate row 0's tag in place while `pid` now has a different live start B.
    fs::write(
        &fx.identities_path,
        format!("evil 10 10\nleaf {pid} {pid}\n"),
    )
    .expect("mutate row 0 in place");
    assert_tampered_teardown_blocks_release_and_sigkill(&mut fx, 2);

    drop(fx.child);
    let _ = fs::remove_dir_all(&fx.scratch);
}

#[test]
fn truncate_and_rewrite_identical_row_fails_closed_without_sigkill() {
    // Sub-variant 1: 4-field helper birth token changed on same inode / same mtime tick.
    let mut tok_fx = setup_seeded_identity_fixture(
        "tamper-scenario-b-token",
        "leaf",
        "Mon Jan  1 00:00:00 2020",
    );
    let old_ps = write_fixed_ps_script(&tok_fx.scratch, "Mon Jan  1 00:00:00 2020");
    tok_fx.tracked = TrackedIdentities::new();
    fs::write(
        &tok_fx.identities_path,
        format!("leaf {0} {0} tok-birth-1\n", tok_fx.pid),
    )
    .expect("write row with tok-1");
    retain_observed_identities_with(
        &tok_fx.scratch,
        &mut tok_fx.tracked,
        &tok_fx.kill_bin,
        &old_ps,
    );
    assert!(!tok_fx.tracked.is_tampered());
    fs::write(
        &tok_fx.identities_path,
        format!("leaf {0} {0} tok-birth-2\n", tok_fx.pid),
    )
    .expect("truncate and rewrite with tok-2");
    assert_tampered_teardown_blocks_release_and_sigkill(&mut tok_fx, 1);
    drop(tok_fx.child);
    let _ = fs::remove_dir_all(&tok_fx.scratch);

    // Sub-variant 2: identical 3-field row on a replaced inode (atomic rename).
    let mut ino_fx = setup_seeded_identity_fixture(
        "tamper-scenario-b-inode",
        "leaf",
        "Mon Jan  1 00:00:00 2020",
    );
    let before_ino = fs::metadata(&ino_fx.identities_path)
        .expect("stat before")
        .ino();
    let replacement = ino_fx.scratch.join("payload/identities.new");
    fs::write(&replacement, format!("leaf {0} {0}\n", ino_fx.pid)).expect("write replacement");
    fs::rename(&replacement, &ino_fx.identities_path).expect("rename replacement");
    let after_ino = fs::metadata(&ino_fx.identities_path)
        .expect("stat after")
        .ino();
    assert_ne!(before_ino, after_ino, "rename must produce a new inode");
    assert_tampered_teardown_blocks_release_and_sigkill(&mut ino_fx, 1);
    drop(ino_fx.child);
    let _ = fs::remove_dir_all(&ino_fx.scratch);

    // Sub-variant 3: identical 3-field row truncated in place with mtime advance.
    let mut mtime_fx = setup_seeded_identity_fixture(
        "tamper-scenario-b-mtime",
        "leaf",
        "Mon Jan  1 00:00:00 2020",
    );
    fs::write(
        &mtime_fx.identities_path,
        format!("leaf {0} {0}\n", mtime_fx.pid),
    )
    .expect("rewrite identical 3-field row");
    let bumped = std::time::SystemTime::now() + Duration::from_secs(2);
    fs::OpenOptions::new()
        .write(true)
        .open(&mtime_fx.identities_path)
        .expect("open for set_modified")
        .set_modified(bumped)
        .expect("advance mtime");
    assert_tampered_teardown_blocks_release_and_sigkill(&mut mtime_fx, 1);
    drop(mtime_fx.child);
    let _ = fs::remove_dir_all(&mtime_fx.scratch);
}

#[test]
fn delete_poll_then_recreate_identity_row_stays_tampered_without_sigkill() {
    let mut fx = setup_seeded_identity_fixture(
        "tamper-l1-delete-recreate",
        "leaf",
        "Mon Jan  1 00:00:00 2020",
    );

    // Delete file and observe NotFound on poll -> sticky tamper, never clears prefix.
    fs::remove_file(&fx.identities_path).expect("remove identities");
    retain_observed_identities_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, "ps");
    assert!(fx.tracked.is_tampered());
    assert_eq!(fx.tracked.entries().len(), 1);

    // Recreate identical row while PID now holds start B -> must NOT adopt (pid, B).
    fs::write(&fx.identities_path, format!("leaf {0} {0}\n", fx.pid)).expect("recreate identities");
    assert_tampered_teardown_blocks_release_and_sigkill(&mut fx, 1);

    drop(fx.child);
    let _ = fs::remove_dir_all(&fx.scratch);
}

#[test]
fn append_only_identical_pid_reuse_row_tracks_both_without_tamper() {
    let mut fx =
        setup_seeded_identity_fixture("append-only-pid-reuse", "leaf", "Mon Jan  1 00:00:00 2020");

    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&fx.identities_path)
        .expect("open for append");
    writeln!(file, "leaf {0} {0}", fx.pid).expect("append identical 3-field row");
    drop(file);

    let live = live_identities_matching_with(&fx.scratch, &mut fx.tracked, &fx.kill_bin, "ps");
    assert!(!fx.tracked.is_tampered());
    assert_eq!(fx.tracked.entries().len(), 2);
    assert_eq!(
        fx.tracked.entries()[0].start_time.as_deref(),
        Some("Mon Jan  1 00:00:00 2020")
    );
    assert!(fx.tracked.entries()[1].start_time.is_some());
    assert_ne!(
        fx.tracked.entries()[1].start_time,
        fx.tracked.entries()[0].start_time
    );
    assert_eq!(live, vec![fx.tracked.entries()[1].clone()]);

    drop(fx.child);
    let _ = fs::remove_dir_all(&fx.scratch);
}

#[test]
fn post_quiet_tamper_fifo_and_malformed_append_fail_closed() {
    // Post-quiet tampering after an on-time clear must still refuse cleanup release.
    let scratch = unique_scratch("post-quiet-tamper");
    fs::create_dir_all(scratch.join("payload")).expect("payload dir");
    fs::create_dir_all(scratch.join("guard")).expect("guard dir");
    let mut calls = 0usize;
    let verification = verify_teardown_with_clock(
        &scratch,
        TeardownWindow {
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(50),
        },
        || Duration::from_millis(100),
        |_| {},
        || {
            calls += 1;
            Ok(TeardownPollSample {
                survivors: Vec::new(),
                payload_absent: true,
                pipe_closed: true,
                identity_log: if calls == 1 {
                    IdentityLogState::Intact
                } else {
                    IdentityLogState::Tampered
                },
            })
        },
        || (true, false),
    )
    .expect("post-quiet tamper verification");
    assert_eq!(
        verification.quiescence.identity_log,
        IdentityLogState::Tampered
    );
    assert!(!verification.quiescence.allows_cleanup_release());

    // Replacing payload/identities with a FIFO must latch tamper without blocking.
    let fifo = scratch.join("payload/identities");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("spawn mkfifo")
        .success());
    let mut fifo_tracked = TrackedIdentities::new();
    retain_observed_identities_with(&scratch, &mut fifo_tracked, "kill", "ps");
    assert!(fifo_tracked.is_tampered());
    assert!(fifo_tracked.entries().is_empty());

    // Appending a malformed line must latch tamper without adopting that batch.
    fs::remove_file(&fifo).expect("remove fifo");
    let mut bad_tracked = TrackedIdentities::new();
    fs::write(&fifo, "leaf 10 10\n").expect("write initial row");
    retain_observed_identities_with(&scratch, &mut bad_tracked, "kill", "ps");
    assert!(!bad_tracked.is_tampered());
    let mut append = fs::OpenOptions::new()
        .append(true)
        .open(&fifo)
        .expect("open append");
    writeln!(append, "good 11 11\nbad 12 12 tok extra").expect("append malformed batch");
    drop(append);
    retain_observed_identities_with(&scratch, &mut bad_tracked, "kill", "ps");
    assert!(bad_tracked.is_tampered());
    assert_eq!(bad_tracked.entries().len(), 1);

    let _ = fs::remove_dir_all(&scratch);
}
