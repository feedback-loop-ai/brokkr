//! Shared test builders for worktree-only reach pinning and operator-retry
//! driving under decision 0140 (#434).

use std::path::Path;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::Status;
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::bundle::{Bundle, SeatBody};
use crate::engine::{operator_command, Engine, FencedCommandOutcome, OperatorCommand};

/// Pin worktree-only reach facts (boxed workspace hands with `network: false`,
/// `namespace` boundary, and no held `writes` capability) into `manifest` for
/// each site in `sites`, so post-acceptance failures on synthetic unit-test
/// bundles exercise the retryable `effect/failed` path (decision 0140).
pub(in crate::engine) fn pin_worktree_reach(manifest: &mut Value, sites: &[&str]) {
    let obj = manifest.as_object_mut().expect("manifest object");
    let hands = obj
        .entry("hands")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("hands object");
    for site in sites {
        hands.insert(
            (*site).to_string(),
            json!({"kind": "workspace", "network": false, "binds": []}),
        );
    }
    let boundary = obj
        .entry("boundary")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("boundary object");
    for site in sites {
        boundary.insert((*site).to_string(), json!("namespace"));
    }
    obj.entry("capabilities")
        .or_insert_with(|| json!({"sites": {}}));
}

/// Synthetic pre-session (`accepted: false`, no checkpoints) report for unit fixtures.
pub(in crate::engine) fn unspawned_report(
    outcome: brokkr_protocol::AttemptOutcome,
) -> brokkr_protocol::AttemptReport {
    brokkr_protocol::AttemptReport {
        accepted: false,
        checkpoints: Vec::new(),
        ..super::test_report(outcome, "")
    }
}

/// Return `bundle` with worktree-only reach pinned for `sites`.
pub(in crate::engine) fn with_worktree_reach(mut bundle: Bundle, sites: &[&str]) -> Bundle {
    pin_worktree_reach(&mut bundle.manifest, sites);
    bundle
}

fn check_panel_step(members: Vec<crate::bundle::PanelMember>) -> crate::bundle::SequenceStep {
    crate::engine::tests::unanimous_panel_step("check", members)
}

fn ran_and_unspawned(ran_cmd: Vec<String>) -> Vec<crate::bundle::PanelMember> {
    vec![
        crate::engine::tests::member("ran", ran_cmd),
        crate::engine::tests::member("unspawned", vec!["/nonexistent/brokkr-434-driver".into()]),
    ]
}

fn failed_wire_result(error: &str) -> String {
    crate::engine::tests::wire(brokkr_protocol::Body::Result {
        refusal: None,
        effect_id: "EID".into(),
        attempt_id: "AID".into(),
        status: brokkr_protocol::ResultStatus::Failed,
        result: None,
        error: Some(error.into()),
    })
}

fn conclude_dedup_report(
    boxed_sites: &[&str],
    attempt_id: &str,
    report: brokkr_protocol::AttemptReport,
) -> EventEnvelope {
    let (_dir, mut driven) = worktree_engine(
        crate::engine::tests::single_body(vec!["driver".into()]),
        boxed_sites,
    );
    request_work_effect(&mut driven, "effect");
    let mut events = driven.store.load(&driven.run_id).unwrap();
    events[0].payload["manifest"]["replay"] = json!({"work": "deduplicates"});
    driven
        .conclude_single_at(
            super::SingleTarget {
                events: &events,
                site_label: "work",
                effect_id: "effect",
                attempt_id,
                boundary: None,
            },
            crate::engine::DriverRun::Ran(report),
            &crate::engine::Selection::new(),
        )
        .unwrap();
    driven.store.load(&driven.run_id).unwrap().pop().unwrap()
}

/// Start a test engine on `body` with worktree-only reach pinned for `sites`.
pub(in crate::engine) fn worktree_engine(
    body: SeatBody,
    sites: &[&str],
) -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("work")).unwrap();
    let home = dir.path().canonicalize().unwrap().join("home");
    std::fs::create_dir(&home).unwrap();
    crate::engine::seat_tree::HOME.set(Some(home));
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    let compiled = with_worktree_reach(crate::engine::tests::bundle(dir.path(), body), sites);
    let engine = Engine::start(
        store,
        compiled,
        "Feature: exact!",
        Some(dir.path().join("work")),
    )
    .unwrap();
    (dir, engine)
}

/// Append a synthetic `effect/requested` for the `work` seat with `effect_id`.
pub(in crate::engine) fn request_work_effect(engine: &mut Engine, effect_id: &str) {
    let mut request = crate::engine::tests::requested(engine, effect_id).payload;
    request["phase"] = json!("work");
    request["seat"] = json!("work");
    request["idempotency_key"] = json!("work:test");
    engine
        .append(EventType::EffectRequested, request, None)
        .unwrap();
}

/// Start a test engine with the dummy `driver` command and `sites` pinned worktree-only.
pub(in crate::engine) fn worktree_driver(sites: &[&str]) -> (tempfile::TempDir, Engine) {
    worktree_engine(
        crate::engine::tests::single_body(vec!["driver".into()]),
        sites,
    )
}

/// Start a worktree-only `work` engine with `effect_id` already requested.
pub(in crate::engine) fn worktree_seated(effect_id: &str) -> (tempfile::TempDir, Engine) {
    let (dir, mut engine) = worktree_driver(&["work"]);
    request_work_effect(&mut engine, effect_id);
    (dir, engine)
}

/// Start a test engine whose `sites` are worktree-only with `effect` already
/// requested, then arm a storage failure trigger on `event_type`.
pub(in crate::engine) fn worktree_engine_failing_sites(
    event_type: &str,
    sites: &[&str],
) -> (tempfile::TempDir, Engine) {
    let (dir, mut engine) = worktree_engine(
        crate::engine::tests::single_body(vec!["driver".into()]),
        sites,
    );
    request_work_effect(&mut engine, "effect");
    let conn = rusqlite::Connection::open(dir.path().join("forge.db")).unwrap();
    conn.execute_batch(&format!(
        "CREATE TRIGGER fail_{name} BEFORE INSERT ON events WHEN NEW.event_type = '{event_type}' BEGIN SELECT RAISE(ABORT, 'forced event failure'); END;",
        name = event_type.replace('/', "_")
    ))
    .unwrap();
    (dir, engine)
}

/// Start a test engine whose `work` site is worktree-only with `effect` already
/// requested, then arm a storage failure trigger on `event_type`.
pub(in crate::engine) fn worktree_engine_failing(event_type: &str) -> (tempfile::TempDir, Engine) {
    worktree_engine_failing_sites(event_type, &["work"])
}

