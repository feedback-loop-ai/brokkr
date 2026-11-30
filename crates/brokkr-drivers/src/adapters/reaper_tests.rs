//! The driver's reaper (#1133) held to the real exec driver: this test
//! binary, rerun filtered to the calling test, made a subreaper as the
//! engine's `detach` makes one, serving a driver over its stdio. The process
//! layer names no driver (decision 0129 ruling 8), so the cases that serve
//! one live here, beside the process layer's own reaper suite.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use brokkr_protocol::test_support;
use rustix::process::Pid;
use serde_json::json;

use super::AdapterKind;
use crate::{Body, Message, ResultStatus};

// The bounded wait, shared with the process layer's reaper suite.
#[path = "../../../../tests/support/until.rs"]
mod wait;
use wait::{until, PATIENCE};

/// Set in a rerun: the driver's command template, as JSON.
const DRIVING: &str = "BROKKR_TEST_REAPER_DRIVER";

fn exec(extra: Vec<String>) {
    super::serve(AdapterKind::Exec, extra, || Ok(())).unwrap();
}

/// The driver this binary serves when it is rerun with [`DRIVING`] set, and
/// nothing otherwise.
fn served() -> bool {
    let Some(extra) = std::env::var_os(DRIVING) else {
        return false;
    };
    exec(serde_json::from_str(extra.to_str().unwrap()).unwrap());
    true
}

/// Whether `test` runs its body elsewhere: as the driver of a rerun, or
/// in an engine of its own, where no other test's engine reads its
/// driver, which leads a session of its own, as a stray to end.
fn elsewhere(test: &str) -> bool {
    served() || !crate::process::in_its_own_engine(test)
}

/// A driver: this binary rerun as `test`, a subreaper leading a session
/// of its own, serving `script` as its harness in `dir`.
struct Driver {
    child: Child,
    results: Receiver<Message>,
    dir: tempfile::TempDir,
}

impl Driver {
    fn new(test: &str, script: &str) -> Driver {
        let dir = tempfile::tempdir().unwrap();
        let extra = json!(["sh", "-c", script, "{prompt_file}"]);
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", test, "--test-threads=1", "--quiet"])
            .env(DRIVING, extra.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        test_support::detached(&mut command);
        let mut child = command.spawn().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (send, results) = mpsc::channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                if let Ok(message) = serde_json::from_str::<Message>(&line) {
                    let _ = send.send(message);
                }
            }
        });
        Driver {
            child,
            results,
            dir,
        }
    }

    fn pid(&self) -> i32 {
        Pid::from_child(&self.child).as_raw_pid()
    }

    /// Send one start.
    fn start(&mut self) {
        let dir = self.dir.path();
        let start = json!({"type": "start", "effect_id": "effect", "attempt_id": "attempt",
            "input": {"feature": "feature", "phase": "work", "workdir": dir,
                "result_path": dir.join("result.json"), "allowed_results": ["complete"]}});
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{start}").unwrap();
    }

    /// The status and error of the next result the driver sends.
    fn result(&self) -> (ResultStatus, Option<String>) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = self.results.recv_timeout(left).expect("a result in time");
            if let Body::Result { status, error, .. } = message.body {
                return (status, error);
            }
        }
    }

    /// The harness's pid, once it has written it to `harness.pid`.
    fn harness(&self) -> i32 {
        let path = self.dir.path().join("harness.pid");
        let read = until(|| {
            let text = std::fs::read_to_string(&path).ok()?;
            text.trim().parse().ok()
        });
        read.expect("the harness writes its pid in time")
    }

    /// The driver's children other than `harness`, and whether `harness`
    /// still runs among them.
    fn adopted(&self, harness: i32) -> Option<(usize, bool)> {
        let rows = test_support::children_of(self.pid())?;
        let runs = rows.iter().any(|&(pid, zombie)| pid == harness && !zombie);
        let adopted = rows.iter().filter(|&&(pid, _)| pid != harness).count();
        Some((adopted, runs))
    }
}

impl Driver {
    /// Close the driver's stdin, and see it exit as a passing test, so the
    /// rerun's own report stands.
    fn finish(mut self) {
        drop(self.child.stdin.take());
        let status = until(|| self.child.try_wait().unwrap());
        assert!(status.is_some_and(|status| status.success()), "{status:?}");
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let _ = self.child.kill();
        // Bounded: a wait that fails has nothing left to wait for.
        let _ = until(|| match self.child.try_wait() {
            Ok(None) => None,
            _ => Some(()),
        });
    }
}

