//! Bounds tests for `crate::reaped`'s pid fixture, split from `sweep/tests.rs`
//! to stay within the 2,000-line test file ceiling (decision 0071 ruling 4).

use std::os::unix::process::ExitStatusExt;
use std::process::Command;

/// The patience the fixture's own tests give it: under twice `REAP_GRACE`,
/// so the grace it keeps back is half of it, and a fresh `REAP_GRACE`
/// after the stop would overrun it.
const FIXTURE_PATIENCE: std::time::Duration = std::time::Duration::from_secs(1);

/// A child that never exits on its own.
fn never_exits() -> Command {
    let mut never_exits = Command::new("sleep");
    never_exits.arg("600").stdout(std::process::Stdio::null());
    never_exits.stderr(std::process::Stdio::null());
    never_exits
}

/// What the fixture gave back for a child that never exits, stopped by
/// `stop`, and how long it took.
fn overdue_after(
    stop: impl FnOnce(&mut std::process::Child),
) -> (std::time::Duration, crate::reaped::Overdue) {
    let started = std::time::Instant::now();
    let overdue = crate::reaped::reaped_with(&mut never_exits(), FIXTURE_PATIENCE, stop)
        .err()
        .unwrap();
    (started.elapsed(), overdue)
}

/// The words the fixture's entry point fails with on a child that never
/// exits, stopped by `stop`; that child's pid; and how long the entry point
/// took to fail.
fn entry_failed_after(
    stop: impl FnOnce(&mut std::process::Child),
) -> (String, u32, std::time::Duration) {
    let pid = std::cell::Cell::new(0);
    let started = std::time::Instant::now();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::reaped::pid_within(&mut never_exits(), FIXTURE_PATIENCE, |child| {
            pid.set(child.id());
            stop(child)
        })
    }));
    let elapsed = started.elapsed();
    let words = *panicked.err().unwrap().downcast::<String>().unwrap();
    (words, pid.get(), elapsed)
}

/// The reaped-pid fixture is bounded by its one patience: a child that never
/// exits is killed with the grace kept back, reaped, and given back as
/// stopped before that patience runs out rather than hang; the entry point
/// fails as soon, with the fixture's words for it.
#[test]
fn the_reaped_pid_fixture_fails_within_its_patience_on_a_child_that_never_exits() {
    use crate::reaped::{kill, OverdueOutcome};
    let (elapsed, overdue) = overdue_after(kill);
    let status = match &overdue.outcome {
        OverdueOutcome::Stopped(status) => *status,
        OverdueOutcome::Unreaped(_) => panic!("{overdue}"),
    };
    let (words, pid, failed_after) = entry_failed_after(kill);

    assert!(elapsed < FIXTURE_PATIENCE, "{elapsed:?}");
    assert_eq!(status.signal(), Some(SIGKILL));
    assert!(failed_after < FIXTURE_PATIENCE, "{failed_after:?}");
    assert_eq!(
        words,
        format!(
            "the fixture's child {pid} did not exit within 1s; it was stopped, and ended {status}"
        )
    );
}

/// The reap after the stop shares that patience, and so does the entry
/// point's failure: a child the stop leaves alive is given back unreaped by
/// the patience's end, and the entry point fails on it with no fresh grace,
/// sends it SIGKILL, and leaves it reaped rather than a zombie.
#[test]
fn the_reaped_pid_fixture_fails_within_its_patience_on_a_child_its_stop_leaves_alive() {
    use crate::reaped::{OverdueOutcome, REAP_GRACE};
    let (elapsed, overdue) = overdue_after(|_| {});
    let OverdueOutcome::Unreaped(mut child) = overdue.outcome else {
        panic!("a child the stop left alive was given back reaped")
    };
    child.kill().unwrap();
    let killed = child.id();
    let reaped = crate::reaped::exited_before(
        &mut child,
        std::time::Instant::now() + crate::reaped::PATIENCE,
    );
    assert!(
        reaped.is_some(),
        "the given-back child {killed} was not reaped within PATIENCE of its kill"
    );
    let (words, pid, failed_after) = entry_failed_after(|_| {});
    let gone = gone_before(pid, std::time::Instant::now() + REAP_GRACE);

    let slack = std::time::Duration::from_millis(100);
    assert!(elapsed < FIXTURE_PATIENCE + slack, "{elapsed:?}");
    assert!(failed_after < FIXTURE_PATIENCE + slack, "{failed_after:?}");
    assert_eq!(
        words,
        format!(
            "the fixture's child {pid} did not exit within 1s; it was stopped but not reaped within it"
        )
    );
    assert!(gone, "the fixture's child {pid} was left unreaped");
}

/// A child its stop lets end by itself is given back stopped, and the
/// fixture says it ended by itself rather than that the stop ended it: here
/// the stop closes the stdin the child reads, so it exits with a code.
#[test]
fn the_reaped_pid_fixture_says_a_child_ended_by_itself_when_no_signal_ended_it() {
    use crate::reaped::OverdueOutcome;
    let mut reads = Command::new("sh");
    reads.args(["-c", "read -r line"]);
    reads.stdin(std::process::Stdio::piped());
    let overdue = crate::reaped::reaped_with(&mut reads, FIXTURE_PATIENCE, |child| {
        drop(child.stdin.take())
    })
    .err()
    .unwrap();
    let OverdueOutcome::Stopped(status) = overdue.outcome else {
        panic!("{overdue}")
    };

    assert_eq!(status.signal(), None, "{status}");
    assert_eq!(
        overdue.to_string(),
        format!(
            "the fixture's child {} did not exit within 1s; it was sent its stop, but ended by itself: {status}",
            overdue.pid
        )
    );
}

/// A status is the fixture's only when a poll begun before the deadline
/// collected it: a child that has ended, still unreaped, is not reported as
/// reaped by a deadline already past, and the next bounded poll reaps it.
#[test]
fn the_reaped_pid_fixture_reports_no_reap_that_a_poll_after_its_deadline_collected() {
    let mut child = Command::new("true").spawn().unwrap();
    let pid = rustix::process::Pid::from_raw(i32::try_from(child.id()).unwrap()).unwrap();
    assert!(
        ended_unreaped_before(pid, std::time::Instant::now() + crate::reaped::PATIENCE),
        "the fixture's child {pid:?} did not end within PATIENCE"
    );

    let past = std::time::Instant::now();
    assert_eq!(crate::reaped::exited_before(&mut child, past), None);
    let reaped = crate::reaped::exited_before(
        &mut child,
        std::time::Instant::now() + crate::reaped::PATIENCE,
    );
    assert!(reaped.is_some_and(|status| status.success()), "{reaped:?}");
}

/// Has `pid`, a child of this process, ended by `deadline`? Observed with
/// `WNOWAIT`, so it stays unreaped for the caller.
fn ended_unreaped_before(pid: rustix::process::Pid, deadline: std::time::Instant) -> bool {
    use rustix::process::{waitid, WaitId, WaitIdOptions};
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    loop {
        let ended = matches!(waitid(WaitId::Pid(pid), options), Ok(Some(_)));
        if ended || std::time::Instant::now() >= deadline {
            return ended;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Is `pid` gone, reaped and no zombie, by `deadline`?
fn gone_before(pid: u32, deadline: std::time::Instant) -> bool {
    let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
    loop {
        let gone = rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH);
        if gone || std::time::Instant::now() >= deadline {
            return gone;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The signal number of SIGKILL on both supported hosts.
const SIGKILL: i32 = 9;
