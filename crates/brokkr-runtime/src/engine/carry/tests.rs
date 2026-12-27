use super::record::{PanelRecord, RetryArgs};
use super::*;
use crate::bundle::{Aggregate, MemberLaw};
use crate::engine::tests::{engine, git_commit, member, report, state};
use crate::engine::{Cursor, SeatBody};

/// The fixture panel's two members, `a` and `b`, joined under `aggregate`.
fn two_members(aggregate: Aggregate) -> PanelJoin {
    PanelJoin::open(aggregate, &["a", "b"])
}
use crate::envelope_builder::EnvelopeBuilder;
use brokkr_core::findings::EngineMarker;
use brokkr_protocol::AttemptReport;
use serde_json::json;

fn event(seq: u64, kind: brokkr_core::EventType, payload: Value) -> EventEnvelope {
    EnvelopeBuilder::new(kind, payload).seq(seq).build()
}

fn subject(runtime: &Engine, state: &RunState, result: Value) -> Vec<EventEnvelope> {
    let input = runtime.seat_input(state, "work", "source").unwrap();
    let span = PanelSpan::open(&runtime.repo);
    let record = PanelRecord {
        span,
        settled_members: [(Tag("a".into()), result)].into_iter().collect(),
    };
    let mut terminal = json!({"effect_id":"source", "attempt_id":"settled", "reason":"b vanished"});
    record.stamp(&mut terminal);
    vec![
        event(
            1,
            brokkr_core::EventType::PhaseEntered,
            json!({"phase":"work"}),
        ),
        event(
            2,
            brokkr_core::EventType::EffectRequested,
            json!({"phase":"work", "effect_id":"source", "input_digest":brokkr_core::canonical::sha256_hex(&input)}),
        ),
        event(
            3,
            brokkr_core::EventType::EffectStarted,
            json!({"effect_id":"source", "attempt_id":"settled", "driver":"panel"}),
        ),
        event(4, brokkr_core::EventType::EffectIndeterminate, terminal),
    ]
}

/// `events` with the engine's own marker settling member `a` of attempt
/// `settled` before its terminal, as the current writer journals it; a
/// [`subject`] alone is a released engine's row, which carries none.
fn marked(mut events: Vec<EventEnvelope>) -> Vec<EventEnvelope> {
    let terminal = events.pop().unwrap();
    let marker = EngineMarker::MemberFinished.record(json!({"member":"a", "outcome":"succeeded"}));
    let payload = json!({"effect_id":"source", "attempt_id":"settled", "checkpoint":marker});
    let checkpointed = brokkr_core::EventType::EffectCheckpointed;
    events.push(event(terminal.seq, checkpointed, payload));
    events.push(event(
        terminal.seq + 1,
        terminal.event_type,
        terminal.payload,
    ));
    events
}

/// Fix round 0109a1r6, W2: a partial retry carries a settled member's
/// findings as the new aggregate's keyed findings only beside the engine's
/// mark for its source attempt and member. A same-manifest released row,
/// unmarked, keeps its result word; its `covered` and stamped-looking
/// finding stay unverified and never key the new aggregate. The current
/// writer's marked member carries its finding as a verdict.
#[test]
fn a_carried_members_findings_key_the_aggregate_only_beside_the_engines_mark() {
    let (_dir, runtime, initial) = panel_fixture();
    let finding = json!({"site":"a".repeat(64), "id":"planted", "file":"a.rs", "summary":"s",
                         "severity":"low", "security":false});
    let covered = json!({"kind":"head", "head":"c".repeat(40), "dirty":false});
    let settled = json!({"result":"residual", "covered":covered, "findings":[finding]});
    for (mark, keyed) in [(false, None), (true, Some(json!([finding])))] {
        let events = subject(&runtime, &initial, settled.clone());
        let events = if mark { marked(events) } else { events };
        let facts = observed(&runtime, &initial, &events, u64::MAX);
        let plan = carry_plan(&facts, &[Tag("b".into())]).unwrap();
        let span = PanelSpan::open(&runtime.repo);
        let fresh = vec![("b".into(), success(json!({"result":"clean"})))];
        let members = (fresh, Stamped::new());
        let carried = outcome_under(
            &two_members(Aggregate::ReviewPanel),
            Some(&plan),
            members,
            &span,
            "retry",
        );
        let AttemptOutcome::Succeeded { result } = carried.unwrap().outcome() else {
            panic!("the carried panel succeeds");
        };
        assert_eq!(result["result"], "residual", "{mark}: {result}");
        assert_eq!(result.get("findings"), keyed.as_ref(), "{mark}: {result}");
        assert_eq!(result.get("covered"), None, "{mark}: {result}");
    }
}

fn panel_fixture() -> (tempfile::TempDir, Engine, RunState) {
    let body = SeatBody::Invocation(Invocation::Panel {
        members: vec![
            member("a", vec!["unused".into()]),
            member("b", vec!["unused".into()]),
        ],
        aggregate: Aggregate::ReviewPanel,
    });
    let (dir, runtime) = engine(body);
    let initial = state(Some("work"), Cursor::RequestEffect);
    git_commit(&runtime.repo, "base");
    (dir, runtime, initial)
}

