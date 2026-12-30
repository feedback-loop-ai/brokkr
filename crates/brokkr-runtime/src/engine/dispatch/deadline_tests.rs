//! Decision 0104 ruling 2: which attempt the shared-local floor reaches.
//! Each test plants the host file and the attempt's sealed routes, reads
//! the deadline, and — for the words — drives one fake driver past it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use brokkr_core::envelope::EventType;
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use serde_json::json;

use super::super::{DriverRun, Selection};
use super::deadline::{Cause, Deadline};
use crate::agents::Candidate;
use crate::bundle::{Invocation, Limits, SeatBody, SeatClass, SiteFacts};
use crate::capabilities::manifest::{ModelPins, Served};
use crate::engine::tests::git_helpers::git_candidate;
use crate::engine::tests::{bundle, templated};
use crate::engine::Engine;

fn link(provider: &str, model: &str) -> Candidate {
    Candidate::test_stub("worker", provider, model, None, vec!["unused".into()])
}

fn served(route: Option<&str>) -> ModelPins {
    ModelPins::Read(vec![Served {
        id: "concrete".into(),
        route: route.map(str::to_string),
    }])
}

fn facts(chain: Vec<Candidate>, pins: Vec<ModelPins>) -> SiteFacts {
    SiteFacts {
        chain,
        pins,
        ..Default::default()
    }
}

fn selected(entries: &[(Option<&str>, Candidate)]) -> Selection {
    let mut selection = Selection::new();
    for (site, candidate) in entries {
        selection.insert(site.map(str::to_string), candidate.clone());
    }
    selection
}

/// A v3 host whose `dsh/spark-glm` route is shared-local with `floor`,
/// or without one, and whose `dsh/spark` route is cloud.
fn host(dir: &Path, floor: Option<u64>) -> PathBuf {
    let mut shared = json!({"ceiling": 1, "class": "shared-local"});
    if let Some(floor) = floor {
        shared["timeout_floor_seconds"] = json!(floor);
    }
    let host = json!({
        "schema": "forge.host/v3",
        "providers": {"dsh": {"ceiling": 1, "routes": {
            "spark": {"ceiling": 1, "class": "cloud"},
            "spark-glm": shared,
        }}},
        "floors": [{"place": "temp", "floor_bytes": 1}],
        "boxed_builds": {"ceiling": 1},
    });
    let file = dir.join("host.json");
    std::fs::write(&file, host.to_string()).unwrap();
    file
}

/// The one `work` single seat's deadline over `(sites, selection)`.
fn deadline(
    host: Option<&Path>,
    sites: &BTreeMap<String, SiteFacts>,
    selection: &Selection,
    authored: u64,
) -> Deadline {
    Deadline::of(host, sites, "work", selection, authored)
}

fn single_facts(route: &str) -> BTreeMap<String, SiteFacts> {
    let link = link("dsh", "glm-flash");
    let mut sites = BTreeMap::new();
    sites.insert("work".into(), facts(vec![link], vec![served(Some(route))]));
    sites
}

/// The one `work` single's deadline over the shared-local Spark route.
fn seat(host: Option<&Path>, authored: u64) -> Deadline {
    let sites = single_facts("spark-glm");
    let selection = selected(&[(None, link("dsh", "glm-flash"))]);
    deadline(host, &sites, &selection, authored)
}

const RAISED: &str = "the shared-local floor host.json declares for dsh/spark-glm; the seat's \
                      own limit is 3600 seconds";

#[test]
fn a_shared_local_floor_raises_a_shorter_authored_limit() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), Some(7200));
    let deadline = seat(Some(&host), 3600);
    assert_eq!(deadline.seconds(), 7200);
    assert_eq!(deadline.explanation().as_deref(), Some(RAISED));
}

#[test]
fn a_longer_authored_limit_keeps_its_length() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), Some(1800));
    let deadline = seat(Some(&host), 5400);
    assert_eq!(deadline.seconds(), 5400);
    assert_eq!(deadline.explanation(), None);
}

#[test]
fn no_host_file_keeps_the_seats_limit() {
    let deadline = seat(None, 3600);
    assert_eq!(deadline.seconds(), 3600);
    assert_eq!(deadline.explanation(), None);
}

#[test]
fn a_placed_but_absent_host_file_keeps_the_seats_limit() {
    let dir = tempfile::tempdir().unwrap();
    let deadline = seat(Some(&dir.path().join("absent.json")), 3600);
    assert_eq!(deadline.seconds(), 3600);
    assert_eq!(deadline.explanation(), None);
}