/// Start `bundle` in `dir/work` with a base commit and drive it, issuing
/// operator `retry` whenever it parks awaiting the operator (up to `max_retries`
/// times), and return the final journal.
pub(in crate::engine) fn run_retrying_parked(
    dir: &Path,
    bundle: Bundle,
    max_retries: usize,
) -> Vec<EventEnvelope> {
    crate::engine::tests::git_commit(&dir.join("work"), "base");
    let store = Store::open(&dir.join("forge.db")).unwrap();
    let mut engine = Engine::start(store, bundle, "resume", Some(dir.join("work"))).unwrap();
    drive_retrying_parked(&mut engine, max_retries)
}

/// Drive `engine`, issuing an operator `retry` whenever it parks awaiting the
/// operator (up to `max_retries` times), and return the final journal.
pub(in crate::engine) fn drive_retrying_parked(
    engine: &mut Engine,
    max_retries: usize,
) -> Vec<EventEnvelope> {
    let mut retried = 0;
    loop {
        let end = engine.drive().unwrap();
        if end.state.run.status() != Status::AwaitingOperator || retried >= max_retries {
            break;
        }
        let outcome = operator_command(
            &mut engine.store,
            &engine.run_id,
            OperatorCommand::Retry,
            "operator",
            "retry parked beyond-worktree attempt",
        )
        .unwrap();
        assert!(
            matches!(outcome, FencedCommandOutcome::Accepted { .. }),
            "expected operator retry to be accepted, got {outcome:?}"
        );
        retried += 1;
    }
    engine.store.load(&engine.run_id).unwrap()
}

/// Return `bundle` with worktree-only reach pinned for the standard `work` and
/// `review` seats.
pub(in crate::engine) fn worktree_bundle(bundle: Bundle) -> Bundle {
    with_worktree_reach(bundle, &["work", "review"])
}

/// Assert `event` carries `partial_side_effect_beyond_worktree` with `gap`.
fn assert_beyond_worktree_replay(event: &EventEnvelope, gap: Value, label: &str) {
    assert_eq!(
        event.payload["replay"],
        json!({"basis": "partial_side_effect_beyond_worktree", "gap": gap}),
        "{label}"
    );
}

/// Assert `event` parked with `partial_side_effect_beyond_worktree` (`unboxed`)
/// and its `reason` equals `expected_error` with the beyond-worktree clause
/// inserted before `; driver stderr:`.
pub(in crate::engine) fn assert_unboxed_parked_reason(
    event: &EventEnvelope,
    expected_error: &str,
    label: &str,
) {
    assert_beyond_worktree_replay(event, json!({"kind": "unboxed"}), label);
    let expected = expected_error.replacen(
        "; driver stderr:",
        "; seat reach is not proven to be its worktree (seat has no boxed hands in the pinned \
         manifest), so automatic retry is refused to avoid repeating external side effects; \
         driver stderr:",
        1,
    );
    assert_eq!(event.payload["reason"], expected, "{label}");
}

#[test]
fn panel_beyond_worktree_failure_parks_with_single_spaced_reason() {
    use crate::bundle::{Aggregate, Invocation};
    use crate::engine::panel::PanelAt;
    use crate::engine::tests::{driver_command, engine, member, panel_input};
    use brokkr_protocol::AttemptOutcome;

    let failing = driver_command(
        "effect",
        "attempt",
        AttemptOutcome::Failed {
            error: "boom".into(),
        },
    );
    let members = vec![member("alpha", failing)];
    let body = SeatBody::Invocation(Invocation::Panel {
        members: members.clone(),
        aggregate: Aggregate::UnanimousPass,
    });
    let (_dir, mut driven) = engine(body);
    crate::engine::panel_tests::unanimous(
        &mut driven,
        PanelAt::new("effect", "attempt", "work", false),
        &members,
        &panel_input(&["alpha"]),
        10,
    )
    .unwrap();
    let events = driven.store.load(&driven.run_id).unwrap();
    let ending = events.last().unwrap();
    assert_eq!(ending.event_type, EventType::EffectIndeterminate);
    assert_eq!(
        ending.payload["replay"],
        json!({"basis": "partial_side_effect_beyond_worktree", "gap": {"kind": "unboxed"}})
    );
    assert_eq!(
        ending.payload["reason"],
        "panel members failed — alpha: boom; panel member 'alpha' reach is not proven to be its \
         worktree (seat has no boxed hands in the pinned manifest), so automatic retry is refused \
         to avoid repeating external side effects"
    );
}

#[test]
fn sequence_panel_step_checks_only_started_members_when_one_executor_fails() {
    use crate::engine::sequence::SequenceAt;
    use crate::engine::tests::{driver_command, run_sequence};
    use crate::engine::Selection;
    use brokkr_protocol::AttemptOutcome;

    let failing = driver_command(
        "effect",
        "attempt",
        AttemptOutcome::Failed {
            error: "boom".into(),
        },
    );
    let step = check_panel_step(ran_and_unspawned(failing));
    let body = SeatBody::Sequence {
        steps: vec![step.clone()],
    };
    // Pin worktree-only reach ONLY for `ran`; `unspawned` never starts, so
    // its unboxed standing must not park the retryable failure.
    let (_dir, mut driven) = worktree_engine(body, &["work:check:ran"]);
    run_sequence(
        &mut driven,
        &SequenceAt::new("effect", "attempt", "work"),
        &[step],
        &json!({"role_path": "role.md", "inputs": {}}),
        10,
        &Selection::new(),
    )
    .unwrap();
    let events = driven.store.load(&driven.run_id).unwrap();
    let ending = events.last().unwrap();
    assert_eq!(ending.event_type, EventType::EffectFailed, "{ending:?}");
    assert_eq!(
        ending.payload["replay"],
        json!({"basis": "worktree_only_failure"})
    );
}

/// Build a dynamic-id shell driver script that optionally logs each run to
/// `log`, sends `capabilities` and `accepted`, emits `extra` protocol lines,
/// and finishes with `terminal`.
fn dynamic_driver(log: Option<&Path>, extra: &[String], terminal: &str) -> Vec<String> {
    let mut out = String::new();
    if let Some(path) = log {
        out.push_str(&format!("printf 'ran\\n' >> '{}'\n", path.display()));
    }
    let mut lines = vec![crate::engine::tests::accepted("EID", "AID", None)];
    lines.extend(extra.iter().cloned());
    lines.push(terminal.to_string());
    let quoted: String = lines.iter().map(|line| format!(" '{line}'")).collect();
    out.push_str(&format!(
        "read -r hello\nprintf '%s\\n' '{}'\nread -r start\n\
         eid=${{start#*\\\"effect_id\\\":\\\"}}; eid=${{eid%%\\\"*}}\n\
         aid=${{start#*\\\"attempt_id\\\":\\\"}}; aid=${{aid%%\\\"*}}\n\
         printf '%s\\n'{quoted} | sed \"s/EID/$eid/g; s/AID/$aid/g\"\nread -r done\n",
        crate::engine::tests::capabilities(),
    ));
    vec!["sh".into(), "-c".into(), out]
}