#[test]
fn the_rule_preserves_the_aggregate_and_checks_identity_and_selection() {
    let (_dir, runtime, initial) = panel_fixture();
    let result = json!({"result":"residual", "inputs":{"has_security_residual":true,"max_residual_severity":"low"}, "notes":"kept"});
    let events = subject(&runtime, &initial, result.clone());
    let attempts = facts::read_visit(&events, &initial, u64::MAX).unwrap();
    let mut facts = runtime.carry_facts(&events, &initial, attempts).unwrap();
    let plan = carry_plan(&facts, &[Tag("b".into())]).unwrap();
    assert_eq!(plan.fresh(), [Tag("b".into())]);
    assert_eq!(plan.carried()[0].attempt_id, "settled");
    let clean = json!({"result":"clean"});
    let fresh = || {
        vec![(
            "b".into(),
            report(
                AttemptOutcome::Succeeded {
                    result: clean.clone(),
                },
                "",
            ),
        )]
    };
    let full = vec![
        (
            "a".into(),
            report(
                AttemptOutcome::Succeeded {
                    result: result.clone(),
                },
                "",
            ),
        ),
        (
            "b".into(),
            report(
                AttemptOutcome::Succeeded {
                    result: clean.clone(),
                },
                "",
            ),
        ),
    ];
    let span = PanelSpan::open(&runtime.repo);
    let joined = outcome_under(
        &two_members(Aggregate::ReviewPanel),
        Some(&plan),
        (fresh(), Stamped::new()),
        &span,
        "carrying",
    )
    .unwrap()
    .outcome();
    let full = (full, Stamped::new());
    let complete = outcome_under(
        &two_members(Aggregate::ReviewPanel),
        None,
        full,
        &span,
        "full",
    )
    .unwrap()
    .outcome();
    assert_eq!(
        serde_json::to_value(joined).unwrap(),
        serde_json::to_value(complete).unwrap()
    );
    assert!(
        matches!(carry_plan(&facts, &[Tag("unknown".into())]).unwrap_err().0, Refusal::UnknownMember { name, .. } if name == "unknown")
    );
    assert!(
        matches!(carry_plan(&facts, &[Tag("b".into()), Tag("b".into())]).unwrap_err().0, Refusal::MemberTwice { tag } if tag == "b")
    );
    assert!(
        matches!(carry_plan(&facts, &[Tag("a".into())]).unwrap_err().0, Refusal::Unsettled { members } if members == "b")
    );
    facts.attempts[0].input_holds = false;
    assert!(
        matches!(carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0, Refusal::InputMoved { effects } if effects == "source")
    );
    facts.head = Some("b".repeat(40).try_into().unwrap());
    assert!(matches!(
        carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0,
        Refusal::HeadMoved { .. }
    ));
    assert_eq!(
        carry_plan(&facts, &[Tag("b".into()), Tag("a".into())])
            .unwrap()
            .fresh(),
        [Tag("a".into()), Tag("b".into())]
    );
    let mut moved = span.clone();
    moved.tree.at_end = TreeReading::Dirty;
    assert!(
        matches!(outcome_under(&two_members(Aggregate::ReviewPanel), Some(&plan), (fresh(), Stamped::new()), &moved, "carrying").unwrap(), Panelled::Refused(AttemptOutcome::Indeterminate { reason }) if reason.contains("carrying attempt 'carrying' changed its reviewed subject"))
    );
    assert!(
        matches!(plan.join((vec![], Stamped::new())), Err(EngineError::Invariant("complete carry plan", detail)) if detail == "missing fresh report")
    );
}

#[test]
fn the_record_reader_and_retry_scope_fail_closed() {
    for args in [
        json!({"members":null}),
        json!({"members":[]}),
        json!({"members":[1]}),
        json!({"other":[]}),
    ] {
        assert_eq!(
            serde_json::from_value::<RetryArgs>(args)
                .unwrap_err()
                .classify(),
            serde_json::error::Category::Data
        );
    }
    assert_eq!(
        serde_json::from_value::<RetryArgs>(json!({}))
            .unwrap()
            .members,
        None
    );
    let (_dir, runtime) = engine(crate::engine::tests::single_body(vec!["unused".into()]));
    let initial = state(Some("work"), Cursor::RequestEffect);
    for (index, field, value) in [
        (3, "tree", json!({"at_start":"fifth", "at_end":"clean"})),
        (3, "head", json!({"at_start":"invalid"})),
        (3, "head", json!({"at_start":null})),
        (3, "settled_members", json!([])),
        (2, "carried", json!([{"member":"a"}])),
    ] {
        let mut events = subject(&runtime, &initial, json!("opaque result"));
        events[index].payload[field] = value;
        assert!(
            matches!(facts::read_visit(&events, &initial, u64::MAX), Err(CarryRefusal(Refusal::RecordUnread { field: bad, .. })) if bad == field)
        );
    }
    let events = vec![
        event(
            1,
            brokkr_core::EventType::OperatorCommanded,
            json!({"command_id":"retry", "command":"retry", "args":{"members":["b"]}}),
        ),
        event(
            2,
            brokkr_core::EventType::OperatorAccepted,
            json!({"command_id":"retry"}),
        ),
        event(
            3,
            brokkr_core::EventType::EffectRequested,
            json!({"effect_id":"one"}),
        ),
        event(
            4,
            brokkr_core::EventType::EffectRequested,
            json!({"effect_id":"two"}),
        ),
    ];
    assert_eq!(
        facts::scope(&events, "one").unwrap(),
        Some((3, vec![Tag("b".into())]))
    );
    assert_eq!(facts::scope(&events, "two").unwrap(), None);
}