#[test]
fn an_unreadable_host_file_keeps_the_seats_limit_and_names_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let deadline = seat(Some(dir.path()), 3600);
    assert_eq!(deadline.seconds(), 3600);
    let words = deadline.explanation().unwrap();
    assert!(
        words.contains(&format!(
            "the host configuration at {} cannot be read",
            dir.path().display()
        )),
        "{words}"
    );
}

#[test]
fn an_invalid_host_file_keeps_the_seats_limit_and_names_why() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("host.json");
    std::fs::write(&file, "not json").unwrap();
    let deadline = seat(Some(&file), 3600);
    assert_eq!(deadline.seconds(), 3600);
    let words = deadline.explanation().unwrap();
    assert!(
        words.contains("is not a valid host configuration file"),
        "{words}"
    );
}

#[test]
fn a_cloud_link_after_a_shared_local_one_keeps_the_seats_limit() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), Some(7200));
    let (shared, cloud) = (link("dsh", "glm-flash"), link("dsh", "glm"));
    let mut sites = BTreeMap::new();
    sites.insert(
        "work".into(),
        facts(
            vec![shared, cloud.clone()],
            vec![served(Some("spark-glm")), served(Some("spark"))],
        ),
    );
    // The attempt fell back to the cloud link: only that candidate is
    // launched, and the shared-local floor on the link before it is not
    // its own.
    let selection = selected(&[(None, cloud)]);
    let deadline = deadline(Some(&host), &sites, &selection, 3600);
    assert_eq!(deadline.seconds(), 3600);
    assert_eq!(deadline.explanation(), None);
}

#[test]
fn a_panel_takes_the_highest_floor_of_its_launched_members() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), Some(7200));
    let (cloud, shared) = (link("dsh", "glm-flash"), link("dsh", "glm"));
    let mut sites = BTreeMap::new();
    sites.insert(
        "work:cloud".into(),
        facts(vec![cloud.clone()], vec![served(Some("spark"))]),
    );
    sites.insert(
        "work:spark".into(),
        facts(vec![shared.clone()], vec![served(Some("spark-glm"))]),
    );
    // The cloud member is first, so taking the first member's floor would
    // keep the seat's limit; the attempt takes the highest instead.
    let selection = selected(&[(Some("cloud"), cloud), (Some("spark"), shared)]);
    let deadline = deadline(Some(&host), &sites, &selection, 3600);
    assert_eq!(deadline.seconds(), 7200);
    assert_eq!(deadline.explanation().as_deref(), Some(RAISED));
}

#[test]
fn a_panel_keeps_the_higher_floor_when_a_later_member_ties_it() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), Some(7200));
    let (first, second) = (link("dsh", "glm-flash"), link("dsh", "glm"));
    let mut sites = BTreeMap::new();
    for (member, candidate) in [("first", first.clone()), ("second", second.clone())] {
        sites.insert(
            format!("work:{member}"),
            facts(vec![candidate], vec![served(Some("spark-glm"))]),
        );
    }
    let selection = selected(&[(Some("first"), first), (Some("second"), second)]);
    let deadline = deadline(Some(&host), &sites, &selection, 3600);
    assert_eq!(deadline.seconds(), 7200);
}

#[test]
fn a_sequence_takes_its_one_shared_local_steps_floor() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), Some(7200));
    let step = link("dsh", "glm-flash");
    let mut sites = BTreeMap::new();
    sites.insert(
        "work:step".into(),
        facts(vec![step.clone()], vec![served(Some("spark-glm"))]),
    );
    let selection = selected(&[(Some("step"), step)]);
    let deadline = deadline(Some(&host), &sites, &selection, 3600);
    assert_eq!(deadline.seconds(), 7200);
}

#[test]
fn an_unsealed_site_pin_or_route_keeps_the_seats_limit() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(dir.path(), Some(7200));
    let candidate = link("dsh", "glm-flash");
    let selection = selected(&[(None, candidate.clone())]);
    // No sealed site at all.
    assert_eq!(
        deadline(Some(&host), &BTreeMap::new(), &selection, 3600).seconds(),
        3600
    );
    // A pin whose route is unreadable, and one that names no route.
    for pin in [ModelPins::Unreadable(vec!["--model".into()]), served(None)] {
        let mut sites = BTreeMap::new();
        sites.insert("work".into(), facts(vec![candidate.clone()], vec![pin]));
        assert_eq!(
            deadline(Some(&host), &sites, &selection, 3600).seconds(),
            3600
        );
    }
    // A chain that does not hold the launched candidate.
    let mut sites = BTreeMap::new();
    sites.insert(
        "work".into(),
        facts(vec![link("dsh", "other")], vec![served(Some("spark-glm"))]),
    );
    assert_eq!(
        deadline(Some(&host), &sites, &selection, 3600).seconds(),
        3600
    );
    // Pins shorter than the chain: the launched link has none to read.
    let mut sites = BTreeMap::new();
    sites.insert(
        "work".into(),
        facts(
            vec![link("dsh", "other"), candidate.clone()],
            vec![served(Some("spark-glm"))],
        ),
    );
    assert_eq!(
        deadline(Some(&host), &sites, &selection, 3600).seconds(),
        3600
    );
}