/// A shell driver that logs one line to `log` and answers with `result`.
fn logging_succeed_command(log: &Path, result: &Value) -> Vec<String> {
    let terminal = crate::engine::tests::wire(brokkr_protocol::Body::Result {
        refusal: None,
        effect_id: "EID".into(),
        attempt_id: "AID".into(),
        status: brokkr_protocol::ResultStatus::Succeeded,
        result: Some(result.clone()),
        error: None,
    });
    dynamic_driver(Some(log), &[], &terminal)
}

/// A work-seat result carrying `findings` (refused by decision 0109 ruling 1).
fn work_findings_refusal_result() -> Value {
    json!({
        "result": "complete",
        "findings": [{
            "id": "unchecked-len",
            "file": "crates/a/src/lib.rs",
            "line": 12,
            "summary": "missing check",
            "severity": "medium",
            "security": false
        }]
    })
}

/// Build a two-step work sequence `first` (`drafted`) -> `second` (`complete`).
fn drafted_then_complete_sequence(first: Vec<String>, second: Vec<String>) -> SeatBody {
    use crate::bundle::SeatClass;
    SeatBody::Sequence {
        steps: vec![
            uncompiled_sequence_step! {
                name: "first".into(),
                class: SeatClass::Work,
                results: vec!["drafted".into()],
                body: crate::engine::tests::step_body(first),
            },
            uncompiled_sequence_step! {
                name: "second".into(),
                class: SeatClass::Work,
                results: vec!["complete".into()],
                body: crate::engine::tests::step_body(second),
            },
        ],
    }
}

/// Drive `body` with `max_attempts = 2` (optionally pinning worktree reach on
/// `worktree_sites`) and return the journal.
fn drive_replay_case(dir: &Path, body: SeatBody, worktree_sites: &[&str]) -> Vec<EventEnvelope> {
    std::fs::create_dir_all(dir.join("work")).unwrap();
    let store = Store::open(&dir.join("forge.db")).unwrap();
    let mut compiled = crate::engine::tests::bundle(dir, body);
    compiled.seats.get_mut("work").unwrap().limits.max_attempts = 2;
    if !worktree_sites.is_empty() {
        pin_worktree_reach(&mut compiled.manifest, worktree_sites);
    }
    let mut engine = Engine::start(
        store,
        compiled,
        "Feature: replay-gate",
        Some(dir.join("work")),
    )
    .unwrap();
    engine.drive().unwrap();
    engine.store.load(&engine.run_id).unwrap()
}

/// Assert `events` parked on `effect/indeterminate` with
/// `partial_side_effect_beyond_worktree` (`gap`), zero `effect/failed`, and
/// `reason` containing every expected fragment.
fn assert_parked_beyond_worktree(
    events: &[EventEnvelope],
    gap: Value,
    expected_fragments: &[&str],
) -> EventEnvelope {
    assert!(
        !events
            .iter()
            .any(|event| event.event_type == EventType::EffectFailed),
        "beyond-worktree post-acceptance failure must not emit effect/failed: {events:?}"
    );
    let indeterminate = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap_or_else(|| panic!("expected effect/indeterminate in {events:?}"));
    assert_beyond_worktree_replay(indeterminate, gap, "parked beyond worktree");
    let reason = indeterminate.payload["reason"].as_str().unwrap();
    for fragment in expected_fragments {
        assert!(
            reason.contains(fragment),
            "expected '{fragment}' in reason: {reason}"
        );
    }
    indeterminate.clone()
}

/// Assert `events` parked on `effect/indeterminate` with
/// `partial_side_effect_beyond_worktree` (`unboxed`), zero `effect/failed`, and
/// `reason` containing every expected fragment.
fn assert_parked_unboxed(events: &[EventEnvelope], expected_fragments: &[&str]) -> EventEnvelope {
    assert_parked_beyond_worktree(events, json!({"kind": "unboxed"}), expected_fragments)
}

#[test]
fn sequence_succeeded_panel_step_carries_executed_members_into_later_step_reach_check() {
    use crate::bundle::SeatClass;

    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("ran.log");
    let ran_cmd = logging_succeed_command(&log, &json!({"result": "pass"}));
    let finish_cmd = dynamic_driver(None, &[], &failed_wire_result("finish boom"));
    let steps = vec![
        check_panel_step(vec![crate::engine::tests::member("ran", ran_cmd)]),
        uncompiled_sequence_step! {
            name: "finish".into(),
            class: SeatClass::Work,
            results: vec!["complete".into()],
            body: crate::engine::tests::step_body(finish_cmd),
        },
    ];
    // Only `work:finish` is worktree-only; `work:check:ran` is unboxed.
    let events = drive_replay_case(dir.path(), SeatBody::Sequence { steps }, &["work:finish"]);
    assert_parked_unboxed(
        &events,
        &[
            "sequence step 'finish': finish boom",
            "site 'work:check:ran' reach is not proven to be its worktree",
        ],
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        1,
        "unboxed panel step member must not be replayed"
    );
}

#[test]
fn sequence_panel_step_mixed_unboxed_succeeded_and_spawn_failure_parks_never_pre_session() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("ran.log");
    let step = check_panel_step(ran_and_unspawned(logging_succeed_command(
        &log,
        &json!({"result": "pass"}),
    )));
    let events = drive_replay_case(dir.path(), SeatBody::Sequence { steps: vec![step] }, &[]);
    let indeterminate = assert_parked_unboxed(
        &events,
        &[
            "sequence step 'check':",
            "site 'work:check:ran' reach is not proven to be its worktree",
        ],
    );
    assert_eq!(
        indeterminate.payload["settled_members"]["check:ran"]["result"],
        "pass"
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        1,
        "unboxed sequence panel member must not be replayed"
    );
}

#[test]
fn seat_level_panel_mixed_unboxed_succeeded_and_spawn_failure_parks_without_replay() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("ran.log");
    let body = SeatBody::Invocation(crate::bundle::Invocation::Panel {
        members: ran_and_unspawned(logging_succeed_command(&log, &json!({"result": "pass"}))),
        aggregate: crate::bundle::Aggregate::UnanimousPass,
    });
    let events = drive_replay_case(dir.path(), body, &[]);
    assert_parked_unboxed(
        &events,
        &["panel member 'ran' reach is not proven to be its worktree"],
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        1,
        "unboxed seat-level panel member must not be replayed"
    );
}

