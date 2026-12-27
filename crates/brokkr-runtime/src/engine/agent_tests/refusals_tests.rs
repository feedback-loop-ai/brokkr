use super::*;
use crate::engine::effect_replay::tests::with_worktree_reach;
use crate::engine::resume_tests::{bundle, driver, offers, received, seat};
use crate::engine::tests::{git_commit, member, unanimous_panel_step};
use brokkr_core::fold::Status;
use brokkr_core::policy::Machine;
use brokkr_store::ports::CoordinationStore;

fn entry(member: Value) -> Value {
    json!({
        "member": member, "provider": "codex", "route": "second",
        "class": "rate_limit", "words": "usage_limit_exceeded", "status": 429
    })
}

#[test]
fn the_chain_counts_each_refusal_event_once_and_rebuilds_after_restart() {
    let mut both = failure("effect", json!([null, "other"]));
    both.payload["refused_after_start"] = json!([entry(Value::Null), entry(json!("step:m"))]);
    let refusal = event(
        EventType::EffectFailed,
        json!({
            "effect_id": "effect", "attempt_id": "next", "error": "failed",
            "refused_after_start": [entry(Value::Null)]
        }),
    );
    let events = vec![both, refusal];
    let failures = ChainFailures::read(&events, "effect").unwrap();
    assert_eq!(chain_index(&failures, &None, 5), 2);
    assert_eq!(chain_index(&failures, &None, 2), 1);
    assert_eq!(chain_index(&failures, &Some("step:m".into()), 5), 1);
    assert_eq!(chain_index(&failures, &Some("other".into()), 5), 1);

    let body = Invocation::Single {
        role_path: "role.md".into(),
        command: Vec::new(),
        written: Vec::new(),
        class: SeatClass::Work,
        candidates: ["one", "two", "three"]
            .map(|model| candidate("worker", model))
            .into(),
    };
    let pick = |history: &[EventEnvelope]| {
        let failures = ChainFailures::read(history, "effect").unwrap();
        let (selection, provenance, _) =
            select_candidates(&failures, ExecutableBody::Invocation(&body));
        (
            selection.get(&None).unwrap().model.clone(),
            provenance.unwrap()[0]["chain_index"].clone(),
        )
    };
    let reopened: Vec<EventEnvelope> =
        serde_json::from_slice(&serde_json::to_vec(&events).unwrap()).unwrap();
    assert_eq!(pick(&events), ("three".into(), json!(2)));
    assert_eq!(pick(&reopened), pick(&events));
}

#[test]
fn the_started_refusal_predicate_requires_a_settled_provider_failure() {
    use crate::engine::selection::refused_after_start;
    let failed = AttemptOutcome::Failed {
        error: "refused".into(),
    };
    let mut report = unaccepted_report(failed.clone());
    report.refusal = Some(Box::new(brokkr_protocol::PreSessionRefusal::from_parts(
        brokkr_protocol::RefusalClass::Other,
        "model_not_found".into(),
        None,
        None,
    )));
    assert!(failed_to_start(&report));
    assert_eq!(refused_after_start(&report), None);
    report.checkpoints.push(json!({"step":"turn-started"}));
    assert!(!failed_to_start(&report));
    assert_eq!(refused_after_start(&report), report.refusal.as_deref());
    report.checkpoints.clear();
    report.accepted = true;
    assert_eq!(refused_after_start(&report), report.refusal.as_deref());
    for invalid in [
        AttemptReport {
            deadline_killed: true,
            ..report.clone()
        },
        AttemptReport {
            refused: Some(failed),
            ..report.clone()
        },
        AttemptReport {
            cleanup: Cleanup::Unresolved {
                reason: brokkr_protocol::process::Unsettled::Stdout,
            },
            ..report.clone()
        },
        AttemptReport {
            refusal: None,
            ..report.clone()
        },
        AttemptReport {
            outcome: AttemptOutcome::Succeeded { result: json!({}) },
            ..report
        },
    ] {
        assert_eq!(refused_after_start(&invalid), None);
    }
}