/// The `work` single's deadline when `candidate` launches over `chain`
/// with `pins`.
fn launched(
    host: &Path,
    chain: Vec<Candidate>,
    candidate: Candidate,
    pins: Vec<ModelPins>,
    authored: u64,
) -> Deadline {
    let mut sites = BTreeMap::new();
    sites.insert("work".into(), facts(chain, pins));
    let selection = selected(&[(None, candidate)]);
    deadline(Some(host), &sites, &selection, authored)
}

#[test]
fn a_floor_lookup_for_an_undeclared_provider_or_route_keeps_the_seats_limit() {
    let dir = tempfile::tempdir().unwrap();
    let file = host(dir.path(), Some(7200));
    // The host declares dsh's shared-local spark-glm route with a
    // 7200-second floor. A launched candidate on a provider or route the
    // file does not declare reads no floor, so the seat's own limit stays.
    for (provider, route) in [("undeclared", "spark-glm"), ("dsh", "undeclared")] {
        let candidate = link(provider, "glm-flash");
        let read = launched(
            &file,
            vec![candidate.clone()],
            candidate,
            vec![served(Some(route))],
            3600,
        );
        assert_eq!(read.seconds(), 3600, "{provider}/{route}");
        assert_eq!(read.explanation(), None, "{provider}/{route}");
    }
}

#[test]
fn a_short_or_empty_pin_keeps_the_seats_limit() {
    let dir = tempfile::tempdir().unwrap();
    let file = host(dir.path(), Some(7200));
    let candidate = link("dsh", "glm-flash");
    // An empty pins list, and one shorter than the chain whose launched
    // link is past its end: neither has a route for the candidate, so
    // neither reads a floor.
    for (chain, pins) in [
        (vec![candidate.clone()], Vec::new()),
        (
            vec![link("dsh", "other"), candidate.clone()],
            vec![served(Some("spark-glm"))],
        ),
    ] {
        let read = launched(&file, chain, candidate.clone(), pins, 3600);
        assert_eq!(read.seconds(), 3600);
        assert_eq!(read.explanation(), None);
    }
}

fn killed(reason: &str) -> AttemptReport {
    AttemptReport {
        outcome: AttemptOutcome::Indeterminate {
            reason: reason.into(),
        },
        refused: None,
        refusal: None,
        cleanup: Cleanup::Settled,
        session_ref: None,
        checkpoints: Vec::new(),
        stderr: String::new(),
        accepted: true,
        accepted_idempotency_key: None,
        transport_limit_exceeded: false,
        deadline_killed: true,
        usage: None,
    }
}

#[test]
fn the_words_name_the_floor_and_the_seat_when_the_floor_ended_the_attempt() {
    let mut run = DriverRun::Ran(killed("attempt exceeded its 7200s deadline and was killed"));
    let deadline = Deadline {
        seconds: 7200,
        cause: Some(Cause::Raised {
            provider: "dsh".into(),
            route: "spark-glm".into(),
            authored: 3600,
        }),
    };
    deadline.name(&mut run);
    let DriverRun::Ran(report) = run else {
        panic!("a ran attempt stayed ran");
    };
    assert_eq!(
        report.outcome,
        AttemptOutcome::Indeterminate {
            reason: "the seat's 7200-second deadline: the shared-local floor host.json declares \
                     for dsh/spark-glm; the seat's own limit is 3600 seconds; its process tree \
                     is gone, and what it did is unknown"
                .into()
        }
    );
}