#[test]
fn unboxed_single_seat_with_refused_result_parks_indeterminate_without_replay() {
    let cases = [
        (work_findings_refusal_result(), "the result was refused:"),
        (
            json!({"result": "complete", "commits": ["pushed"]}),
            "violates contracts/seat-record.v",
        ),
    ];
    for (result, fragment) in cases {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("ran.log");
        let cmd = logging_succeed_command(&log, &result);
        let events = drive_replay_case(dir.path(), crate::engine::tests::single_body(cmd), &[]);
        assert_parked_unboxed(
            &events,
            &[fragment, "seat reach is not proven to be its worktree"],
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
    }
}

#[test]
fn sequence_unboxed_step_one_then_step_two_result_refused_parks_indeterminate() {
    let cases = [
        (
            work_findings_refusal_result(),
            "sequence step 'second': the result was refused:",
        ),
        (
            json!({"result": "complete", "commits": ["pushed"]}),
            "sequence step 'second': seat record at journal seq",
        ),
    ];
    for (second_result, fragment) in cases {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("first.log");
        let first_cmd = logging_succeed_command(&log, &json!({"result": "drafted"}));
        let second_cmd = crate::engine::verdict::tests::driver(&second_result);
        // Even with step 2 worktree-only, step 1 (`work:first`) is unboxed.
        let events = drive_replay_case(
            dir.path(),
            drafted_then_complete_sequence(first_cmd, second_cmd),
            &["work:second"],
        );
        assert_parked_unboxed(
            &events,
            &[
                fragment,
                "site 'work:first' reach is not proven to be its worktree",
            ],
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
    }
}

#[test]
fn unboxed_executor_failure_with_refused_checkpoint_parks_indeterminate() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("ran.log");
    let prose = json!({"step": "seat-turn", "turn": 1, "content": "private prose"});
    let checkpoint = crate::engine::tests::wire(brokkr_protocol::Body::Checkpoint {
        effect_id: "EID".into(),
        attempt_id: "AID".into(),
        data: prose,
    });
    let failed = failed_wire_result("executor boom");
    let cmd = dynamic_driver(Some(&log), &[checkpoint], &failed);
    let events = drive_replay_case(dir.path(), crate::engine::tests::single_body(cmd), &[]);
    assert_parked_unboxed(
        &events,
        &[
            "violates contracts/seat-record.v",
            "; the driver then failed: executor boom",
            "seat reach is not proven to be its worktree",
        ],
    );
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
}

#[test]
fn refused_report_without_accepted_is_never_classified_as_failed_to_start() {
    use brokkr_protocol::{AttemptOutcome, AttemptReport};

    let report = AttemptReport {
        refused: Some(AttemptOutcome::Failed {
            error: "refused".into(),
        }),
        checkpoints: Vec::new(),
        accepted: false,
        ..super::test_report(
            AttemptOutcome::Succeeded {
                result: json!({"result": "complete"}),
            },
            "",
        )
    };
    assert!(!crate::engine::failed_to_start(&report));
}

#[test]
fn deduplicating_success_without_echoed_key_omits_replay_basis() {
    use brokkr_protocol::{AttemptOutcome, AttemptReport};

    let ended = conclude_dedup_report(
        &["work"],
        "attempt",
        AttemptReport {
            checkpoints: Vec::new(),
            ..super::test_report(
                AttemptOutcome::Succeeded {
                    result: json!({"result": "complete"}),
                },
                "",
            )
        },
    );
    assert_eq!(ended.event_type, EventType::EffectSucceeded);
    assert_eq!(ended.payload.get("replay"), None);
}

#[test]
fn boxed_panel_with_rw_bind_parks_without_replay_while_ro_bind_retries() {
    use crate::bundle::{Aggregate, Invocation};
    use crate::engine::tests::member;
    use brokkr_protocol::hands_data::{Bind, BindMode, HandsSpec};

    let run_bind_case = |mode: BindMode,
                         host_path: &str,
                         external_log: Option<&Path>|
     -> (Vec<EventEnvelope>, usize) {
        let dir = tempfile::tempdir().unwrap();
        let work_dir = dir.path().join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let worktree_log = work_dir.join("ran.log");
        let log_path = external_log.unwrap_or(&worktree_log);
        let body = SeatBody::Invocation(Invocation::Panel {
            members: vec![
                member(
                    "ran",
                    logging_succeed_command(log_path, &json!({"result": "pass"})),
                ),
                member("unspawned", vec!["/nonexistent/brokkr-434-driver".into()]),
            ],
            aggregate: Aggregate::UnanimousPass,
        });
        let store = Store::open(&dir.path().join("forge.db")).unwrap();
        let mut compiled = crate::engine::tests::bundle(dir.path(), body);
        compiled.seats.get_mut("work").unwrap().limits.max_attempts = 2;
        pin_worktree_reach(&mut compiled.manifest, &["work:ran"]);
        let spec = HandsSpec {
            network: false,
            binds: vec![Bind {
                path: host_path.to_string(),
                mode,
                mask: Vec::new(),
            }],
            max_cpus: None,
            egress: None,
        };
        compiled.hands.insert("work:ran".to_string(), spec.clone());
        compiled
            .sites
            .entry("work:ran".to_string())
            .or_default()
            .hands = crate::bundle::HandsState::Hands(spec.clone());
        compiled.manifest["hands"]["work:ran"] = spec.to_value();
        let mut engine =
            Engine::start(store, compiled, "Feature: bind-mode", Some(work_dir)).unwrap();
        assert_eq!(engine.hands_for("work:ran"), Some(spec));
        engine.drive().unwrap();
        let events = engine.store.load(&engine.run_id).unwrap();
        let lines = std::fs::read_to_string(log_path).unwrap().lines().count();
        (events, lines)
    };

    // 1. Boxed member with network=false, no writes capability, and an `rw` bind
    //    outside the worktree parks indeterminate and does NOT repeat host append.
    let host_dir = tempfile::tempdir().unwrap();
    let host_log = host_dir.path().join("append.log");
    let host_path = host_dir.path().display().to_string();
    let (events, rw_lines) = run_bind_case(BindMode::Rw, &host_path, Some(&host_log));
    assert_parked_beyond_worktree(
        &events,
        json!({"kind": "writable_bind", "path": host_path}),
        &["panel member 'ran' reach is not proven to be its worktree"],
    );
    assert_eq!(
        rw_lines, 1,
        "boxed member with rw bind must not repeat host append"
    );

    // 2. Same setup with an `ro` bind writes only inside the worktree and retries.
    let (ro_events, ro_lines) = run_bind_case(BindMode::Ro, &host_path, None);
    let failed: Vec<_> = ro_events
        .iter()
        .filter(|e| e.event_type == EventType::EffectFailed)
        .collect();
    assert_eq!(
        failed.len(),
        2,
        "ro bind must permit bounded retry: {ro_events:?}"
    );
    assert_eq!(ro_lines, 2, "ro bind case must run twice inside worktree");
    for event in failed {
        assert_eq!(
            event.payload["replay"],
            json!({"basis": "worktree_only_failure"})
        );
    }
}

/// Pin the bind-mode vocabulary round-trip between `HandsSpec::to_value`
/// (`BindMode::name`) and `brokkr_core::replay::read_worktree_reach` so the
/// two spellings can never drift.
#[test]
fn hands_spec_to_value_bind_modes_round_trip_through_worktree_reach() {
    use brokkr_core::replay::{read_worktree_reach, ReachGap, WorktreeReach};
    use brokkr_protocol::hands_data::{Bind, BindMode, HandsSpec};

    for mode in [BindMode::Ro, BindMode::Overlay, BindMode::Rw] {
        let spec = HandsSpec {
            network: false,
            binds: vec![Bind {
                path: "/host/cache".into(),
                mode,
                mask: Vec::new(),
            }],
            max_cpus: None,
            egress: None,
        };
        let manifest = json!({
            "hands": { "work": spec.to_value() },
            "boundary": { "work": "namespace" },
            "capabilities": { "sites": {} },
        });
        let expected = match mode {
            BindMode::Ro | BindMode::Overlay => WorktreeReach::WorktreeOnly,
            BindMode::Rw => WorktreeReach::BeyondWorktree(ReachGap::WritableBind {
                path: "/host/cache".into(),
            }),
        };
        assert_eq!(
            read_worktree_reach(Some(&manifest), "work"),
            expected,
            "mode {mode:?} round-trip mismatch"
        );
    }
}

#[test]
fn dialect_step_replay_facts_tracks_execution_and_transport_limit() {
    use crate::engine::sequence::dialect_step_replay_facts;
    use crate::engine::DriverRun;
    use brokkr_protocol::{AttemptOutcome, AttemptReport};

    assert_eq!(
        dialect_step_replay_facts(&DriverRun::SpawnFailed("no bin".into()), "work:check"),
        (Vec::new(), false)
    );
    let pre_session = AttemptReport {
        accepted: false,
        checkpoints: Vec::new(),
        ..super::test_report(
            AttemptOutcome::Failed {
                error: "429".into(),
            },
            "",
        )
    };
    assert_eq!(
        dialect_step_replay_facts(&DriverRun::Ran(pre_session), "work:check"),
        (Vec::new(), false)
    );
    let executed = super::test_report(
        AttemptOutcome::Succeeded {
            result: json!({"result": "passed"}),
        },
        "",
    );
    assert_eq!(
        dialect_step_replay_facts(&DriverRun::Ran(executed), "work:check"),
        (vec!["work:check".to_string()], false)
    );
    let limited = AttemptReport {
        transport_limit_exceeded: true,
        ..super::test_report(
            AttemptOutcome::Indeterminate {
                reason: "line limit".into(),
            },
            "",
        )
    };
    assert_eq!(
        dialect_step_replay_facts(&DriverRun::Ran(limited), "work:check"),
        (vec!["work:check".to_string()], true)
    );
}

#[test]
fn dialect_gate_step_records_executed_site_for_subsequent_spawn_failure() {
    use crate::bundle::{DialectExecution, SeatClass, StepBody};
    use std::os::unix::fs::PermissionsExt;

    for worktree_only in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("dialect.log");
        let fake = dir.path().join("fake-brokkr");
        let cmd = logging_succeed_command(&log, &json!({"result": "drafted"}));
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh
{}
",
                cmd[2]
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let steps = vec![
            uncompiled_sequence_step! {
                name: "validate".into(),
                class: SeatClass::Gate,
                results: vec!["drafted".into()],
                body: StepBody::Dialect {
                    execution: DialectExecution {
                        argv: vec!["true".into()],
                        state: None,
                    },
                },
            },
            uncompiled_sequence_step! {
                name: "finish".into(),
                class: SeatClass::Work,
                results: vec!["complete".into()],
                body: crate::engine::tests::step_body(vec!["/nonexistent/brokkr-434-driver".into()]),
            },
        ];
        std::fs::create_dir_all(dir.path().join("work")).unwrap();
        let store = Store::open(&dir.path().join("forge.db")).unwrap();
        let mut compiled = crate::engine::tests::bundle(dir.path(), SeatBody::Sequence { steps });
        compiled.seats.get_mut("work").unwrap().limits.max_attempts = 2;
        compiled.executable = crate::argv::Executable(Some(fake));
        if worktree_only {
            pin_worktree_reach(&mut compiled.manifest, &["work:validate"]);
        }
        let mut engine = Engine::start(
            store,
            compiled,
            "Feature: dialect",
            Some(dir.path().join("work")),
        )
        .unwrap();
        engine.drive().unwrap();
        let events = engine.store.load(&engine.run_id).unwrap();
        if worktree_only {
            let failed: Vec<_> = events
                .iter()
                .filter(|e| e.event_type == EventType::EffectFailed)
                .collect();
            assert_eq!(failed.len(), 2, "{events:?}");
            for event in failed {
                assert_eq!(
                    event.payload["replay"],
                    json!({"basis": "worktree_only_failure"}),
                    "dialect step already ran so basis must never be pre_session_refusal"
                );
            }
        } else {
            assert_parked_unboxed(
                &events,
                &["site 'work:validate' reach is not proven to be its worktree"],
            );
            assert_eq!(
                std::fs::read_to_string(&log).unwrap().lines().count(),
                1,
                "unboxed dialect step must not replay after later spawn failure"
            );
        }
    }
}