#[test]
fn the_fold_does_not_consult_refused_after_start() {
    let mut events = vec![
        event(EventType::RunStarted, json!({"feature":"f"})),
        event(EventType::PhaseEntered, json!({"phase":"work"})),
        event(
            EventType::EffectRequested,
            json!({"effect_id":"e","seat":"work","input_digest":"d"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id":"e","attempt_id":"a"}),
        ),
        event(
            EventType::EffectFailed,
            json!({"effect_id":"e","attempt_id":"a","error":"failed"}),
        ),
    ];
    for (index, event) in events.iter_mut().enumerate() {
        event.seq = index as u64 + 1;
    }
    let plain = fold(&events).unwrap();
    events[4].payload["refused_after_start"] = json!([entry(Value::Null)]);
    let recorded = fold(&events).unwrap();
    assert_eq!(recorded.run.cursor(), plain.run.cursor());
    assert_eq!(
        recorded.run.cursor(),
        Some(&Cursor::ExecuteEffect {
            effect_id: "e".into(),
            seat: "work".into(),
            failed_attempts: 1
        })
    );
}

#[test]
fn an_unreadable_started_refusal_parks_by_name() {
    let (_dir, mut engine) = engine(single_body(vec!["unused".into()]));
    engine.drive_once().unwrap();
    engine.drive_once().unwrap();
    let events = engine.store.load(&engine.run_id).unwrap();
    let effect = events.last().unwrap().payload["effect_id"]
        .as_str()
        .unwrap();
    let attempt = Some("attempt".to_string());
    engine
        .append(
            EventType::EffectStarted,
            json!({"effect_id":effect,"attempt_id":"attempt"}),
            attempt.clone(),
        )
        .unwrap();
    for bad in [Value::Null, json!([]), json!([{"member":null}]), {
        let mut extra = entry(Value::Null);
        extra["retry_after_seconds"] = json!(1);
        json!([extra])
    }] {
        let event = event(EventType::EffectFailed, json!({"refused_after_start": bad}));
        assert!(matches!(refusal_after_start::read(&event),
            Err(refusal_after_start::Unreadable { seq }) if seq == event.seq));
    }
    let mut malformed = entry(Value::Null);
    malformed["class"] = json!("unknown");
    let failure = engine
        .append(
            EventType::EffectFailed,
            json!({
                "effect_id":effect,"attempt_id":"attempt","error":"failed",
                "refused_after_start": [malformed]
            }),
            attempt,
        )
        .unwrap();

    let effect_id = effect.to_string();
    let expected = format!("refusing to execute effect {effect_id}: event {} field 'refused_after_start' does not read as effect-refused-after-start/v1", failure.seq);
    assert!(matches!(refusal_after_start::read(&failure),
        Err(refusal_after_start::Unreadable { seq }) if seq == failure.seq));
    let before_park = engine.store.load(&engine.run_id).unwrap();
    let current = fold(&before_park).unwrap();
    let end = engine.drive().unwrap();
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    assert_eq!(
        end.state.run.park_reason().map(|reason| reason.as_str()),
        Some(expected.as_str())
    );

    // Direct dispatch also refuses the unreadable entry and parks by name.
    let (_dir2, mut direct) = super::tests::engine(single_body(vec!["unused".into()]));
    direct
        .execute(&before_park, &current, &effect_id, "work")
        .unwrap();
    let parked = fold(&direct.store.load(&direct.run_id).unwrap()).unwrap();
    assert_eq!(parked.run.status(), Status::AwaitingOperator);
    assert_eq!(
        parked.run.park_reason().map(|reason| reason.as_str()),
        Some(expected.as_str())
    );
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Single,
    Panel,
    Step,
    StepPanel,
}

fn work_candidate(model: &str, command: Vec<String>) -> Candidate {
    templated(Candidate::test_stub(
        "worker", "codex", model, None, command,
    ))
}

fn work_links(dir: &Path, typed: bool, success: &str) -> Vec<Candidate> {
    let mut first = driver(dir, "first", &["fail", success]);
    if typed {
        let mut refusal = entry(Value::Null);
        refusal.as_object_mut().unwrap().remove("member");
        refusal["retry_after_seconds"] = json!(1);
        let prefix = format!("\"refusal\":{refusal},\"error\":\"a first look\"");
        first[2] = first[2].replace("\"error\":\"a first look\"", &prefix);
    }
    vec![
        work_candidate("first", first),
        work_candidate("second", driver(dir, "second", &[success])),
    ]
}

impl Shape {
    fn body(self, dir: &Path, typed: bool) -> (SeatBody, Vec<&'static str>, Value) {
        let success = match self {
            Self::Single | Self::Step => "complete",
            Self::Panel | Self::StepPanel => "pass",
        };
        let candidates = work_links(dir, typed, success);
        let command = candidates[0].argv.clone();
        match self {
            Self::Single => (
                SeatBody::Invocation(Invocation::Single {
                    role_path: "role.md".into(),
                    command,
                    candidates,
                    written: Vec::new(),
                    class: SeatClass::Work,
                }),
                vec!["work"],
                Value::Null,
            ),
            Self::Step => (
                SeatBody::Sequence {
                    steps: vec![uncompiled_sequence_step! {
                        name: "check".into(), results: vec!["complete".into()], class: SeatClass::Work,
                        body: StepBody::Invocation(Invocation::Single {
                            role_path: "role.md".into(), command, candidates, written: Vec::new(), class: (),
                        }),
                    }],
                },
                vec!["work:check"],
                json!("check"),
            ),
            Self::Panel | Self::StepPanel => self.panel(dir, candidates),
        }
    }

    fn panel(self, dir: &Path, candidates: Vec<Candidate>) -> (SeatBody, Vec<&'static str>, Value) {
        let mut refused = member("z", candidates[0].argv.clone());
        refused.candidates = candidates;
        let mut peer = member("a", Vec::new());
        peer.candidates = vec![
            work_candidate("peer", driver(dir, "peer", &["pass"])),
            work_candidate("unused", driver(dir, "unused", &["pass"])),
        ];
        let members = vec![refused, peer];
        if matches!(self, Self::StepPanel) {
            (
                SeatBody::Sequence {
                    steps: vec![unanimous_panel_step("check", members)],
                },
                vec!["work:check:z", "work:check:a"],
                json!("check:z"),
            )
        } else {
            (
                SeatBody::Invocation(Invocation::Panel {
                    members,
                    aggregate: Aggregate::UnanimousPass,
                }),
                vec!["work:z", "work:a"],
                json!("z"),
            )
        }
    }
}

fn running(dir: &Path, body: SeatBody, reach: &[&str]) -> Engine {
    let mut work = seat(body, &["complete", "pass"], 2);
    work.limits.timeout_seconds = 30;
    let seats = [("work".into(), work)].into();
    let mut bundle = with_worktree_reach(bundle(dir, seats), reach);
    bundle.machine = Machine::from_table(&json!({
        "phases":["work","done"], "initial":"work", "terminal":["done"],
        "rules":[
            {"id":"COMPLETE","from":"work","result":"complete","next":"done","reason":"done"},
            {"id":"PASS","from":"work","result":"pass","next":"done","reason":"done"}
        ]
    }))
    .unwrap();
    git_commit(&dir.join("work"), "base");
    let store = Store::open(&dir.join("forge.db")).unwrap();
    Engine::start(store, bundle, "fallback", Some(dir.join("work")))
        .unwrap()
        .with_cooldown_host(crate::engine::cooldown::tests::host(dir, 1, 5))
}

fn restart_after_first_failure(mut engine: Engine, dir: &Path) -> Engine {
    for _ in 0..3 {
        assert!(engine.drive_once().unwrap().is_none());
    }
    let events = engine.store.load(&engine.run_id).unwrap();
    let terminal = events.last().unwrap();
    assert_eq!(
        terminal.event_type,
        EventType::EffectFailed,
        "first attempt: {}",
        terminal.payload
    );
    let bundle = engine.bundle.clone();
    let run_id = engine.run_id.clone();
    let repo = engine.repo.clone();
    drop(engine);
    let store = Store::open(&dir.join("forge.db")).unwrap();
    Engine::resume(store, bundle, &run_id, Some(repo))
        .unwrap()
        .with_cooldown_host(crate::engine::cooldown::tests::host(dir, 1, 5))
}

fn started(events: &[EventEnvelope]) -> Vec<&Value> {
    events
        .iter()
        .filter(|event| event.event_type == EventType::EffectStarted)
        .map(|event| &event.payload["provenance"])
        .collect()
}

#[test]
fn a_started_refusal_advances_only_its_site_without_waiting_or_offering_its_session() {
    crate::engine::tests::own_engine!();
    for shape in [Shape::Single, Shape::Panel, Shape::Step, Shape::StepPanel] {
        let dir = tempfile::tempdir().unwrap();
        let (body, sites, tag) = shape.body(dir.path(), true);
        let mut engine = running(dir.path(), body, &sites);
        if matches!(shape, Shape::Single) {
            engine = restart_after_first_failure(engine, dir.path());
        }
        let status = engine.drive().unwrap().state.run.status();
        let events = engine.store.load(&engine.run_id).unwrap();
        assert_eq!(status, Status::Completed, "{shape:?}: {events:?}");
        let failure = events
            .iter()
            .find(|event| event.event_type == EventType::EffectFailed)
            .unwrap();
        assert_eq!(failure.payload["refused_after_start"], json!([entry(tag)]));
        for key in ["start_failure", "start_failure_sites", "refused", "waits"] {
            assert_eq!(failure.payload.get(key), None, "{shape:?} {key}");
        }
        let attempts = started(&events);
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0][0]["chain_index"], 0);
        assert_eq!(attempts[1][0]["chain_index"], 1);
        assert_eq!(attempts[1][0]["model"], "second");
        assert_eq!(offers(&received(dir.path(), "first")), [None]);
        assert_eq!(offers(&received(dir.path(), "second")), [None]);
        if sites.len() > 1 {
            assert_eq!(attempts[1][1]["model"], "peer");
            assert_eq!(attempts[1][1]["chain_index"], 0);
            assert_eq!(offers(&received(dir.path(), "peer")).len(), 2);
            assert!(received(dir.path(), "unused").is_empty());
        }
        assert!(events
            .iter()
            .all(|event| event.payload.get("probes").is_none()));
        let store = Store::open(&dir.path().join("forge.db")).unwrap();
        assert!(brokkr_store::ports::SqlitePorts::new(&store)
            .active_cooldowns("2026-01-01T00:00:00Z")
            .unwrap()
            .is_empty());
    }
}

#[test]
fn a_started_failure_still_obeys_reach_and_untyped_failures_keep_their_model() {
    crate::engine::tests::own_engine!();
    for (typed, worktree_only, event_type, status) in [
        (false, true, EventType::EffectFailed, Status::Completed),
        (
            true,
            false,
            EventType::EffectIndeterminate,
            Status::AwaitingOperator,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (body, sites, _) = Shape::Single.body(dir.path(), typed);
        let reach = if worktree_only { sites.as_slice() } else { &[] };
        let mut engine = running(dir.path(), body, reach);
        let end = engine.drive().unwrap();
        let events = engine.store.load(&engine.run_id).unwrap();
        assert_eq!(
            end.state.run.status(),
            status,
            "typed={typed} worktree_only={worktree_only}: {events:?}"
        );
        let failure = events
            .iter()
            .find(|event| event.event_type == event_type)
            .unwrap();
        assert_eq!(failure.payload.get("refused_after_start"), None);
        let indexes: Vec<_> = started(&events)
            .into_iter()
            .map(|list| list[0]["chain_index"].as_u64().unwrap())
            .collect();
        assert_eq!(indexes, if worktree_only { vec![0, 0] } else { vec![0] });
        assert!(received(dir.path(), "second").is_empty());
    }
}