#[test]
fn an_attempt_the_seat_or_another_end_ended_is_not_renamed() {
    // No raised cause: the seat's own limit governed.
    let mut own = DriverRun::Ran(killed("attempt exceeded its 3600s deadline and was killed"));
    Deadline {
        seconds: 3600,
        cause: None,
    }
    .name(&mut own);
    let DriverRun::Ran(own) = own else {
        panic!("a ran attempt stayed ran");
    };
    assert_eq!(
        own.outcome,
        AttemptOutcome::Indeterminate {
            reason: "attempt exceeded its 3600s deadline and was killed".into()
        }
    );
    // A driver that did not spawn has no report to rename.
    let mut unspawned = DriverRun::SpawnFailed("no driver".into());
    let raised = Deadline {
        seconds: 7200,
        cause: Some(Cause::Raised {
            provider: "dsh".into(),
            route: "spark-glm".into(),
            authored: 3600,
        }),
    };
    raised.name(&mut unspawned);
    assert!(matches!(unspawned, DriverRun::SpawnFailed(_)));
    // A run the deadline did not end, and one whose outcome is already a
    // failure, read exactly as before.
    let mut finished = DriverRun::Ran(AttemptReport {
        deadline_killed: false,
        usage: None,
        ..killed("driver exited before accepting the attempt")
    });
    raised.name(&mut finished);
    let mut failed = DriverRun::Ran(AttemptReport {
        outcome: AttemptOutcome::Failed {
            error: "provider refused".into(),
        },
        ..killed("ignored")
    });
    raised.name(&mut failed);
    assert!(matches!(
        failed,
        DriverRun::Ran(AttemptReport {
            outcome: AttemptOutcome::Failed { .. },
            ..
        })
    ));
}

#[test]
fn an_unreadable_host_names_itself_in_a_failed_attempts_words() {
    let mut run = DriverRun::Ran(AttemptReport {
        outcome: AttemptOutcome::Failed {
            error: "driver failed".into(),
        },
        ..killed("ignored")
    });
    Deadline {
        seconds: 3600,
        cause: Some(Cause::Unreadable {
            path: PathBuf::from("/var/tmp/host.json"),
            kind: std::io::ErrorKind::NotFound,
        }),
    }
    .name(&mut run);
    let DriverRun::Ran(report) = run else {
        panic!("a ran attempt stayed ran");
    };
    let AttemptOutcome::Failed { error } = report.outcome else {
        panic!("a failed attempt stayed failed");
    };
    assert_eq!(
        error,
        "driver failed; the host configuration at /var/tmp/host.json cannot be read: entity not \
         found"
    );
}

#[test]
fn an_invalid_host_names_itself_however_the_attempt_ended() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("host.json");
    std::fs::write(&file, "not json").unwrap();
    let cause = Cause::Invalid {
        error: crate::admission::read_host(&file).unwrap_err(),
    };
    let deadline = Deadline {
        seconds: 3600,
        cause: Some(cause),
    };
    // A spawn that never happened names the file too.
    let mut unspawned = DriverRun::SpawnFailed("driver did not spawn".into());
    deadline.name(&mut unspawned);
    let DriverRun::SpawnFailed(error) = unspawned else {
        panic!("a spawn failure stayed one");
    };
    assert!(
        error.contains(&format!(
            "driver did not spawn; the host configuration at {}",
            file.display()
        )),
        "{error}"
    );
    assert!(
        error.contains("is not a valid host configuration file"),
        "{error}"
    );
    // A success's words are not failure words, and are left alone.
    let mut succeeded = DriverRun::Ran(AttemptReport {
        outcome: AttemptOutcome::Succeeded {
            result: json!({"result": "complete"}),
        },
        ..killed("ignored")
    });
    deadline.name(&mut succeeded);
    let DriverRun::Ran(report) = succeeded else {
        panic!("a ran attempt stayed ran");
    };
    assert_eq!(
        report.outcome,
        AttemptOutcome::Succeeded {
            result: json!({"result": "complete"})
        }
    );
    // An indeterminate attempt names it too, after its own reason.
    let mut lost = DriverRun::Ran(killed("the driver vanished"));
    deadline.name(&mut lost);
    let DriverRun::Ran(report) = lost else {
        panic!("a ran attempt stayed ran");
    };
    let AttemptOutcome::Indeterminate { reason } = report.outcome else {
        panic!("an indeterminate attempt stayed indeterminate");
    };
    assert!(reason.starts_with("the driver vanished; "), "{reason}");
    assert!(
        reason.contains("is not a valid host configuration file"),
        "{reason}"
    );
}

#[test]
fn an_unplaced_host_error_is_its_own_words_without_a_source() {
    let deadline = Deadline {
        seconds: 60,
        cause: Some(Cause::Invalid {
            error: crate::admission::HostError::Unplaced,
        }),
    };
    assert_eq!(
        deadline.explanation().as_deref(),
        Some(
            "no host configuration can be found: neither XDG_CONFIG_HOME nor HOME names an \
             absolute directory"
        )
    );
}