#[test]
fn indeterminate_replay_basis_enforces_priority_order() {
    use brokkr_core::replay::ReplayBasis;
    use brokkr_protocol::process::Unsettled;

    let unresolved = crate::engine::Unproven::seat(&brokkr_protocol::AttemptReport {
        cleanup: brokkr_protocol::Cleanup::Unresolved {
            reason: Unsettled::Stdout,
        },
        ..super::test_report(
            brokkr_protocol::AttemptOutcome::Indeterminate {
                reason: "lost".into(),
            },
            "",
        )
    });
    assert_eq!(
        super::indeterminate_replay_basis(&unresolved, true),
        ReplayBasis::CleanupUnresolved
    );
    assert_eq!(
        super::indeterminate_replay_basis(&crate::engine::Unproven::Proven, true),
        ReplayBasis::TransportLimitExceeded
    );
    assert_eq!(
        super::indeterminate_replay_basis(&crate::engine::Unproven::Proven, false),
        ReplayBasis::UncertainOutcomeUndeclared
    );
}

#[test]
fn panel_and_sequence_step_indeterminate_terminals_attach_replay_evidence() {
    use crate::bundle::{Aggregate, Invocation};
    use crate::engine::tests::member;

    let lost_after_accept = |marker: &Path| {
        let accepted = crate::engine::tests::accepted("EID", "AID", None);
        let caps = crate::engine::tests::capabilities();
        let script = r#"read -r hello
printf '%s\n' '@CAPS@'
read -r start
eid=${start#*'"effect_id":"'}; eid=${eid%%'"'*}
aid=${start#*'"attempt_id":"'}; aid=${aid%%'"'*}
printf '%s\n' '@ACC@' | sed "s/EID/$eid/g; s/AID/$aid/g"
printf 'accepted\n' > '@MARKER@'
"#
        .replace("@CAPS@", &caps)
        .replace("@ACC@", &accepted)
        .replace("@MARKER@", &marker.display().to_string());
        vec!["sh".into(), "-c".into(), script]
    };

    // 1. Seat-level panel: one unboxed member findings-refused + sibling lost after acceptance.
    let seat_dir = tempfile::tempdir().unwrap();
    let seat_log = seat_dir.path().join("refused.log");
    let seat_marker = seat_dir.path().join("accepted.mark");
    let seat_members = vec![
        member(
            "refused",
            logging_succeed_command(&seat_log, &work_findings_refusal_result()),
        ),
        member("lost", lost_after_accept(&seat_marker)),
    ];
    let seat_events = drive_replay_case(
        seat_dir.path(),
        SeatBody::Invocation(Invocation::Panel {
            members: seat_members,
            aggregate: Aggregate::UnanimousPass,
        }),
        &[],
    );
    assert_eq!(
        std::fs::read_to_string(&seat_marker).unwrap().trim(),
        "accepted",
        "lost_after_accept script must emit accepted without shell parse error"
    );
    let seat_indet = seat_events
        .iter()
        .find(|e| e.event_type == EventType::EffectIndeterminate)
        .expect("seat panel indeterminate");
    assert!(
        seat_indet.payload["reason"]
            .as_str()
            .unwrap()
            .contains("panel members [\"lost\"] could not establish completion"),
        "expected lost-member panel join reason, got: {}",
        seat_indet.payload["reason"]
    );
    assert_eq!(
        seat_indet.payload["replay"],
        json!({"basis": "uncertain_outcome_undeclared"})
    );

    // 2. Sequence panel step: same two unboxed members.
    let seq_dir = tempfile::tempdir().unwrap();
    let seq_log = seq_dir.path().join("refused.log");
    let seq_marker = seq_dir.path().join("accepted.mark");
    let step = check_panel_step(vec![
        member(
            "refused",
            logging_succeed_command(&seq_log, &work_findings_refusal_result()),
        ),
        member("lost", lost_after_accept(&seq_marker)),
    ]);
    let seq_events = drive_replay_case(
        seq_dir.path(),
        SeatBody::Sequence { steps: vec![step] },
        &[],
    );
    assert_eq!(
        std::fs::read_to_string(&seq_marker).unwrap().trim(),
        "accepted",
        "sequence lost_after_accept script must emit accepted without shell parse error"
    );
    let seq_indet = seq_events
        .iter()
        .find(|e| e.event_type == EventType::EffectIndeterminate)
        .expect("sequence panel step indeterminate");
    assert!(
        seq_indet.payload["reason"]
            .as_str()
            .unwrap()
            .contains("panel members [\"lost\"] could not establish completion"),
        "expected lost-member panel join reason, got: {}",
        seq_indet.payload["reason"]
    );
    assert_eq!(
        seq_indet.payload["replay"],
        json!({"basis": "uncertain_outcome_undeclared"})
    );
}

#[test]
fn deduplicates_single_exec_allows_bounded_retry_on_engine_refused_result() {
    use brokkr_protocol::process::Unsettled;
    use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};

    let refused_result = || AttemptOutcome::Succeeded {
        result: json!({"result": "complete", "commits": ["pushed"]}),
    };
    let run_report = |report: AttemptReport| conclude_dedup_report(&[], "attempt-1", report);
    let run_case = |echoed: Option<&str>, cleanup: Cleanup| -> EventEnvelope {
        run_report(AttemptReport {
            cleanup,
            checkpoints: Vec::new(),
            accepted_idempotency_key: echoed.map(str::to_string),
            ..super::test_report(refused_result(), "")
        })
    };

    // Positive: byte-exact key echo + settled cleanup -> EffectFailed with DeduplicatedReplay
    // carrying accurate `received.status == "refused"`.
    let retried = run_case(Some("work:test"), Cleanup::Settled);
    assert_eq!(retried.event_type, EventType::EffectFailed, "{retried:?}");
    assert_eq!(retried.payload["replay"]["basis"], "deduplicated_replay");
    assert_eq!(retried.payload["replay"]["declaration"], "deduplicates");
    assert_eq!(retried.payload["replay"]["idempotency_key"], "work:test");
    assert_eq!(
        retried.payload["replay"]["delivering_attempt_id"],
        "attempt-1"
    );
    assert_eq!(retried.payload["replay"]["received"]["status"], "refused");
    let received_reason = retried.payload["replay"]["received"]["reason"]
        .as_str()
        .unwrap();
    assert!(
        retried.payload["error"]
            .as_str()
            .unwrap()
            .starts_with(received_reason),
        "expected error to begin with received refusal reason: {}",
        retried.payload["error"]
    );

    // Positive 2: findings/checkpoint engine refusal on a succeeded report (report.refused set
    // while report.outcome is Succeeded) also gets DeduplicatedReplay with status "refused".
    let findings_refused = run_report(AttemptReport {
        refused: Some(AttemptOutcome::Failed {
            error: "the result was refused: findings on work seat".into(),
        }),
        checkpoints: Vec::new(),
        accepted_idempotency_key: Some("work:test".into()),
        ..super::test_report(
            AttemptOutcome::Succeeded {
                result: work_findings_refusal_result(),
            },
            "",
        )
    });
    assert_eq!(findings_refused.event_type, EventType::EffectFailed);
    assert_eq!(
        findings_refused.payload["replay"]["received"]["status"],
        "refused"
    );

    // Negative 1: missing or mismatched key echo -> parks IdentityNotDelivered.
    for bad_echo in [None, Some("work:wrong")] {
        let parked = run_case(bad_echo, Cleanup::Settled);
        assert_eq!(
            parked.event_type,
            EventType::EffectIndeterminate,
            "{parked:?}"
        );
        assert_eq!(
            parked.payload["replay"],
            json!({
                "basis": "identity_not_delivered",
                "declaration": "deduplicates",
                "expected_idempotency_key": "work:test"
            })
        );
    }

    // Negative 2: unsettled cleanup -> parks CleanupUnresolved even with matching key.
    let unsettled = run_case(
        Some("work:test"),
        Cleanup::Unresolved {
            reason: Unsettled::Stdout,
        },
    );
    assert_eq!(
        unsettled.event_type,
        EventType::EffectIndeterminate,
        "{unsettled:?}"
    );
    assert_eq!(
        unsettled.payload["replay"],
        json!({"basis": "cleanup_unresolved"})
    );
}

/// Security ruling (#434 / decision 0006 ruling 2): executor-reported Failed
/// (nonzero exit) on an unboxed `deduplicates` exec — even with exact key echo,
/// settled cleanup, and with or without a refused checkpoint — MUST park
/// `partial_side_effect_beyond_worktree` with no automatic retry.
#[test]
fn deduplicates_single_exec_parks_executor_reported_failure() {
    use brokkr_protocol::{AttemptOutcome, AttemptReport};

    for checkpoint_refused in [
        None,
        Some(AttemptOutcome::Failed {
            error: "checkpoint refused; the driver then failed: exit status 1".into(),
        }),
    ] {
        let failed_exec = conclude_dedup_report(
            &[],
            "attempt-1",
            AttemptReport {
                refused: checkpoint_refused,
                checkpoints: Vec::new(),
                accepted_idempotency_key: Some("work:test".into()),
                ..super::test_report(
                    AttemptOutcome::Failed {
                        error: "command exited with status 1".into(),
                    },
                    "",
                )
            },
        );
        assert_eq!(
            failed_exec.event_type,
            EventType::EffectIndeterminate,
            "executor-reported Failed on unboxed deduplicates must park: {failed_exec:?}"
        );
        assert_eq!(
            failed_exec.payload["replay"],
            json!({
                "basis": "partial_side_effect_beyond_worktree",
                "gap": {"kind": "unboxed"}
            })
        );
    }
}

#[test]
fn sequence_end_refused_step_sites_park_unboxed_without_replay() {
    use crate::bundle::{SeatClass, SequenceStep};

    let run_unboxed = |build: &dyn Fn(&Path) -> SeatBody, fragments: &[&str]| {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("step.log");
        let events = drive_replay_case(dir.path(), build(&log), &[]);
        assert_parked_unboxed(&events, fragments);
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
    };

    // 1. sequence.rs:685 — non-final step's result outside its vocabulary.
    run_unboxed(
        &|log| {
            drafted_then_complete_sequence(
                logging_succeed_command(log, &json!({"result": "rogue"})),
                crate::engine::verdict::tests::driver(&json!({"result": "complete"})),
            )
        },
        &[
            "sequence step 'first': reported 'rogue', outside its declared results",
            "site 'work:first' reach is not proven to be its worktree",
        ],
    );

    // 2. sequence.rs:759 — final gate step's record refused.
    run_unboxed(
        &|log| SeatBody::Sequence {
            steps: vec![uncompiled_sequence_step! {
                name: "gate".into(),
                class: SeatClass::Gate,
                results: vec!["complete".into()],
                body: crate::engine::tests::step_body(logging_succeed_command(
                    log,
                    &json!({"result": "complete", "commits": ["pushed"]}),
                )),
            }],
        },
        &[
            "sequence step 'gate':",
            "violates contracts/seat-record.v",
            "site 'work:gate' reach is not proven to be its worktree",
        ],
    );

    // 3. sequence.rs:785 — non-final step's checkpoint record refused.
    run_unboxed(
        &|log| {
            drafted_then_complete_sequence(
                logging_succeed_command(log, &json!({"result": "drafted", "commits": ["pushed"]})),
                crate::engine::verdict::tests::driver(&json!({"result": "complete"})),
            )
        },
        &[
            "sequence step 'first':",
            "violates contracts/seat-record.v",
            "site 'work:first' reach is not proven to be its worktree",
        ],
    );

    // 4. sequence.rs:820-823 — early ending's result refused by the fence.
    run_unboxed(
        &|log| SeatBody::Sequence {
            steps: vec![
                SequenceStep {
                    ends_on: vec!["complete".into()],
                    ..uncompiled_sequence_step! {
                        name: "first".into(),
                        class: SeatClass::Work,
                        results: vec!["drafted".into(), "complete".into()],
                        body: crate::engine::tests::step_body(logging_succeed_command(
                            log,
                            &json!({"result": "complete", "commits": ["pushed"]}),
                        )),
                    }
                },
                uncompiled_sequence_step! {
                    name: "second".into(),
                    class: SeatClass::Work,
                    results: vec!["complete".into()],
                    body: crate::engine::tests::step_body(
                        crate::engine::verdict::tests::driver(&json!({"result": "complete"})),
                    ),
                },
            ],
        },
        &[
            "sequence step 'first':",
            "violates contracts/seat-record.v",
            "site 'work:first' reach is not proven to be its worktree",
        ],
    );
}

#[test]
fn solo_unboxed_findings_refused_seat_panel_member_parks_without_replay() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("solo.log");
    let body = SeatBody::Invocation(crate::bundle::Invocation::Panel {
        members: vec![crate::engine::tests::member(
            "solo",
            logging_succeed_command(&log, &work_findings_refusal_result()),
        )],
        aggregate: crate::bundle::Aggregate::UnanimousPass,
    });
    let events = drive_replay_case(dir.path(), body, &[]);
    assert_parked_unboxed(
        &events,
        &[
            "the result was refused:",
            "panel member 'solo' reach is not proven to be its worktree",
        ],
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        1,
        "solo unboxed findings-refused panel member must not be replayed"
    );
}