#[test]
fn shape_head_and_tree_refusals_are_ordered_before_the_inputs() {
    let (_dir, mut facts) = clean_facts();
    let names = [Tag("b".into())];
    let shape = std::mem::replace(
        &mut facts.shape,
        facts::PanelShape::NoPanel {
            phase: "work".into(),
        },
    );
    assert!(
        matches!(carry_plan(&facts, &[Tag("unknown".into())]).unwrap_err().0, Refusal::NoPanel { phase } if phase == "work")
    );
    facts.shape = facts::PanelShape::StepFollows {
        step: "later".into(),
        first: "first".into(),
    };
    assert!(
        matches!(carry_plan(&facts, &[Tag("unknown".into())]).unwrap_err().0, Refusal::PanelStepFollows { step, first } if step == "later" && first == "first")
    );
    facts.shape = shape;
    facts.attempts[0].succeeded = true;
    assert!(
        matches!(carry_plan(&facts, &names).unwrap_err().0, Refusal::Shape { why: Shape::Succeeded { park_reason, .. } } if park_reason == "no park follows it")
    );
    facts.attempts[0].park_reason = Some("original park".into());
    assert!(
        matches!(carry_plan(&facts, &names).unwrap_err().0, Refusal::Shape { why: Shape::Succeeded { park_reason, .. } } if park_reason == "original park")
    );
    facts.attempts[0].succeeded = false;
    let record = facts.attempts[0].record.take().unwrap();
    assert!(matches!(
        carry_plan(&facts, &names).unwrap_err().0,
        Refusal::Shape {
            why: Shape::NoAttemptEnded { .. }
        }
    ));
    facts.attempts[0].record = Some(PanelRecord {
        settled_members: BTreeMap::new(),
        ..record.clone()
    });
    assert!(matches!(
        carry_plan(&facts, &names).unwrap_err().0,
        Refusal::Shape {
            why: Shape::NoRecord { .. }
        }
    ));
    facts.attempts[0].record = Some(record);
    facts.attempts[0].input_holds = false;
    let head = facts.head.take().unwrap();
    facts.tree = TreeReading::Dirty;
    assert!(matches!(
        carry_plan(&facts, &names).unwrap_err().0,
        Refusal::NoHead { .. }
    ));
    facts.head = Some(head);
    assert!(matches!(
        carry_plan(&facts, &names).unwrap_err().0,
        Refusal::TreeNotClean { .. }
    ));
    facts.tree = TreeReading::Clean;
    assert!(
        matches!(carry_plan(&facts, &names).unwrap_err().0, Refusal::InputMoved { effects } if effects == "source")
    );
}

fn success(result: Value) -> AttemptReport {
    report(AttemptOutcome::Succeeded { result }, "")
}

/// Fix round 0109a1r3, L1: the panel's record journals each settled
/// member with the findings it was admitted with, written back at the
/// journal's boundary, so a later attempt carries them.
#[test]
fn the_panel_record_journals_each_member_with_its_typed_findings() {
    let journaled = json!({"result":"residual", "findings":[{"site":"a".repeat(64), "id":"x",
                           "file":"a.rs", "summary":"s", "severity":"low", "security":false}]});
    let mut admitted = journaled.clone();
    let stamped = [("a".into(), MemberFindings::taken_from(&mut admitted))].into();
    let reports = [
        ("a".into(), success(admitted)),
        ("b".into(), success(json!({"result":"clean"}))),
    ];
    let settled = record::settled_members((&reports, &stamped), Some("p"));
    let expected = [
        (Tag("p:a".into()), journaled),
        (Tag("p:b".into()), json!({"result":"clean"})),
    ];
    assert_eq!(settled, expected.into_iter().collect());
}