/// The shell every test driver starts with: read the hello, declare the
/// capabilities, read the start, take its ids as `$eid` and `$aid`, and
/// accept. What the driver then does is the caller's tail. Each step, and
/// the exit a kill does not reach, is logged beside the script as
/// `<script>.log` for the witness (#1110), silently where it cannot be.
const DRIVER_PRELUDE: &str = r#"say() { { printf '%s %s\n' "$$" "$1" >> "$0.log"; } 2>/dev/null; }
trap 'say "exit $?"' EXIT
read -r hello
printf '%s\n' '{"proto":"forge-driver/v1","msg_id":"c","type":"capabilities","driver":"test","version":"1","supports":[]}'
read -r start
say start
case "$start" in *'"type":"start"'*) ;; *) exit 0 ;; esac
eid=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
aid=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
printf '%s,"type":"accepted","effect_id":"%s","attempt_id":"%s"}\n' '{"proto":"forge-driver/v1","msg_id":"a"' "$eid" "$aid"
say accepted
"#;

/// A driver in `dir` named `name`, accepting and then running `tail`.
fn driver(dir: &Path, name: &str, tail: &str) -> Vec<String> {
    let path = dir.join(name);
    std::fs::write(&path, format!("{DRIVER_PRELUDE}{tail}")).unwrap();
    vec!["sh".into(), path.display().to_string()]
}

/// A driver that accepts and then sleeps until the watchdog kills it: the
/// attempt ends at its raised deadline with the engine's own words.
fn silent_driver(dir: &Path) -> Vec<String> {
    driver(dir, "slow-driver.sh", "sleep 30\n")
}

/// A driver that accepts and then fails normally, saying `driver failed`.
fn failed_driver(dir: &Path) -> Vec<String> {
    driver(
        dir,
        "failed-driver.sh",
        r#"printf '%s,"type":"result","effect_id":"%s","attempt_id":"%s","status":"failed","result":null,"error":"driver failed"}\n' '{"proto":"forge-driver/v1","msg_id":"r"' "$eid" "$aid"
"#,
    )
}

fn started(dir: &Path, body: SeatBody, limits: Limits) -> Engine {
    let store = brokkr_store::Store::open(&dir.join("forge.db")).unwrap();
    let mut sites = vec!["work".to_string()];
    match &body {
        SeatBody::Invocation(Invocation::Panel { members, .. }) => {
            sites.extend(members.iter().map(|m| format!("work:{}", m.name)));
        }
        SeatBody::Sequence { steps } => {
            for step in steps {
                sites.push(format!("work:{}", step.name));
                if let crate::bundle::StepBody::Invocation(Invocation::Panel { members, .. }) =
                    &step.body
                {
                    sites.extend(
                        members
                            .iter()
                            .map(|m| format!("work:{}:{}", step.name, m.name)),
                    );
                }
            }
        }
        _ => {}
    }
    let site_refs: Vec<&str> = sites.iter().map(String::as_str).collect();
    let mut compiled = bundle(dir, body);
    crate::engine::effect_replay::tests::pin_worktree_reach(&mut compiled.manifest, &site_refs);
    compiled.seats.get_mut("work").unwrap().limits = limits;
    std::fs::create_dir_all(dir.join("work")).unwrap();
    Engine::start(store, compiled, "Feature", Some(dir.join("work"))).unwrap()
}

/// A seat limit far past any load (#1110): admission and provisioning
/// spend the attempt's own deadline before its driver starts, so a case
/// that does not test lateness never gives them a short one.
const PATIENT: u64 = 60;

/// A shared-local floor that raises [`PATIENT`] without the raised
/// deadline ending the attempt.
const PATIENT_FLOOR: u64 = 120;

/// The deadline a case that tests lateness gives its attempt (#1110): the
/// drivers' `sleep 30` outlives it, but admission and provisioning, which
/// spend it first, cannot plausibly spend it under load as they could 1 or
/// 2 seconds.
const LATE: u64 = 10;

/// The lesser number beside [`LATE`]: the seat's own limit a floor of
/// `LATE` raises, or the floor below a seat limit of `LATE`.
const LATE_SEAT: u64 = 5;

/// The one `work` single seat running `script` under `timeout`, its
/// launched candidate pinned to the shared-local Spark route and its host
/// file `host` where one is placed (an absent or unreadable one keeps the
/// seat's limit).
fn attempt(dir: &Path, host: Option<PathBuf>, script: Vec<String>, timeout: u64) -> Engine {
    let link = templated(Candidate::test_stub(
        "worker",
        "dsh",
        "glm-flash",
        None,
        script.clone(),
    ));
    let body = SeatBody::Invocation(Invocation::Single {
        role_path: PathBuf::from("role.md"),
        command: script,
        candidates: vec![link.clone()],
        written: Vec::new(),
        class: SeatClass::Work,
    });
    let mut engine = started(
        dir,
        body,
        Limits {
            max_attempts: 1,
            timeout_seconds: timeout,
        },
    );
    engine.cooldown.host = host;
    engine.bundle.sites.insert(
        "work".into(),
        facts(vec![link], vec![served(Some("spark-glm"))]),
    );
    engine
}