#[test]
fn worktree_only_refused_sequence_step_and_settled_seat_panel_emit_worktree_only_failure() {
    use crate::bundle::{Aggregate, Invocation};
    use crate::engine::tests::member;

    // 1. sequence.rs:861 — refused worktree-only sequence step emits worktree_only_failure.
    let seq_dir = tempfile::tempdir().unwrap();
    let first = crate::engine::verdict::tests::driver(&json!({"result": "rogue"}));
    let second = crate::engine::verdict::tests::driver(&json!({"result": "complete"}));
    let seq_events = drive_replay_case(
        seq_dir.path(),
        drafted_then_complete_sequence(first, second),
        &["work:first"],
    );
    let seq_failed: Vec<_> = seq_events
        .iter()
        .filter(|e| e.event_type == EventType::EffectFailed)
        .collect();
    assert_eq!(seq_failed.len(), 2, "{seq_events:?}");
    for event in seq_failed {
        assert_eq!(
            event.payload["replay"],
            json!({"basis": "worktree_only_failure"}),
            "refused worktree-only sequence step must carry worktree_only_failure"
        );
    }

    // 2. panel.rs:703 — failed worktree-only seat-level panel with settled member
    //    emits worktree_only_failure (never absent and never pre_session_refusal).
    let panel_dir = tempfile::tempdir().unwrap();
    let ran_log = panel_dir.path().join("ran.log");
    let panel_body = SeatBody::Invocation(Invocation::Panel {
        members: vec![
            member(
                "ran",
                logging_succeed_command(&ran_log, &json!({"result": "pass"})),
            ),
            member("unspawned", vec!["/nonexistent/brokkr-434-driver".into()]),
        ],
        aggregate: Aggregate::UnanimousPass,
    });
    let panel_events = drive_replay_case(panel_dir.path(), panel_body, &["work:ran"]);
    let panel_failed: Vec<_> = panel_events
        .iter()
        .filter(|e| e.event_type == EventType::EffectFailed)
        .collect();
    assert_eq!(panel_failed.len(), 2, "{panel_events:?}");
    for event in panel_failed {
        assert_eq!(event.payload["settled_members"]["ran"]["result"], "pass");
        assert_eq!(
            event.payload["replay"],
            json!({"basis": "worktree_only_failure"}),
            "seat panel with settled member must carry worktree_only_failure"
        );
    }
}