#[test]
fn plan_construction_and_join_refuse_incomplete_sets() {
    let tags = [Tag("a".into()), Tag("b".into())];
    for entries in [
        vec![Contribution::Fresh(tags[0].clone())],
        vec![
            Contribution::Fresh(tags[1].clone()),
            Contribution::Fresh(tags[0].clone()),
        ],
        vec![
            Contribution::Fresh(tags[0].clone()),
            Contribution::Fresh(Tag("foreign".into())),
        ],
    ] {
        assert!(matches!(CarryPlan::new(&tags, entries, None, None),
            Err(EngineError::Invariant("complete carry plan", detail))
                if detail == "contributions differ from declared members"));
    }
    let repeated = [tags[0].clone(), tags[0].clone()];
    assert!(matches!(CarryPlan::new(&repeated,
        repeated.iter().cloned().map(Contribution::Fresh).collect(), None, None),
        Err(EngineError::Invariant("complete carry plan", detail)) if detail == "duplicate contribution"));
    let plan = CarryPlan::new(
        &tags,
        tags.iter().cloned().map(Contribution::Fresh).collect(),
        None,
        None,
    )
    .unwrap();
    let verdict = json!({"result":"pass"});
    let reports = || {
        vec![
            ("b".into(), success(verdict.clone())),
            ("a".into(), success(verdict.clone())),
        ]
    };
    assert_eq!(
        plan.join((reports(), Stamped::new()))
            .unwrap()
            .0
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    for (reports, expected) in [
        (vec![], "missing fresh report"),
        (
            vec![
                ("a".into(), success(verdict.clone())),
                ("a".into(), success(verdict.clone())),
            ],
            "duplicate fresh report",
        ),
        (
            {
                let mut reports = reports();
                reports.push(("c".into(), success(verdict.clone())));
                reports
            },
            "foreign fresh report",
        ),
    ] {
        assert!(
            matches!(plan.join((reports, Stamped::new())), Err(EngineError::Invariant("complete carry plan", detail)) if detail == expected)
        );
    }
}

#[test]
fn both_aggregates_keep_opaque_and_settled_verdicts_in_declared_order() {
    let (_dir, runtime, initial) = panel_fixture();
    for (aggregate, verdict, expected) in [
        (
            Aggregate::ReviewPanel,
            json!({"result":"residual", "notes":"keep"}),
            "residual",
        ),
        (
            Aggregate::UnanimousPass,
            json!({"result":"fail", "notes":"keep"}),
            "fail",
        ),
        (
            Aggregate::ReviewPanel,
            json!("opaque"),
            "__member-schema-invalid__",
        ),
        (
            Aggregate::ReviewPanel,
            json!({"result":"residual", "findings":[{"site":"a".repeat(64), "id":"x",
                   "file":"a.rs", "summary":"s", "severity":"low", "security":false}]}),
            "residual",
        ),
    ] {
        let events = marked(subject(&runtime, &initial, verdict.clone()));
        let facts = observed(&runtime, &initial, &events, u64::MAX);
        let plan = carry_plan(&facts, &[Tag("b".into())]).unwrap();
        let fresh = json!({"result":if matches!(aggregate, Aggregate::ReviewPanel) {"clean"} else {"pass"}});
        let span = PanelSpan::open(&runtime.repo);
        let carried = outcome_under(
            &two_members(aggregate),
            Some(&plan),
            (vec![("b".into(), success(fresh.clone()))], Stamped::new()),
            &span,
            "two",
        )
        .unwrap()
        .outcome();
        // The full panel's member `a` as admission hands it on: its
        // findings typed beside a payload that no longer carries them.
        let mut admitted = verdict.clone();
        let stamped = [("a".into(), MemberFindings::taken_from(&mut admitted))].into();
        let full = outcome_under(
            &two_members(aggregate),
            None,
            (
                vec![
                    ("a".into(), success(admitted)),
                    ("b".into(), success(fresh)),
                ],
                stamped,
            ),
            &span,
            "one",
        )
        .unwrap()
        .outcome();
        if let Some(findings) = verdict.get("findings") {
            assert!(
                matches!(&carried, AttemptOutcome::Succeeded { result } if result["findings"] == *findings)
            );
        }
        assert_eq!(
            serde_json::to_value(&carried).unwrap(),
            serde_json::to_value(full).unwrap()
        );
        assert!(
            matches!(carried, AttemptOutcome::Succeeded { result } if result["result"] == expected)
        );
    }
}

#[test]
fn the_span_is_checked_before_join_only_when_a_verdict_is_carried() {
    let (_dir, runtime, initial) = panel_fixture();
    let events = subject(&runtime, &initial, json!({"result":"clean"}));
    let facts = observed(&runtime, &initial, &events, u64::MAX);
    let carried = carry_plan(&facts, &[Tag("b".into())]).unwrap();
    let fresh = carry_plan(&facts, &[Tag("b".into()), Tag("a".into())]).unwrap();
    let original = PanelSpan::open(&runtime.repo);
    for change in 0..4 {
        let mut span = original.clone();
        match change {
            0 => span.head.at_end = Some("b".repeat(40).try_into().unwrap()),
            1 => span.head.at_start = None,
            2 => span.tree.at_start = TreeReading::Dirty,
            3 => span.tree.at_end = TreeReading::Dirty,
            _ => unreachable!(),
        }
        let observations =
            serde_json::to_string(&(&span, carried.subject.as_ref().unwrap())).unwrap();
        let expected = Refusal::SubjectMoved {
            attempt: "two".into(),
            observations,
        }
        .to_string();
        assert!(
            matches!(outcome_under(&two_members(Aggregate::ReviewPanel), Some(&carried), (vec![], Stamped::new()), &span, "two").unwrap(),
            Panelled::Refused(AttemptOutcome::Indeterminate { reason }) if reason == expected)
        );
        let reports = || {
            let clean = || success(json!({"result":"clean"}));
            (
                vec![("a".into(), clean()), ("b".into(), clean())],
                Stamped::new(),
            )
        };
        let plain = outcome_under(
            &two_members(Aggregate::ReviewPanel),
            None,
            reports(),
            &span,
            "two",
        )
        .unwrap()
        .outcome();
        let all_named = outcome_under(
            &two_members(Aggregate::ReviewPanel),
            Some(&fresh),
            reports(),
            &span,
            "two",
        )
        .unwrap()
        .outcome();
        assert_eq!(
            serde_json::to_value(plain).unwrap(),
            serde_json::to_value(all_named).unwrap()
        );
    }
}

#[test]
fn a_recovery_reads_original_sources_and_the_first_park_after_success() {
    use brokkr_core::EventType::*;
    let (_dir, runtime, initial, mut events) = clean_visit();
    events.extend([
        event(5, RunParked, json!({"reason":"original park"})),
        event(6, EffectRequested, events[1].payload.clone()),
        event(7, EffectStarted, json!({"effect_id":"source", "attempt_id":"second", "carried":[{"member":"a","attempt_id":"settled"}]})),
        event(8, EffectIndeterminate, {let mut payload = events[3].payload.clone(); payload["attempt_id"] = json!("second"); payload.as_object_mut().unwrap().remove("settled_members"); payload}),
    ]);
    let facts = observed(&runtime, &initial, &events, u64::MAX);
    assert_source(&facts, "settled");
    events[3].event_type = EffectSucceeded;
    events[7].payload.as_object_mut().unwrap().remove("tree");
    events[7].payload.as_object_mut().unwrap().remove("head");
    events.extend([
        event(9, RunParked, json!({"reason":"later admission park"})),
        event(10, EffectRequested, json!({"effect_id":"next"})),
    ]);
    for cutoff in [u64::MAX, 10] {
        let facts = observed(&runtime, &initial, &events, cutoff);
        assert!(
            matches!(carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0,
            Refusal::Shape { why: Shape::Succeeded { attempt, park_reason } } if attempt == "settled" && park_reason == "original park")
        );
    }
}

#[test]
fn scope_reads_only_retry_arguments_and_keeps_the_request_bound() {
    use brokkr_core::EventType::*;
    let mut events = vec![
        event(
            1,
            OperatorCommanded,
            json!({"command_id":"r", "command":"retry", "args":{"members":["b"]}}),
        ),
        event(2, OperatorAccepted, json!({"command_id":"r"})),
        event(
            3,
            OperatorCommanded,
            json!({"command_id":"s", "command":"stop", "args":{"members":["wrong"]}}),
        ),
        event(4, OperatorAccepted, json!({"command_id":"s"})),
        event(5, EffectRequested, json!({"effect_id":"effect"})),
    ];
    assert_eq!(
        facts::scope(&events, "effect").unwrap(),
        Some((5, vec![Tag("b".into())]))
    );
    for args in [
        json!({"extra":1}),
        json!({"members":null}),
        json!({"members":[]}),
        json!({"members":"b"}),
    ] {
        events[0].payload["args"] = args;
        assert!(matches!(facts::scope(&events, "effect").unwrap_err().0,
            Refusal::RecordUnread { record: RecordId::Command(1), field, .. } if field == "args"));
    }
    events[0].payload["args"] = json!({});
    assert_eq!(facts::scope(&events, "effect").unwrap(), None);
    events[0].payload.as_object_mut().unwrap().remove("args");
    assert_eq!(facts::scope(&events, "effect").unwrap(), None);
}

#[test]
fn exact_step_tags_and_all_named_retries_obey_declared_order_before_identity() {
    let (_dir, runtime, initial, mut events) = clean_visit();
    events[3].payload["settled_members"] = json!({"p:p:x":{"result":"clean"}});
    let mut facts = observed(&runtime, &initial, &events, u64::MAX);
    let tags = vec![Tag("p:p:x".into()), Tag("p:x".into())];
    facts.shape = PanelShape::Panel {
        step: Some("p".into()),
        tags: tags.clone(),
        laws: [("p:x", MemberLaw::open()), ("x", MemberLaw::open())]
            .map(|(name, law)| (name.to_string(), law))
            .into(),
    };
    let plan = carry_plan(&facts, &[Tag("p:x".into())]).unwrap();
    assert_eq!(plan.fresh(), [Tag("p:x".into())]);
    assert_eq!(plan.carried()[0].member, Tag("p:p:x".into()));
    let fresh = vec![("x".into(), success(json!({"result":"clean"})))];
    let (pairs, _) = plan.join((fresh, Stamped::new())).unwrap();
    assert_eq!(
        pairs.into_iter().map(|(tag, _)| tag).collect::<Vec<_>>(),
        ["p:x", "x"]
    );
    assert!(
        matches!(carry_plan(&facts, &[Tag("x".into())]).unwrap_err().0,
        Refusal::UnknownMember { name, tags } if name == "x" && tags == "p:p:x, p:x")
    );
    facts.head = None;
    facts.tree = TreeReading::Dirty;
    facts.attempts[0].input_holds = false;
    facts.attempts[0].steps = vec!["p".into()];
    facts.attempts[0].succeeded = true;
    let fresh = carry_plan(&facts, &[tags[1].clone(), tags[0].clone()]).unwrap();
    assert_eq!(fresh.fresh(), tags);
    assert_eq!(fresh.carried().len(), 0);
    assert_eq!(fresh.subject, None);
}

#[test]
fn the_three_way_search_passes_over_restarts_but_not_a_finished_panel_step() {
    use brokkr_core::EventType::*;
    let (_dir, runtime, initial, mut events) = clean_visit();
    events.extend([
        event(
            5,
            EffectStarted,
            json!({"effect_id":"source","attempt_id":"restart"}),
        ),
        event(
            6,
            EffectIndeterminate,
            json!({"effect_id":"source","attempt_id":"restart","reason":"restart"}),
        ),
    ]);
    let mut facts = observed(&runtime, &initial, &events, u64::MAX);
    assert_source(&facts, "settled");
    facts.attempts[1].record = facts.attempts[0].record.clone();
    facts.attempts[1]
        .record
        .as_mut()
        .unwrap()
        .settled_members
        .clear();
    assert!(
        matches!(carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0,
        Refusal::Shape { why:Shape::NoRecord { attempt } } if attempt == "restart")
    );
    facts.attempts[1].record = None;
    facts.attempts[1].steps = vec!["p".into()];
    facts.shape = PanelShape::Panel {
        step: Some("p".into()),
        tags: vec![Tag("p:a".into()), Tag("p:b".into())],
        laws: Default::default(),
    };
    assert!(
        matches!(carry_plan(&facts, &[Tag("p:b".into())]).unwrap_err().0,
        Refusal::Shape { why:Shape::EndedAtLaterStep { attempt, .. } } if attempt == "restart")
    );
    facts.attempts[1].steps.clear();
    facts.attempts[0].record = None;
    assert!(
        matches!(carry_plan(&facts, &[Tag("p:b".into())]).unwrap_err().0,
        Refusal::Shape { why:Shape::NoAttemptEnded { phase, .. } } if phase == "work")
    );
}

#[test]
fn identity_names_both_ends_in_source_order_before_the_tree_and_inputs() {
    let (_dir, mut facts) = clean_facts();
    let old = facts.head.clone().unwrap();
    let new: Head = "b".repeat(40).try_into().unwrap();
    facts.head = Some(new.clone());
    facts.tree = TreeReading::Unrun;
    facts.attempts[0].input_holds = false;
    let observed =
        serde_json::to_string(&Some(&facts.attempts[0].record.as_ref().unwrap().span.head))
            .unwrap();
    assert!(
        matches!(carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0,
        Refusal::HeadMoved { observations } if observations == format!("settled: {observed}; now {}", serde_json::to_string(&new).unwrap()))
    );
    facts.head = Some(old);
    let span = &mut facts.attempts[0].record.as_mut().unwrap().span;
    span.tree.at_start = TreeReading::Refused;
    span.tree.at_end = TreeReading::Dirty;
    let observed = serde_json::to_string(&Some(&span.tree)).unwrap();
    assert!(
        matches!(carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0,
        Refusal::TreeNotClean { observations } if observations == format!("settled: {observed}; now \"unrun\""))
    );
}

#[test]
fn narrow_reaches_the_first_step_or_the_selected_case_and_leaves_other_bodies_whole() {
    use super::fixture_tests::{body, clean, panel_step};
    use crate::bundle::{DialectExecution, SeatClass};
    let tags = [Tag("a".into()), Tag("b".into())];
    let plan = CarryPlan::new(
        &tags,
        vec![
            Contribution::Fresh(tags[0].clone()),
            Contribution::Carried {
                tag: tags[1].clone(),
                result: json!({"result":"clean"}),
                findings: MemberFindings::Read(Vec::new()),
                source: "settled".into(),
                site: None,
            },
        ],
        None,
        None,
    )
    .unwrap();
    let names = |body: &SeatBody| -> Vec<String> {
        let SeatBody::Invocation(Invocation::Panel { members, .. }) = body else {
            unreachable!()
        };
        members.iter().map(|member| member.name.clone()).collect()
    };
    let mut cased = SeatBody::Select {
        cases: [("feature".to_string(), body())].into(),
        default: None,
    };
    plan.narrow(&mut cased, Some("feature"));
    let SeatBody::Select { cases, .. } = &cased else {
        unreachable!()
    };
    assert_eq!(names(&cases["feature"]), ["a"]);
    let mut defaulted = SeatBody::Select {
        cases: BTreeMap::new(),
        default: Some(Box::new(body())),
    };
    plan.narrow(&mut defaulted, Some("chore"));
    let SeatBody::Select { default, .. } = &defaulted else {
        unreachable!()
    };
    assert_eq!(names(default.as_deref().unwrap()), ["a"]);
    let mut empty = SeatBody::Select {
        cases: BTreeMap::new(),
        default: None,
    };
    plan.narrow(&mut empty, None);
    assert!(matches!(&empty, SeatBody::Select { cases, default: None } if cases.is_empty()));
    let mut none = SeatBody::Sequence { steps: vec![] };
    plan.narrow(&mut none, None);
    assert!(matches!(&none, SeatBody::Sequence { steps } if steps.is_empty()));
    let dialect = uncompiled_sequence_step! {
        name: "check".into(),
        class: SeatClass::Work,
        results: vec![],
        body: StepBody::Dialect {
            execution: DialectExecution {
                argv: vec![],
                state: None,
            },
        },
    };
    let mut later = SeatBody::Sequence {
        steps: vec![
            dialect,
            panel_step("p", vec![("a", clean()), ("b", clean())]),
        ],
    };
    plan.narrow(&mut later, None);
    let SeatBody::Sequence { steps } = &later else {
        unreachable!()
    };
    let StepBody::Invocation(Invocation::Panel { members, .. }) = &steps[1].body else {
        unreachable!()
    };
    assert_eq!(
        members
            .iter()
            .map(|member| member.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    let mut single = crate::engine::tests::single_body(vec!["unused".into()]);
    plan.narrow(&mut single, None);
    assert!(matches!(
        single,
        SeatBody::Invocation(Invocation::Single { .. })
    ));
}

#[test]
fn a_source_is_an_earlier_attempt_and_a_shared_effect_is_named_once() {
    use brokkr_core::EventType::*;
    let (_dir, runtime, initial, mut events) = clean_visit();
    let mut terminal = events[3].payload.clone();
    terminal["attempt_id"] = json!("second");
    terminal["settled_members"] = json!({"b":{"result":"clean"}});
    events.extend([
        event(
            5,
            EffectStarted,
            json!({"effect_id":"source","attempt_id":"second","carried":[{"member":"a","attempt_id":"settled"}]}),
        ),
        event(6, EffectIndeterminate, terminal),
    ]);
    let mut facts = observed(&runtime, &initial, &events, u64::MAX);
    assert_eq!(
        serde_json::to_value(carry_plan(&facts, &[]).unwrap().carried()).unwrap(),
        json!([{"member":"a","attempt_id":"settled"},{"member":"b","attempt_id":"second"}])
    );
    for at in &mut facts.attempts {
        at.input_holds = false;
    }
    assert!(
        matches!(carry_plan(&facts, &[]).unwrap_err().0, Refusal::InputMoved { effects } if effects == "source")
    );
    // An entry naming the carrying attempt itself, or any later one, is no source.
    for at in &mut facts.attempts {
        at.input_holds = true;
    }
    facts.attempts[1].carried[0].attempt_id = "second".into();
    assert!(
        matches!(carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0, Refusal::Unsettled { members } if members == "a")
    );
}

#[test]
fn the_visit_reader_places_only_what_the_journal_names_and_stamps_only_known_heads() {
    use brokkr_core::EventType::*;
    let (_dir, runtime, initial, mut events) = clean_visit();
    events.extend([
        event(
            5,
            EffectStarted,
            json!({"effect_id":"foreign","attempt_id":"stray"}),
        ),
        event(
            6,
            EffectFailed,
            json!({"effect_id":"foreign","attempt_id":"stray"}),
        ),
        event(
            7,
            EffectCheckpointed,
            json!({"attempt_id":"stray","checkpoint":{"step":"sequence-step-finished","step_name":"p"}}),
        ),
        event(
            8,
            EffectCheckpointed,
            json!({"attempt_id":"settled","checkpoint":{"step":"sequence-step-finished","authored":"engine"}}),
        ),
        event(
            9,
            EffectStarted,
            json!({"effect_id":"source","attempt_id":"running"}),
        ),
        event(10, RunParked, json!({"reason":"parked while running"})),
    ]);
    let attempts = facts::read_visit(&events, &initial, u64::MAX).unwrap();
    assert_eq!(
        attempts.iter().map(|at| at.id.as_str()).collect::<Vec<_>>(),
        ["settled", "running"]
    );
    assert!(attempts[0].steps.is_empty());
    assert_eq!(
        attempts[0].park_reason.as_deref(),
        Some("parked while running")
    );
    assert_eq!(attempts[1].park_reason, None);
    events[3].payload.as_object_mut().unwrap().remove("tree");
    assert!(matches!(facts::read_visit(&events, &initial, u64::MAX),
        Err(CarryRefusal(Refusal::RecordUnread { field, error, .. })) if field == "tree" && error == "missing beside panel evidence"));
    let orphan = vec![
        event(1, OperatorAccepted, json!({"command_id":"unknown"})),
        event(2, EffectRequested, json!({"effect_id":"effect"})),
    ];
    assert_eq!(facts::scope(&orphan, "other").unwrap(), None);
    assert_eq!(facts::scope(&orphan, "effect").unwrap(), None);
    let (_dir, singles) = engine(SeatBody::Sequence {
        steps: vec![super::fixture_tests::single_step(
            "only",
            super::fixture_tests::clean(),
        )],
    });
    let facts = singles.carry_facts(&[], &initial, vec![]).unwrap();
    assert!(matches!(facts.shape, PanelShape::NoPanel { phase } if phase == "work"));
    let mut span = PanelSpan::open(&runtime.repo);
    span.head.at_end = None;
    let mut payload = json!({});
    PanelRecord {
        span,
        settled_members: BTreeMap::new(),
    }
    .stamp(&mut payload);
    assert_eq!(
        payload["head"],
        json!({"at_start": Head::observe(&runtime.repo).unwrap()})
    );
}

/// #1212: the carry reads a sequence step's record by the engine's
/// authorship (fix round 0109a1r4, K1), never by its word. A checkpoint of
/// attempt `settled` naming `sequence-step-finished` and step `p` adds the
/// step only where the engine authored it; a driver's live checkpoint,
/// with no `authored` or another author's, adds none.
#[test]
fn the_carry_reads_a_step_record_by_its_authorship_never_by_its_word() {
    let (_dir, _runtime, initial, events) = clean_visit();
    let steps = |authored: Option<&str>| {
        let mut checkpoint = json!({"step": "sequence-step-finished", "step_name": "p"});
        if let Some(author) = authored {
            checkpoint["authored"] = json!(author);
        }
        let payload = json!({"attempt_id": "settled", "checkpoint": checkpoint});
        let mut events = events.clone();
        let (seq, kind) = (
            events.len() as u64 + 1,
            brokkr_core::EventType::EffectCheckpointed,
        );
        events.push(event(seq, kind, payload));
        let attempts = facts::read_visit(&events, &initial, u64::MAX).unwrap();
        attempts[0].steps.clone()
    };
    assert_eq!(steps(None), Vec::<String>::new());
    assert_eq!(steps(Some("driver")), Vec::<String>::new());
    assert_eq!(steps(Some("engine")), ["p"]);
}

/// A visit at a phase whose seat now selects no body for the run's
/// strategy (a select with no case for it and no default) still reads its
/// attempts, resolves no writer for their members, and is refused as no
/// panel at that phase.
#[test]
fn a_visit_whose_seat_selects_no_body_reads_its_attempts_and_is_no_panel() {
    let (_dir, _runtime, initial, events) = clean_visit();
    let (_unselected_dir, unselected) = engine(SeatBody::Select {
        cases: BTreeMap::new(),
        default: None,
    });
    let facts = observed(&unselected, &initial, &events, u64::MAX);
    let read: Vec<_> = (facts.attempts.iter()).map(|at| at.id.as_str()).collect();
    assert_eq!(read, ["settled"]);
    let refusal = carry_plan(&facts, &[Tag("b".into())]).unwrap_err().0;
    assert!(matches!(&refusal, Refusal::NoPanel { phase } if phase == "work"));
}

#[test]
fn carry_facts_refuses_an_unreadable_started_refusal_by_name() {
    let (_dir, runtime, initial, mut events) = clean_visit();
    let prior = vec![
        event(
            3,
            brokkr_core::EventType::EffectStarted,
            json!({"effect_id": "source", "attempt_id": "prior", "driver": "panel"}),
        ),
        event(
            4,
            brokkr_core::EventType::EffectFailed,
            json!({
                "effect_id": "source", "attempt_id": "prior", "error": "failed",
                "refused_after_start": [{"member": null}]
            }),
        ),
    ];
    for trailing in &mut events[2..] {
        trailing.seq += 2;
    }
    events.splice(2..2, prior);
    let attempts = facts::read_visit(&events, &initial, u64::MAX).unwrap();
    let Err(CarryRefusal(refusal)) = runtime.carry_facts(&events, &initial, attempts) else {
        panic!("expected carry refusal");
    };
    assert!(
        matches!(
            &refusal,
            Refusal::RecordUnread {
                record: RecordId::Attempt(id),
                field,
                error,
            } if id == "settled"
                && field == "refused_after_start"
                && error == "event 4 field 'refused_after_start' does not read as effect-refused-after-start/v1"
        ),
        "{refusal:?}"
    );
}

fn observed(
    runtime: &Engine,
    initial: &RunState,
    events: &[EventEnvelope],
    cutoff: u64,
) -> CarryFacts {
    runtime
        .carry_facts(
            events,
            initial,
            facts::read_visit(events, initial, cutoff).unwrap(),
        )
        .unwrap()
}

fn clean_visit() -> (tempfile::TempDir, Engine, RunState, Vec<EventEnvelope>) {
    let (dir, runtime, initial) = panel_fixture();
    let events = subject(&runtime, &initial, json!({"result":"clean"}));
    (dir, runtime, initial, events)
}

fn clean_facts() -> (tempfile::TempDir, CarryFacts) {
    let (dir, runtime, initial, events) = clean_visit();
    (dir, observed(&runtime, &initial, &events, u64::MAX))
}

fn assert_source(facts: &CarryFacts, source: &str) {
    assert_eq!(
        carry_plan(facts, &[Tag("b".into())]).unwrap().carried()[0].attempt_id,
        source
    );
}

/// A tree Git gives no answer of holds no carry, and its head is not asked
/// for. Mutation: `read_end` reading the head of a tree that did not run.
#[test]
fn a_stalled_repository_is_read_once_for_a_carry() {
    crate::engine::tests::own_engine!();
    use crate::engine::worktree::TreeReading;
    use brokkr_hands::hands::corpus::{stall_included_config, stalled};
    use brokkr_hands::hands::HandsBoundary;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    git_commit(&repo, "base");
    stall_included_config(&repo);
    let read = || super::record::read_end(&repo, HandsBoundary::Namespace, None);
    let ((tree, head), waited) = stalled(read);
    assert_eq!(
        (tree, head.is_none(), waited),
        (TreeReading::Unrun, true, 1)
    );
}