/// A terminal's words, and the witness a failed assertion on them prints
/// (#1110): `Display` and `Debug` show both, so an assertion that shows
/// the words also says what the journal, each driver and the deadline did.
struct Words {
    text: String,
    seen: String,
}

impl std::ops::Deref for Words {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", self.text, self.seen)
    }
}

impl std::fmt::Debug for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}{}", self.text, self.seen)
    }
}

impl PartialEq<&str> for Words {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

/// The deadline the fixture's attempt was given: the seat's own limit,
/// raised by the highest floor on a route its sites are pinned to (each
/// fixture here pins every site it launches).
fn given(engine: &Engine) -> String {
    let mut selection = Selection::new();
    for (label, facts) in &engine.bundle.sites {
        let (Some(site), Some(candidate)) = (label.strip_prefix("work"), facts.chain.first())
        else {
            continue;
        };
        selection.insert(
            site.strip_prefix(':').map(str::to_string),
            candidate.clone(),
        );
    }
    let limit = engine.bundle.seats["work"].limits.timeout_seconds;
    let host = engine.cooldown.host.as_deref();
    let read = deadline(host, &engine.bundle.sites, &selection, limit);
    let why = read
        .explanation()
        .unwrap_or_else(|| "the seat's own".into());
    format!("\n  the attempt's: {}s ({why})", read.seconds())
}

/// The `field` of the first `event` the attempt journaled, with the
/// witness (#1110): the shared one, and the deadline the attempt was
/// given. Where there is no such event, the panic is the witness.
fn terminal(engine: &Engine, event: EventType, field: &str) -> Words {
    // `started` seats the work tree at `<dir>/work`, beside the drivers.
    let dir = engine.repo.parent().unwrap();
    let seen = format!("{}{}", crate::witness::witness(engine, dir), given(engine));
    let text = engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .into_iter()
        .find(|envelope| envelope.event_type == event)
        .unwrap_or_else(|| panic!("the attempt journaled no {}:{seen}", event.as_str()))
        .payload[field]
        .as_str()
        .unwrap()
        .to_string();
    Words { text, seen }
}

/// One slow-driver attempt under the seat limit `seat` against `floor`,
/// end to end, and the reason its terminal event carries.
fn slow_attempt(dir: &Path, seat: u64, floor: Option<u64>) -> Words {
    let mut engine = attempt(dir, Some(host(dir, floor)), silent_driver(dir), seat);
    engine.drive().unwrap();
    terminal(&engine, EventType::EffectIndeterminate, "reason")
}

fn execute_requested(
    engine: &mut Engine,
    began: Instant,
    approved: Option<crate::engine::approval::ApprovedTarget>,
    provision: Box<super::Provision<'_>>,
) {
    engine.attempt.approved = approved;
    execute_requested_at(engine, began, provision);
}

pub(super) fn execute_requested_at(
    engine: &mut Engine,
    began: Instant,
    provision: Box<super::Provision<'_>>,
) {
    // Preserve any pre-populated approved target across the two setup turns:
    // in production `run_gated_attempt` populates `attempt.approved` on the
    // execution turn itself, while `drive_once` clears `AttemptState` after
    // each setup turn (#1818).
    let approved = engine.attempt.approved.take();
    // The start turn enters the phase; the next requests the effect. The
    // turn after that would execute it, so stop at the request.
    engine.drive_once().unwrap();
    engine.drive_once().unwrap();
    engine.attempt.approved = approved;
    let run_id = engine.run_id.clone();
    let state = engine.replay.caught_up(&mut engine.store, &run_id).unwrap();
    let events = engine.replay.events.clone();
    let effect_id = events
        .iter()
        .find(|envelope| envelope.event_type == EventType::EffectRequested)
        .and_then(|envelope| envelope.payload["effect_id"].as_str())
        .expect("the turn requested the effect")
        .to_string();
    engine
        .execute_with(&events, &state, &effect_id, "work", began, provision)
        .unwrap();
}

#[test]
fn provisioning_receives_the_started_attempt_and_selected_site_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut engine = attempt(
        path,
        Some(host(path, Some(PATIENT_FLOOR))),
        failed_driver(path),
        PATIENT,
    );
    let mut provisioned = false;
    let started_at = Instant::now() - Duration::from_secs(5);
    execute_requested(
        &mut engine,
        started_at,
        None,
        Box::new(|engine, ids, selection, began, bound, _| {
            let events = engine.store.load(&engine.run_id).unwrap();
            let started = events.last().unwrap();
            assert_eq!(started.event_type, EventType::EffectStarted);
            assert_eq!(started.payload["effect_id"], ids.effect);
            assert_eq!(started.attempt_id.as_deref(), Some(ids.attempt));
            assert_eq!(ids.site, "work");
            assert_eq!(selection.get(&None).unwrap().model, "glm-flash");
            assert_eq!(began, started_at);
            assert_eq!(*bound, Duration::from_secs(PATIENT_FLOOR));
            provisioned = true;
            Ok(true)
        }),
    );
    assert!(provisioned);
}

