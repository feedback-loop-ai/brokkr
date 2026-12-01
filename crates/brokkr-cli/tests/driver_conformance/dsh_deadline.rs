//! The DSH deadline kill at the runtime's own watchdog, held apart from the
//! other conformance cases because a slow start retries it (#1484).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use brokkr_protocol::process::{DriverProcess, SpawnEnv};
use brokkr_protocol::AttemptOutcome;

use super::{DshFixture, DshPath, DSH_PIN};

/// The deadlines a try runs under, in seconds; each doubles the one before
/// (#1484). A start that reaches its launch inside the first runs once.
const DEADLINES: [u64; 3] = [12, 24, 48];

/// What one try saw once its deadline killed it.
struct Try {
    deadline: u64,
    elapsed: Duration,
    launches: usize,
    probes: usize,
}

impl Try {
    /// The words a try that never reached its launch is named in.
    fn named(&self) -> String {
        format!(
            "the {}s deadline killed the start after {:?}, before its launch, with {} probe(s) \
             recorded",
            self.deadline, self.elapsed, self.probes
        )
    }
}

/// 8.10's deadline case at the seam that actually owns termination: the
/// runtime's own watchdog, killing the real built DSH driver's process
/// tree while its launch rows are still held.
///
/// Design D7 adopts no asynchronous cancel protocol — `serve_io` invokes
/// synchronously and the watchdog owns process termination — so this IS
/// what cancelling or timing out a running DSH seat does to it. The shim
/// answers the version probe, records its launch, and then `exec`s a
/// stall, so the deadline expires with the driver mid-invocation and its
/// pre-session rows still buffered (decision 0053).
///
/// What must survive: the attempt is a determinate deadline failure and
/// says so on the report rather than only in its prose, NOTHING the
/// driver was holding is flushed as a fabricated launch row, locator or
/// `root_session`, and exactly one child was ever launched — the adapter
/// spends no cold replacement on a killed attempt.
///
/// A try whose start never reached its launch would measure a start that
/// never got that far, not a held launch, so it is retried with a longer
/// deadline (#1484).
///
/// The adapter-side half — the stream-json launch hold itself never
/// releasing under a timer-driven kill — is proved in `brokkr-protocol`'s
/// `a_dsh_deadline_kill_inside_the_open_launch_hold_fabricates_nothing`,
/// because the qualified route is reachable only over an injected
/// composite and no test here installs a provider.
#[test]
fn a_dsh_deadline_kill_flushes_no_held_launch_row_and_starts_no_replacement() {
    let mut short = Vec::new();
    for deadline in DEADLINES {
        let seen = deadline_try(deadline);
        if seen.launches == 0 {
            eprintln!("{}", seen.named());
            short.push(seen.named());
            continue;
        }
        // The driver really did reach the provider before it was killed, so
        // the absences `deadline_try` asserted measure a held launch and
        // not a start that never got that far.
        assert_eq!(
            seen.launches, 1,
            "exactly one child was launched, and no replacement followed it"
        );
        assert_eq!(seen.probes, 1, "one version probe");
        return;
    }
    panic!("no try reached its launch: {}", short.join("; "));
}

/// One try under `deadline` seconds over a fresh stalling fixture, asserting
/// what holds whether or not its start reached the launch.
fn deadline_try(deadline: u64) -> Try {
    let fixture = DshFixture::stalling();
    let env: BTreeMap<String, String> = [
        ("PATH", "/usr/bin:/bin"),
        ("HOME", fixture.operator_home.to_str().unwrap()),
        ("DSH_HOME", fixture.dsh_home.to_str().unwrap()),
        ("TMPDIR", fixture.staging.to_str().unwrap()),
        ("BROKKR_DSH_BIN", fixture.binary.to_str().unwrap()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect();
    let command = crate::built_argv!(["driver", "dsh", "--", "--model", DSH_PIN]);
    // Long enough that the probe, the composite read and the staging all
    // complete first (4 s was not, on a loaded macOS runner), so the kill
    // lands on the stalled child and not on the planner.
    let limit = Duration::from_secs(deadline);
    let started = Instant::now();
    let report = DriverProcess::spawn(
        &command,
        &fixture.workdir,
        Some(limit),
        &SpawnEnv::Exactly(env),
    )
    .unwrap()
    .run_attempt(
        "test",
        "fx",
        "a1",
        "intake",
        fixture.start_input(DshPath::EnabledCold, None),
        |_| {},
    );
    let elapsed = started.elapsed();

    assert_eq!(
        report.outcome,
        AttemptOutcome::Indeterminate {
            reason: format!(
                "attempt exceeded its {deadline}s deadline and was killed; its process tree is \
                 gone, and what it did is unknown"
            )
        }
    );
    assert!(
        report.deadline_killed,
        "the watchdog's kill is on the report, not only in its prose"
    );
    assert!(
        elapsed < limit + Duration::from_secs(20),
        "the kill unblocks the harness inside the deadline and a bounded \
         margin, took {elapsed:?}"
    );
    let launches = fixture.launches().len();
    assert!(
        launches <= 1,
        "at most one child was launched, and no replacement followed it: {launches}"
    );
    // And nothing it was holding escaped: decision 0053 buffers the
    // pre-session rows until the first turn, the stalled child produced
    // none, and a deadline kill does not flush them.
    assert!(!report.accepted, "the killed attempt never accepted");
    assert!(
        report.checkpoints.is_empty(),
        "no launch row, no root_session and no transcript locator were \
         fabricated out of a killed attempt: {:?}",
        report.checkpoints
    );
    Try {
        deadline,
        elapsed,
        launches,
        probes: fixture.probes().len(),
    }
}