/// A harness that orphans `orphans` before it writes its pid, then runs
/// until `done` appears, for [`PATIENCE`] at most, and exits 7.
fn orphaning(orphans: &str) -> String {
    format!(
        "{orphans}; echo $$ > harness.pid; i=0; \
         while [ ! -e done ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done; exit 7"
    )
}

/// While the harness runs, every orphan the exec driver adopted from its
/// tree is reaped; the harness's own exit is reported as before. Each
/// orphan writes its pid to `orphans`, and its subshell has exited before
/// the harness writes its own: all `count` are the driver's by then. Each
/// is first seen among the driver's children, running or a zombie, so no
/// orphan the driver never adopted passes for one it reaped; `adopted`
/// appears once it is.
fn adopted_orphans_are_reaped(test: &str, orphans: &str, count: usize) {
    if elsewhere(test) {
        return;
    }
    let mut driver = Driver::new(test, &orphaning(orphans));
    driver.start();
    let harness = driver.harness();
    let recorded = std::fs::read_to_string(driver.dir.path().join("orphans")).unwrap();
    let recorded: BTreeSet<i32> = recorded.lines().map(|pid| pid.parse().unwrap()).collect();
    assert_eq!(recorded.len(), count, "{recorded:?}");
    let children = || {
        let rows = test_support::children_of(driver.pid()).unwrap();
        rows.iter().map(|&(pid, _)| pid).collect::<BTreeSet<i32>>()
    };
    let adopted = until(|| children().is_superset(&recorded).then_some(()));
    let strays = || {
        recorded
            .difference(&children())
            .copied()
            .collect::<Vec<_>>()
    };
    let unadopted = "orphans the driver did not adopt";
    assert_eq!(adopted, Some(()), "{unadopted}: {:?}", strays());
    std::fs::write(driver.dir.path().join("adopted"), "").unwrap();
    let cleared = until(|| driver.adopted(harness).filter(|&(adopted, _)| adopted == 0));
    assert_eq!(
        cleared,
        Some((0, true)),
        "an adopted orphan is left a zombie"
    );
    std::fs::write(driver.dir.path().join("done"), "").unwrap();
    let exited = (ResultStatus::Failed, Some("agent CLI exited 7".to_string()));
    assert_eq!(driver.result(), exited);
    driver.finish();
}

/// The orphan runs until it is seen adopted, for the suite's patience at
/// most, so no stall of the test's reads lets the reaper clear it first.
#[test]
fn a_driver_reaps_the_orphan_its_harness_leaves_while_the_harness_runs() {
    adopted_orphans_are_reaped(
        "adapters::reaper_tests::a_driver_reaps_the_orphan_its_harness_leaves_while_the_harness_runs",
        "(i=0; while [ ! -e adopted ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done \
         </dev/null >/dev/null 2>&1 & echo $! >> orphans)",
        1,
    );
}

/// Each orphan sleeps 15 s, well past the 200 forks on a loaded host, so
/// all are seen adopted.
#[test]
fn a_driver_reaps_every_one_of_many_adopted_orphans() {
    adopted_orphans_are_reaped(
        "adapters::reaper_tests::a_driver_reaps_every_one_of_many_adopted_orphans",
        "i=0; while [ $i -lt 200 ]; do \
         (sleep 15 </dev/null >/dev/null 2>&1 & echo $! >> orphans); i=$((i+1)); done",
        200,
    );
}

/// A harness that exits at once under the exec driver is reaped by its own
/// handle, never by the reaper: each start reports its exit, with no
/// `ECHILD`. The first two leave an orphan holding the harness's stdio for
/// 2.5 s, so the driver reaps the harness only that late, and its zombie
/// stands across sweeps.
#[test]
fn a_harness_that_exits_at_once_is_left_to_its_handle() {
    const TEST: &str = "adapters::reaper_tests::a_harness_that_exits_at_once_is_left_to_its_handle";
    if elsewhere(TEST) {
        return;
    }
    let script = "n=$(cat runs 2>/dev/null || echo 0); echo $((n+1)) > runs; \
        if [ $n -lt 2 ]; then (sleep 2.5 &); fi; exit 3";
    let mut driver = Driver::new(TEST, script);
    let exited = (ResultStatus::Failed, Some("agent CLI exited 3".to_string()));
    for _ in 0..20 {
        driver.start();
        assert_eq!(driver.result(), exited);
    }
    driver.finish();
}