/// A slow-driver attempt whose provisioning spends some of its budget.
fn spent_attempt(dir: &Path, timeout: u64, spent: u64) -> Words {
    let mut engine = attempt(dir, None, silent_driver(dir), timeout);
    execute_requested(
        &mut engine,
        Instant::now(),
        None,
        Box::new(|_, _, _, _, bound, _| {
            *bound = bound.saturating_sub(Duration::from_secs(spent));
            Ok(true)
        }),
    );
    terminal(&engine, EventType::EffectIndeterminate, "reason")
}

pub(super) fn approve_work(engine: &mut Engine) -> (String, String) {
    use brokkr_core::approval::{ApprovalAction, ApprovalScope, RiskTier};

    std::fs::write(engine.repo.join(".gitignore"), "/.forge/\n").unwrap();
    crate::engine::tests::git_commit(&engine.repo, "approved");
    let crate::engine::worktree::GitCandidate::Present { head: commit, tree } =
        git_candidate(&engine.repo)
    else {
        panic!("expected committed git candidate");
    };
    engine.attempt.approved = Some(crate::engine::approval::ApprovedTarget {
        phase: "work".into(),
        scope: ApprovalScope {
            run_id: engine.run_id.clone(),
            action: ApprovalAction::GateClearance,
            risk_tier: RiskTier::High,
            candidate_commit: commit.clone(),
            candidate_tree: tree.clone(),
            bundle_digest: engine.bundle.manifest_digest(),
            policy_digest: "0".repeat(64),
        },
    });
    (commit, tree)
}

#[test]
fn approval_handoff_refuses_a_dirty_edit_during_provisioning() {
    use brokkr_core::approval::ApprovalGateProblemCode;

    let dir = tempfile::tempdir().unwrap();
    let mut engine = attempt(dir.path(), None, failed_driver(dir.path()), PATIENT);
    let (commit, tree) = approve_work(&mut engine);
    execute_requested_at(
        &mut engine,
        Instant::now(),
        Box::new(|engine, _, _, _, _, _| {
            std::fs::write(engine.repo.join("approved.txt"), "edited during provision").unwrap();
            Ok(true)
        }),
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let problem = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .and_then(crate::engine::approval::handoff_problem_of);
    let problem = problem.expect("provisioning drift must settle the attempt before launch");
    assert_eq!(problem.code, ApprovalGateProblemCode::HandoffCandidateDrift);
    assert_eq!(problem.verified_commit.as_deref(), Some(commit.as_str()));
    assert_eq!(problem.verified_tree.as_deref(), Some(tree.as_str()));
    assert!(!dir.path().join("failed-driver.sh.log").exists());

    // Matching commit with mismatched tree OID also refuses before driver launch.
    let dir2 = tempfile::tempdir().unwrap();
    let mut engine2 = attempt(dir2.path(), None, failed_driver(dir2.path()), PATIENT);
    approve_work(&mut engine2);
    engine2
        .attempt
        .approved
        .as_mut()
        .unwrap()
        .scope
        .candidate_tree = "0".repeat(40);
    execute_requested_at(
        &mut engine2,
        Instant::now(),
        Box::new(|_, _, _, _, _, _| Ok(true)),
    );
    assert!(!dir2.path().join("failed-driver.sh.log").exists());
}

/// One normally failing attempt against the host path `host`, and the
/// error its terminal event carries.
fn failed_attempt(dir: &Path, host: PathBuf) -> Words {
    let mut engine = attempt(dir, Some(host), failed_driver(dir), 3600);
    engine.drive().unwrap();
    terminal(&engine, EventType::EffectFailed, "error")
}

/// A terminal the attempt did not journal names what it journaled instead,
/// and the deadline it was given (#1110).
#[test]
#[should_panic(expected = "effect/failed\n    error: \"driver failed")]
fn a_missing_terminal_names_what_the_attempt_journaled() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = attempt(dir.path(), None, failed_driver(dir.path()), 3600);
    engine.drive().unwrap();
    terminal(&engine, EventType::EffectIndeterminate, "reason");
}