fn seal_test_events(rows: &[(EventType, Value)]) -> Vec<EventEnvelope> {
    let mut prev = brokkr_core::canonical::ZERO_HASH.to_string();
    rows.iter()
        .enumerate()
        .map(|(i, (event_type, payload))| {
            let seq = (i + 1) as u64;
            let env = EventEnvelope {
                run_id: "run-1".into(),
                seq,
                event_id: format!("ev-{seq}"),
                event_schema_version: brokkr_core::envelope::EVENT_SCHEMA_VERSION,
                event_type: *event_type,
                payload: payload.clone(),
                causation_id: (seq > 1).then(|| format!("ev-{}", seq - 1)),
                correlation_id: "run-1".into(),
                attempt_id: None,
                recorded_at: "2026-12-06T00:00:00Z".into(),
                previous_hash: prev.clone(),
                event_hash: String::new(),
            }
            .sealed();
            prev.clone_from(&env.event_hash);
            env
        })
        .collect()
}

#[test]
fn next_effect_identity_covers_every_operator_retry_branch() {
    let started = (
        EventType::RunStarted,
        json!({"feature": "f", "manifest": {"replay": {"work": "deduplicates"}}}),
    );
    let state = brokkr_core::fold::fold(&seal_test_events(std::slice::from_ref(&started))).unwrap();

    // 1. Fresh request hits RunStarted / TransitionDecided / PhaseEntered before retry -> fresh.
    for boundary in [
        vec![started.clone()],
        vec![started.clone(), (EventType::TransitionDecided, json!({}))],
        vec![
            started.clone(),
            (EventType::PhaseEntered, json!({"phase": "work"})),
        ],
    ] {
        let fresh = seal_test_events(&boundary);
        let (_id, key) = super::next_effect_identity(&fresh, "run-1", &state, "work", None);
        assert_eq!(key, format!("run-1:{}", state.seq + 1));
    }

    // 2. Unaccepted retry, mismatched command_id, non-retry command, and pre-retry EffectRequested.
    let rejected = seal_test_events(&[
        started.clone(),
        (
            EventType::EffectRequested,
            json!({"phase": "work", "effect_id": "e0", "idempotency_key": "run-1:2"}),
        ),
        (
            EventType::OperatorCommanded,
            json!({"command_id": "c-wrong", "command": "retry"}),
        ),
        (
            EventType::OperatorCommanded,
            json!({"command_id": "c-stop", "command": "stop"}),
        ),
        (EventType::OperatorAccepted, json!({"command_id": "c-stop"})),
        (
            EventType::OperatorCommanded,
            json!({"command_id": "c-unaccepted", "command": "retry"}),
        ),
    ]);
    let (_id, key) = super::next_effect_identity(&rejected, "run-1", &state, "work", None);
    assert_eq!(key, format!("run-1:{}", state.seq + 1));

    // 3. Accepted retry skips earlier commands, phase entries, other phases, and incomplete requests,
    //    then reuses the matching work EffectRequested identity.
    let reused_events = seal_test_events(&[
        started.clone(),
        (
            EventType::EffectRequested,
            json!({"phase": "work", "effect_id": "eff-keep", "idempotency_key": "run-1:9"}),
        ),
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (EventType::TransitionDecided, json!({})),
        (
            EventType::OperatorCommanded,
            json!({"command_id": "old", "command": "retry"}),
        ),
        (EventType::OperatorAccepted, json!({"command_id": "old"})),
        (
            EventType::EffectRequested,
            json!({"phase": "review", "effect_id": "other", "idempotency_key": "run-1:5"}),
        ),
        (EventType::EffectRequested, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"phase": "work", "effect_id": "missing-key"}),
        ),
        (
            EventType::OperatorCommanded,
            json!({"command_id": "c-ok", "command": "retry"}),
        ),
        (EventType::OperatorAccepted, json!({"command_id": "c-ok"})),
    ]);
    assert_eq!(
        super::next_effect_identity(&reused_events, "run-1", &state, "work", None),
        ("eff-keep".to_string(), "run-1:9".to_string())
    );

    // 4. Accepted retry with no prior EffectRequested falls through to fresh identity.
    let empty_retry = seal_test_events(&[
        started,
        (
            EventType::OperatorCommanded,
            json!({"command_id": "c-ok", "command": "retry"}),
        ),
        (EventType::OperatorAccepted, json!({"command_id": "c-ok"})),
    ]);
    let (_id, key) = super::next_effect_identity(&empty_retry, "run-1", &state, "work", None);
    assert_eq!(key, format!("run-1:{}", state.seq + 1));
}