/// Words the attempt did not end with fail beside the witness: the words,
/// the driver's own log, and the deadline the attempt was given (#1110).
#[test]
fn wrong_words_name_what_the_driver_did_and_its_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = attempt(dir.path(), None, failed_driver(dir.path()), PATIENT);
    engine.drive().unwrap();
    let error = terminal(&engine, EventType::EffectFailed, "error");
    let failed = std::panic::catch_unwind(|| assert_eq!(error, "other words")).unwrap_err();
    let message = failed.downcast_ref::<String>().unwrap();
    for line in [
        "\n  left: \"driver failed; driver stderr: empty\"\njournal:",
        "\nshims:\n  failed-driver.sh: [\"",
        " start\", \"",
        " accepted\", \"",
        " exit 0\"]\n",
        "\n  the attempt's: 60s (the seat's own)\n right: \"other words\"",
    ] {
        assert!(message.contains(line), "{line:?} is not in:\n{message}");
    }
}

#[test]
fn a_fake_driver_that_outlives_a_raised_deadline_ends_with_both_numbers_and_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let reason = slow_attempt(dir.path(), LATE_SEAT, Some(LATE));
    assert!(reason.contains("the seat's 10-second deadline"), "{reason}");
    assert!(
        reason.contains("shared-local floor host.json declares for dsh/spark-glm"),
        "{reason}"
    );
    assert!(
        reason.contains("the seat's own limit is 5 seconds"),
        "{reason}"
    );
}

#[test]
fn a_single_seat_with_no_floor_keeps_todays_words() {
    let dir = tempfile::tempdir().unwrap();
    // The same driver, but the host declines to raise: the attempt stops
    // at the seat's own ten seconds and the protocol's own words stand.
    let reason = slow_attempt(dir.path(), LATE, None);
    assert!(
        reason.starts_with("attempt exceeded its 10s deadline and was killed"),
        "{reason}"
    );
}

#[test]
fn the_driver_runs_on_what_provisioning_left_of_the_attempts_deadline() {
    let dir = tempfile::tempdir().unwrap();
    // The twenty-second attempt began ten seconds before its provisioning,
    // so the driver gets about ten seconds, not twenty. Truncation makes
    // the exact second vary; what binds is that the FULL bound is not
    // handed to the driver again.
    let reason = spent_attempt(dir.path(), 2 * LATE, LATE);
    assert!(
        reason.contains("deadline and was killed"),
        "the driver outlived its remaining budget: {reason}"
    );
    assert!(
        !reason.contains("its 20s deadline"),
        "the driver was handed the whole attempt bound, not what provisioning left: {reason}"
    );
}

#[test]
fn an_unreadable_host_names_itself_after_a_normal_failure() {
    let dir = tempfile::tempdir().unwrap();
    let error = failed_attempt(dir.path(), dir.path().to_path_buf());
    assert!(error.starts_with("driver failed;"), "{error}");
    assert!(
        error.contains(&format!(
            "the host configuration at {} cannot be read",
            dir.path().display()
        )),
        "{error}"
    );
}

#[test]
fn an_invalid_host_names_itself_after_a_normal_failure() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("host.json");
    std::fs::write(&file, "not json").unwrap();
    let error = failed_attempt(dir.path(), file);
    assert!(error.starts_with("driver failed;"), "{error}");
    assert!(
        error.contains("is not a valid host configuration file"),
        "{error}"
    );
}

#[test]
fn dispatch_propagates_store_failure_when_admission_refuses() {
    let (dir, mut engine) =
        crate::engine::tests::engine(crate::engine::tests::single_body(vec!["true".into()]));
    let artifacts = crate::engine::artifacts::artifact_root(&engine.run_local());
    std::fs::create_dir_all(artifacts.parent().unwrap()).unwrap();
    std::fs::write(&artifacts, b"not a directory").unwrap();
    crate::engine::tests::fail_event(&dir.path().join("forge.db"), "effect/failed");
    let err = engine.drive().unwrap_err();
    assert!(
        matches!(err, crate::engine::EngineError::Store(_)),
        "{err:?}"
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(events.last().unwrap().event_type, EventType::EffectStarted);
}

mod words_tests;
