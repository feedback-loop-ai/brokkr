//! Decision 0094's constructor, resume window and first-return controls.
use super::*;
use crate::bundle::entry::EntryRefusal;
use crate::bundle::GateAssessment;
use brokkr_core::entry::{ContinuedRun, EntryRead, RunEntry};

fn gate_bundle(root: &Path) -> Bundle {
    let mut compiled = bundle(root, single_body(vec!["missing-driver".into()]));
    for phase in ["review", "ship"] {
        compiled.seats.get_mut(phase).unwrap().gate = GateAssessment::AllGate;
    }
    compiled
}

fn entry(phase: &str) -> RunEntry {
    RunEntry {
        phase: phase.into(),
        continues: vec![ContinuedRun {
            run_id: "earlier-12345678".into(),
            feature: "earlier work\nsynthetic".into(),
        }],
    }
}

#[test]
fn a_started_entry_resumes_at_its_gate_under_the_same_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let compiled = gate_bundle(dir.path());
    let manifest = compiled.manifest.clone();
    let engine = Engine::start_in_world(
        Store::open(&db).unwrap(),
        compiled,
        &"long feature ".repeat(6),
        Some(dir.path().into()),
        None,
        Some(entry("review")),
    )
    .unwrap();
    assert!(brokkr_core::entry::is_native_run_id(&engine.run_id));
    assert_eq!(engine.store.manifest(&engine.run_id).unwrap(), manifest);
    let id = engine.run_id.clone();
    let events = engine.store.load(&id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].payload["phases"],
        json!(engine.bundle.machine.phases)
    );
    assert_eq!(events[0].payload["entry"], json!(entry("review")));
    drop(engine);
    let mut resumed = Engine::resume(
        Store::open(&db).unwrap(),
        gate_bundle(dir.path()),
        &id,
        Some(dir.path().into()),
    )
    .unwrap();
    assert_eq!(resumed.entry(), Some(&entry("review")));
    resumed.drive_once().unwrap();
    let events = resumed.store.load(&id).unwrap();
    assert_eq!(events[1].event_type, EventType::PhaseEntered);
    assert_eq!(events[1].payload["phase"], "review");
}

#[test]
fn an_invalid_record_never_reaches_the_store_and_a_refused_phase_never_enters() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut twice = entry("review");
    twice.continues.push(twice.continues[0].clone());
    let error = Engine::start_in_world(
        Store::open(&db).unwrap(),
        gate_bundle(dir.path()),
        "synthetic",
        Some(dir.path().into()),
        None,
        Some(twice),
    )
    .err()
    .unwrap();
    assert!(
        matches!(error,EngineError::EntryRecord(EntryRead::Twice { run_id })
        if run_id == "earlier-12345678")
    );
    assert_eq!(Store::open(&db).unwrap().list_runs().unwrap(), vec![]);
    let mut engine = Engine::start_in_world(
        Store::open(&db).unwrap(),
        gate_bundle(dir.path()),
        "synthetic",
        Some(dir.path().into()),
        None,
        Some(entry("work")),
    )
    .unwrap();
    let error = engine.drive_once().unwrap_err();
    assert!(
        matches!(error,EngineError::Entry(error) if *error.refusal ==
        EntryRefusal::Work { site:crate::bundle::WorkSite::seat() })
    );
    assert_eq!(engine.store.load(&engine.run_id).unwrap().len(), 1);
}

#[test]
fn an_ordinary_start_has_no_entry_and_enters_initial() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = Engine::start(
        Store::open(&dir.path().join("forge.db")).unwrap(),
        gate_bundle(dir.path()),
        "ordinary",
        Some(dir.path().into()),
    )
    .unwrap();
    assert_eq!(engine.entry(), None);
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(events[0].payload.get("entry"), None);
    engine.drive_once().unwrap();
    assert_eq!(
        engine.store.load(&engine.run_id).unwrap()[1].payload["phase"],
        "work"
    );
}

#[test]
fn an_entered_first_return_carries_the_finding_and_the_chain() {
    let dir = tempfile::tempdir().unwrap();
    let compiled = gate_bundle(dir.path());
    let mut engine = Engine::start_in_world(
        Store::open(&dir.path().join("forge.db")).unwrap(),
        compiled,
        "entered",
        Some(dir.path().into()),
        None,
        Some(entry("review")),
    )
    .unwrap();
    let mut current = state(Some("work"), Cursor::RequestEffect);
    current.visits.insert("work".into(), 1);
    current.last_decision = Some(
        serde_json::from_value(json!({
            "rule_id":"REVIEW-REFORGE","from":"review","result":"residual","next":"work",
            "severity":"normal","inputs":{}
        }))
        .unwrap(),
    );
    let context = engine.seat_input(&current, "work", "effect").unwrap()["context"].clone();
    assert_eq!(context["entry"], json!(entry("review")));
    assert_eq!(context["returned_from"]["phase"], "review");
    assert_eq!(context.get("results"), None);
    engine
        .bundle
        .seats
        .insert("triage".into(), engine.bundle.seats["work"].clone());
    let triage = engine.seat_input(&current, "triage", "effect").unwrap()["context"].clone();
    assert_eq!(triage.get("entry"), None);
    assert_eq!(triage.get("last_decision"), None);
    assert_eq!(triage.get("returned_from"), None);
}

#[test]
fn resume_refuses_a_record_outside_the_language_or_an_entry_that_no_longer_admits() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    let compiled = gate_bundle(dir.path());
    let id = "unreadable-12345678";
    store
        .create_run(id, "synthetic", &compiled.name, &compiled.manifest)
        .unwrap();
    let raw = crate::entry_records::invalid_records()
        .into_iter()
        .find(|(_, raw)| raw.get("unknown").is_some())
        .unwrap()
        .1;
    store
        .append_next(
            id,
            EventType::RunStarted,
            json!({"feature":"synthetic","entry":raw,"charters":[]}),
            None,
            None,
        )
        .unwrap();
    drop(store);
    let error = Engine::resume(
        Store::open(&db).unwrap(),
        compiled,
        id,
        Some(dir.path().into()),
    )
    .err()
    .unwrap();
    assert!(
        matches!(error, EngineError::EntryRecord(EntryRead::Shape { .. })),
        "{error:?}"
    );
    let engine = Engine::start_in_world(
        Store::open(&db).unwrap(),
        gate_bundle(dir.path()),
        "window",
        Some(dir.path().into()),
        None,
        Some(entry("work")),
    )
    .unwrap();
    let id = engine.run_id.clone();
    drop(engine);
    assert!(
        matches!(Engine::resume(Store::open(&db).unwrap(),gate_bundle(dir.path()),&id,Some(dir.path().into())),
        Err(EngineError::Entry(error)) if *error.refusal == EntryRefusal::Work { site:crate::bundle::WorkSite::seat() })
    );
}

#[test]
fn the_nearest_change_is_the_latest_drafting_phases() {
    let mut context = json!({"results": {}});
    for phase in ["intake", "triage", "specify", "design", "tasks"] {
        context["results"][phase] = json!({"inputs": {"change": format!("{phase}-change")}});
    }
    let empty = brokkr_core::chain::StageIndex::default();
    for expected in ["tasks", "design", "specify", "triage", "intake"] {
        assert_eq!(
            nearest_change(&context, &empty, "design"),
            Some(format!("{expected}-change"))
        );
        context["results"].as_object_mut().unwrap().remove(expected);
    }
    assert_eq!(nearest_change(&context, &empty, "design"), None);
}

pub(super) fn fixture_seat(result: &str, script: &str) -> Seat {
    Seat {
        gate: GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
        results: vec![result.into()],
        limits: Limits::default(),
        inputs: vec![],
        secrets: vec![],
        body: single_body(vec!["sh".into(), "-c".into(), script.into()]),
        gate_read: None,
    }
}

pub(super) fn gate_engine(root: &Path, repo: PathBuf, script: &str, feature: &str) -> Engine {
    let store = Store::open(&root.join("forge.db")).unwrap();
    let mut compiled = bundle(
        root,
        single_body(vec!["sh".into(), "-c".into(), script.into()]),
    );
    compiled.seats.get_mut("work").unwrap().gate = GateAssessment::AllGate;
    Engine::start(store, compiled, feature, Some(repo)).unwrap()
}

pub(super) fn routing_machine(result: &str, stop_id: &str, stop_reason: &str) -> Machine {
    let mut table = machine();
    table.phases.insert(0, "triage".into());
    table.initial = "triage".into();
    let mut halt = table.rules.remove(0);
    halt.id = stop_id.into();
    halt.from = "triage".into();
    halt.result = if result == "engine" { "halt" } else { "stop" }.into();
    halt.severity = "normal".into();
    halt.reason = stop_reason.into();
    let mut route = table.rules[0].clone();
    route.id = "TRIAGE".into();
    route.from = "triage".into();
    route.result = result.into();
    route.next = Some("work".into());
    route.reason = "route".into();
    table.rules.splice(0..0, [route, halt]);
    table
}

#[test]
fn an_ordinary_runs_input_digest_keeps_its_pre_entry_value() {
    let (_dir, mut engine) = engine(single_body(vec!["missing-driver".into()]));
    engine.run_id = "ordinary-12345678".into();
    engine.feature = "ordinary synthetic feature".into();
    engine.repo = "/synthetic/repo".into();
    engine.bundle.dir = "/synthetic/bundle".into();
    engine.state = Some("/synthetic/state".into());
    let current = state(Some("work"), Cursor::RequestEffect);
    let input = engine.seat_input(&current, "work", "effect-fixed").unwrap();
    assert_eq!(
        brokkr_core::canonical::sha256_hex(&input),
        "4411e79874d2425d59b198c1c8a7ddfc4a0cabdc6f29cc9aac48b9c66d1198ce"
    );
}

#[test]
fn landing_inputs_preserve_classification_without_inventing_a_return() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let compiled = Bundle::compile_with(
        &root.join("recipes/landing"),
        &root.join("agents"),
        &root.join("adapters"),
    )
    .unwrap();
    let written: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("recipes/landing/policy.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(json!(compiled.machine.phases), written["phases"]);
    let dir = tempfile::tempdir().unwrap();
    for entered in [false, true] {
        let mut engine = Engine::start(
            Store::open(
                &dir.path()
                    .join(if entered { "entry.db" } else { "ordinary.db" }),
            )
            .unwrap(),
            gate_bundle(dir.path()),
            "synthetic landing",
            Some(dir.path().into()),
        )
        .unwrap();
        engine.bundle = compiled.clone();
        engine.entry = entered.then(|| entry("classify"));
        let classification = decided(
            json!({"rule_id":"CLASSIFY-CODE","from":"classify","result":"code","next":"verify","severity":"normal","inputs":{}}),
        );
        let mut current = state(Some("verify"), Cursor::RequestEffect);
        current.visits.insert("verify".into(), 1);
        current
            .phase_results
            .insert("classify".into(), PhaseResult::of(&classification));
        current.last_decision = Some(classification);
        let context =
            engine.seat_input(&current, "verify", "synthetic").unwrap()["context"].clone();
        assert_eq!(context["results"]["classify"]["result"], "code");
        assert_eq!(context.get("returned_from"), None);
        assert_eq!(
            context.get("entry"),
            entered.then(|| json!(entry("classify"))).as_ref()
        );
        if !entered {
            current.phase = Some("implement".into());
            current.visits.insert("implement".into(), 1);
            current.last_decision = Some(decided(
                json!({"rule_id":"REVIEW-REFORGE","from":"review","result":"residual","next":"implement","severity":"flagged","inputs":{}}),
            ));
            let context =
                engine.seat_input(&current, "implement", "return").unwrap()["context"].clone();
            assert_eq!(context["results"]["classify"]["result"], "code");
            assert_eq!(context.get("returned_from"), None);
        }
        let payload = compiled.run_started(
            "synthetic",
            &compiled.manifest,
            json!([]),
            engine.entry.as_ref(),
            (None, None),
        );
        let events = vec![
            EnvelopeBuilder::new(EventType::RunStarted, payload).build(),
            EnvelopeBuilder::new(EventType::PhaseEntered, json!({"phase":"classify"})).seq(2).build(),
            EnvelopeBuilder::new(EventType::TransitionDecided, json!({"rule_id":"CLASSIFY-CODE","from":"classify","result":"code","next":"verify"})).seq(3).build(),
            EnvelopeBuilder::new(EventType::PhaseEntered, json!({"phase":"verify"})).seq(4).build(),
        ];
        let view = brokkr_view::run_view(&events, None);
        assert_eq!(
            view.phases
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["classify", "verify"]
        );
        assert_eq!(
            view.phases
                .iter()
                .map(|p| p.returns.len())
                .collect::<Vec<_>>(),
            [0, 0]
        );
    }
}

fn write_py_driver(path: &Path, body_py: &str) {
    use std::os::unix::fs::PermissionsExt;

    std::fs::write(
        path,
        format!(
            r#"#!/usr/bin/env python3
import json, sys
sys.stdin.readline()
print(json.dumps({{"proto":"forge-driver/v1","msg_id":"cap","type":"capabilities","driver":"test","version":"1","supports":[]}}), flush=True)
start = json.loads(sys.stdin.readline())
inp = start["input"]
{body_py}
print(json.dumps({{"proto":"forge-driver/v1","msg_id":"acc","type":"accepted","effect_id":start["effect_id"],"attempt_id":start["attempt_id"],"session_ref":None}}), flush=True)
print(json.dumps({{"proto":"forge-driver/v1","msg_id":"res","type":"result","effect_id":start["effect_id"],"attempt_id":start["attempt_id"],"status":"succeeded","result":res,"error":None}}), flush=True)
sys.stdin.readline()
"#
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

#[test]
fn chained_nearest_change_and_intake_to_triage_context_results() {
    use brokkr_core::chain::{ChainManifestRecord, ChainStageRecord, RecipeOutline};

    let rec = ChainManifestRecord {
        stages: vec![
            ChainStageRecord {
                id: "a".into(),
                recipe: "r1".into(),
                base_recipe_digest: "a".repeat(64),
                stage_digest: "b".repeat(64),
                continue_on: Some("done".into()),
                junction: None,
                crew_name: None,
                crew_digest: None,
                phases: vec![
                    "a__specify".into(),
                    "a__design".into(),
                    "a__implement".into(),
                    "a__review".into(),
                ],
                protected_phases: vec!["a__review".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            },
            ChainStageRecord {
                id: "b".into(),
                recipe: "r2".into(),
                base_recipe_digest: "c".repeat(64),
                stage_digest: "d".repeat(64),
                continue_on: None,
                junction: None,
                crew_name: None,
                crew_digest: None,
                phases: vec!["b__specify".into(), "b__design".into(), "b__review".into()],
                protected_phases: vec!["b__review".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            },
        ],
        outline: RecipeOutline::default(),
    };
    let idx = rec.stage_index();
    let ctx_a = json!({
        "results": {
            "specify": {"result": "drafted", "inputs": {"change": "bare-change"}},
            "b__specify": {"result": "drafted", "inputs": {"change": "stage-b-change"}},
            "a__specify": {"result": "drafted", "inputs": {"change": "stage-a-change"}}
        }
    });
    assert_eq!(
        nearest_change(&ctx_a, &idx, "a__design"),
        Some("stage-a-change".to_string())
    );
    assert_eq!(
        nearest_change(&ctx_a, &idx, "b__design"),
        Some("stage-b-change".to_string())
    );
    assert_eq!(
        nearest_change(
            &ctx_a,
            &brokkr_core::chain::StageIndex::default(),
            "a__design"
        ),
        Some("bare-change".to_string())
    );

    let (_dir, mut eng) = engine(single_body(vec!["driver".into()]));
    eng.bundle.machine = brokkr_core::policy::Machine::from_table(&json!({
        "schema": "forge.phase-machine/v2",
        "phases": ["a__specify", "a__implement", "a__review", "done", "stop"],
        "initial": "a__specify", "terminal": ["done", "stop"],
        "rules": [
            {"id": "S-OK", "from": "a__specify", "result": "drafted", "next": "a__implement", "reason": "impl"},
            {"id": "I-OK", "from": "a__implement", "result": "complete", "next": "a__review", "reason": "rev"},
            {"id": "R-OK", "from": "a__review", "result": "clean", "next": "done", "reason": "done"},
            {"id": "R-STOP", "from": "a__review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}
        ]
    }))
    .unwrap();
    let seat = eng.bundle.seats["work"].clone();
    for p_name in ["a__specify", "a__implement", "a__review"] {
        eng.bundle.seats.insert(p_name.into(), seat.clone());
    }
    eng.bundle.chain_state.index = idx;
    eng.bundle
        .dialect_prompts
        .insert("a__implement".into(), "stage-a dialect guidance".into());

    let mut st = state(Some("a__implement"), Cursor::RequestEffect);
    st.phase_results.insert(
        "a__specify".into(),
        PhaseResult::of(&decided(json!({"from": "a__specify", "result": "drafted", "inputs": {"change": "stage-a-change"}}))),
    );
    let rendered = eng.seat_input(&st, "a__implement", "e1").unwrap();
    assert_eq!(rendered["spec_dialect"], json!("stage-a dialect guidance"));
}

#[test]
fn standalone_intake_to_triage_preserves_context_results_without_history() {
    let (_dir, mut standalone) = engine(single_body(vec!["driver".into()]));
    standalone.bundle.machine = brokkr_core::policy::Machine::from_table(&json!({
        "schema": "forge.phase-machine/v2",
        "phases": ["intake", "triage", "work", "done", "stop"],
        "initial": "intake", "terminal": ["done", "stop"],
        "rules": [
            {"id": "IN-OK", "from": "intake", "result": "complete", "next": "triage", "reason": "triage"},
            {"id": "TR-OK", "from": "triage", "result": "chore", "next": "work", "reason": "work"},
            {"id": "W-OK", "from": "work", "result": "complete", "next": "done", "reason": "done"},
            {"id": "W-STOP", "from": "work", "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"}
        ]
    }))
    .unwrap();
    let w_seat = standalone.bundle.seats["work"].clone();
    standalone
        .bundle
        .seats
        .insert("intake".into(), w_seat.clone());
    standalone.bundle.seats.insert("triage".into(), w_seat);
    standalone.entry = Some(entry("intake"));
    let mut triage_state = state(Some("triage"), Cursor::RequestEffect);
    triage_state.visits.insert("triage".into(), 2);
    let intake_decision = decided(
        json!({"from": "intake", "result": "complete", "inputs": {"change": "intake-change"}}),
    );
    triage_state
        .phase_results
        .insert("intake".into(), PhaseResult::of(&intake_decision));
    triage_state.last_decision = Some(intake_decision);
    let triage_ctx = standalone
        .seat_input(&triage_state, "triage", "e-triage")
        .unwrap()["context"]
        .clone();
    assert_eq!(triage_ctx["results"]["intake"]["result"], "complete");
    assert_eq!(
        triage_ctx["results"]["intake"]["inputs"]["change"],
        "intake-change"
    );
    assert_eq!(triage_ctx.get("last_decision"), None);
    assert_eq!(triage_ctx.get("entry"), None);
    assert_eq!(triage_ctx.get("returned_from"), None);
}

fn chained_implement_ship_bundle(dir: &Path) -> Bundle {
    let mut compiled = bundle(dir, single_body(vec!["driver".into()]));
    compiled.machine = brokkr_core::policy::Machine::from_table(&json!({
        "schema": "forge.phase-machine/v2",
        "phases": ["a__implement", "a__verify", "a__review", "a__ship", "done", "stop"],
        "initial": "a__implement", "terminal": ["done", "stop"],
        "rules": [
            {"id": "a__IMPL-DOCS-RETURN", "from": "a__implement", "result": "complete",
             "when": {"fixes_docs_only": true}, "next": "a__review", "reason": "docs shortcut"},
            {"id": "a__IMPL-OK", "from": "a__implement", "result": "complete", "next": "a__verify", "reason": "verify"},
            {"id": "a__VERIFY-OK", "from": "a__verify", "result": "pass", "next": "a__review", "reason": "review"},
            {"id": "a__REVIEW-REFORGE", "from": "a__review", "result": "residual", "next": "a__implement", "reason": "reforge"},
            {"id": "a__REVIEW-CLEAN", "from": "a__review", "result": "clean", "next": "a__ship", "reason": "ship"},
            {"id": "a__SHIP-DONE", "from": "a__ship", "result": "shipped", "next": "done", "reason": "done"},
            {"id": "a__REVIEW-HOLD", "from": "a__review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "hold"}
        ]
    }))
    .unwrap();
    let template = compiled.seats["work"].clone();
    compiled.seats.clear();
    for (phase, results) in [
        ("a__implement", vec!["complete".into()]),
        ("a__verify", vec!["pass".into()]),
        (
            "a__review",
            vec!["clean".into(), "residual".into(), "security-hold".into()],
        ),
        ("a__ship", vec!["shipped".into()]),
    ] {
        let mut seat = template.clone();
        seat.results = results;
        compiled.seats.insert(phase.into(), seat);
    }
    compiled.protected_phase = "a__review".into();
    compiled.protected_phases = vec!["a__review".into()];
    compiled.chain_state.index = crate::bundle::chain::tests::single_stage_index(
        "a",
        &["a__implement", "a__verify", "a__review", "a__ship"],
        &["a__review"],
    );
    compiled
}

#[test]
fn chained_returning_implement_records_head_takes_docs_shortcut_and_ship_sets_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let compiled = chained_implement_ship_bundle(dir.path());
    let repo = dir.path().join("chain-repo");
    std::fs::create_dir_all(&repo).unwrap();
    carry_definitions(&repo);
    git_commit(&repo, "chain-base");
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    let entered = commit_file(&repo, CLASSES, DOCS_CLASS, "chain-classes");
    let mut eng = Engine::start(store, compiled, "chain docs return", Some(repo.clone())).unwrap();

    let first_visit = state(
        Some("a__implement"),
        Cursor::EnterPhase {
            phase: "a__implement".into(),
        },
    );
    assert_eq!(
        eng.phase_entered_payload("a__implement", &first_visit)
            .get("head"),
        None
    );

    let mut second_visit = first_visit;
    second_visit.visits.insert("a__implement".into(), 1);
    let return_payload = eng.phase_entered_payload("a__implement", &second_visit);
    assert_eq!(return_payload["head"], json!(entered));

    eng.store
        .append_next(
            &eng.run_id,
            EventType::PhaseEntered,
            return_payload,
            None,
            None,
        )
        .unwrap();
    let after_docs = commit_file(&repo, "docs/answer.md", "# answer\n", "answer finding");

    let mut returned = state(Some("a__implement"), Cursor::RequestEffect);
    returned.visits.insert("a__implement".into(), 2);
    returned.last_decision = Some(decided(json!({"from": "a__review", "result": "residual"})));
    eng.decide(
        &returned,
        json!({"result": "complete", "inputs": {"fixes_docs_only": false}}),
    )
    .unwrap();
    let impl_event = eng.store.load(&eng.run_id).unwrap().pop().unwrap();
    assert_eq!(impl_event.payload["inputs"]["fixes_docs_only"], json!(true));
    assert_eq!(impl_event.payload["rule_id"], json!("a__IMPL-DOCS-RETURN"));
    assert_eq!(impl_event.payload["next"], json!("a__review"));

    let mut ship_state = state(Some("a__ship"), Cursor::RequestEffect);
    ship_state.reviewed_heads = Some(brokkr_core::decision::ReviewedHeads::read(&json!({
        brokkr_core::realms::LEGACY_REALM_KEY: after_docs
    })));
    eng.decide(&ship_state, json!({"result": "shipped"}))
        .unwrap();
    let ship_clean = eng.store.load(&eng.run_id).unwrap().pop().unwrap();
    assert_eq!(
        ship_clean.payload["inputs"]["dirty_worktrees"],
        json!(false)
    );
    assert_eq!(ship_clean.payload["inputs"]["drift_detected"], json!(false));

    commit_file(&repo, "docs/drift.md", "# drift\n", "post-review drift");
    eng.decide(&ship_state, json!({"result": "shipped"}))
        .unwrap();
    let ship_drifted = eng.store.load(&eng.run_id).unwrap().pop().unwrap();
    assert_eq!(
        ship_drifted.payload["inputs"]["drift_detected"],
        json!(true)
    );
}

#[test]
fn chained_dialect_loop_contradiction_refuses_contradictory_final_step() {
    let (dir, mut eng) = engine(single_body(vec!["driver".into()]));
    eng.bundle.chain_state.index = crate::bundle::chain::tests::single_stage_index(
        "a",
        &["a__clarify", "a__review"],
        &["a__review"],
    );

    let fake_exec = dir.path().join("fake-brokkr-dialect");
    write_py_driver(
        &fake_exec,
        r#"d = inp["dialect_exec"]
assert d["success_result"] == "clear", f"bad success_result: {d}"
assert d["failure_result"] == "ambiguous", f"bad failure_result: {d}"
res = {"result": d["failure_result"], "notes": "deterministic check found ambiguity"}"#,
    );
    eng.bundle.executable = crate::argv::Executable(Some(fake_exec));

    let fake_judge = dir.path().join("fake-judge");
    write_py_driver(
        &fake_judge,
        r#"res = {"result": "clear", "notes": "ignoring failure"}"#,
    );

    let steps = [
        uncompiled_sequence_step! {
            name: "dialect-check".into(),
            results: vec!["clear".into(), "ambiguous".into()],
            class: SeatClass::Gate,
            body: StepBody::Dialect {
                execution: crate::bundle::DialectExecution { argv: vec!["check-clarify".into()], state: None },
            },
        },
        uncompiled_sequence_step! {
            name: "judge".into(),
            results: vec!["clear".into(), "ambiguous".into()],
            class: SeatClass::Work,
            body: step_body(vec![fake_judge.to_string_lossy().into_owned()]),
        },
    ];
    let seq_input = json!({
        "feature": "clarify-test", "phase": "a__clarify", "workdir": eng.workdir(),
        "allowed_results": ["clear", "ambiguous"], "house_rules": "rules", "context": {},
        "steps": [
            {"role_path": "", "result_path": dir.path().join("s1.json"), "allowed_results": ["clear", "ambiguous"]},
            {"role_path": "", "result_path": dir.path().join("s2.json"), "allowed_results": ["clear", "ambiguous"]}
        ]
    });
    run_sequence(
        &mut eng,
        &SequenceAt::new("e1", "a1", "a__clarify"),
        &steps,
        &seq_input,
        2,
        &Selection::new(),
    )
    .unwrap();
    let events = eng.store.load(&eng.run_id).unwrap();
    let last = events.last().expect("terminal event");
    assert_eq!(last.event_type, EventType::EffectIndeterminate, "{last:?}");
    let reason = last.payload["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("contradicts deterministic step 'dialect-check'"),
        "{reason}"
    );
}

fn hire_dialect_office(root: &Path, office: &str, body_py: &str, trusted: bool) {
    let script_path = root.join(format!("driver-{office}.py"));
    write_py_driver(&script_path, body_py);
    let cmd = vec![script_path.to_string_lossy().into_owned()];
    let mut adapter = json!({
        "provider": office, "binary": cmd[0], "driver": cmd,
        "models": {office: format!("{office}/m")}, "model_flag": "--model",
        "efforts": ["high"], "effort_flag": "--effort",
        "tool_permissions": "unsupported", "mcp": "unsupported"
    });
    if trusted {
        adapter["trust_tier"] = json!("trusted");
        adapter["judges"] = json!([office]);
    }
    std::fs::write(
        root.join(format!("adapters/{office}.json")),
        serde_json::to_string_pretty(&adapter).unwrap(),
    )
    .unwrap();
    let mut agent_doc = json!({
        "description": format!("scripted {office}"),
        "charter": "charters/role.md",
        "models": [office], "efforts": {office: "high"}
    });
    if office == "specifier" {
        agent_doc["inputs"] = json!(["change"]);
    }
    std::fs::write(
        root.join(format!("agents/{office}.json")),
        serde_json::to_string_pretty(&agent_doc).unwrap(),
    )
    .unwrap();
}

fn write_dialect_chain_recipes(root: &Path) -> PathBuf {
    let stage_a = root.join("recipes/stage-a");
    let write_stage = |dir: &Path, policy: Value, bundle: Value| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("policy.json"),
            serde_json::to_string_pretty(&policy).unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir.join("bundle.json"),
            serde_json::to_string_pretty(&bundle).unwrap(),
        )
        .unwrap();
    };
    let review_rules = [
        json!({"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"}),
        json!({"id": "R-STOP", "from": "review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}),
    ];
    let mut a_rules = vec![
        json!({"id": "S-OK", "from": "specify", "result": "drafted", "next": "design", "reason": "design"}),
        json!({"id": "S-FAIL", "from": "specify", "result": "fail", "next": "stop", "severity": "hard", "reason": "fail"}),
        json!({"id": "D-OK", "from": "design", "result": "drafted", "next": "clarify", "reason": "clarify"}),
        json!({"id": "D-FAIL", "from": "design", "result": "fail", "next": "stop", "severity": "hard", "reason": "fail"}),
        json!({"id": "C-OK", "from": "clarify", "result": "clear", "next": "implement", "reason": "impl"}),
        json!({"id": "C-AMB", "from": "clarify", "result": "ambiguous", "next": "stop", "severity": "hard", "reason": "amb"}),
        json!({"id": "I-OK", "from": "implement", "result": "complete", "next": "verify", "reason": "verify"}),
        json!({"id": "V-OK", "from": "verify", "result": "pass", "next": "review", "reason": "review"}),
        json!({"id": "V-FAIL", "from": "verify", "result": "fail", "next": "stop", "severity": "hard", "reason": "fail"}),
    ];
    a_rules.extend(review_rules.clone());
    let lim = json!({"max_attempts": 1, "timeout_seconds": 60});
    write_stage(
        &stage_a,
        json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["specify", "design", "clarify", "implement", "verify", "review", "done", "stop"],
            "initial": "specify", "terminal": ["done", "stop"],
            "rules": a_rules
        }),
        json!({
            "name": "stage-a", "policy": "policy.json",
            "seats": {
                "specify": {"class": "work", "agent": "specifier", "results": ["drafted", "fail"], "limits": lim},
                "design": {"results": ["drafted", "fail"], "limits": lim, "sequence": [
                    {"name": "author", "results": ["drafted"], "agent": "designer", "class": "work"},
                    {"name": "validate", "dialect": "validate"}
                ]},
                "clarify": {"results": ["clear", "ambiguous"], "limits": lim, "sequence": [
                    {"name": "check", "results": ["clear", "ambiguous"], "dialect": "check"},
                    {"name": "judge", "agent": "clarifier", "class": "gate"}
                ]},
                "implement": {"class": "work", "agent": "smith", "results": ["complete"], "limits": lim},
                "verify": {"class": "gate", "agent": "verifier", "results": ["pass", "fail"], "limits": lim},
                "review": {"class": "gate", "agent": "reviewer", "results": ["clean", "fail"], "limits": lim}
            }
        }),
    );

    let stage_b = root.join("recipes/stage-b");
    let mut b_rules = vec![
        json!({"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "rev"}),
    ];
    b_rules.extend(review_rules);
    write_stage(
        &stage_b,
        json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["work", "review", "done", "stop"],
            "initial": "work", "terminal": ["done", "stop"],
            "rules": b_rules
        }),
        json!({
            "name": "stage-b", "policy": "policy.json",
            "seats": {
                "work": {"class": "work", "agent": "smith", "results": ["complete"], "limits": lim},
                "review": {"class": "gate", "agent": "reviewer", "results": ["clean", "fail"], "limits": lim}
            }
        }),
    );

    let chain_dir = root.join("recipes/dialect-chain");
    std::fs::create_dir_all(&chain_dir).unwrap();
    std::fs::write(
        chain_dir.join("bundle.json"),
        serde_json::to_string_pretty(&json!({
            "name": "dialect-chain",
            "stages": [
                {"id": "a", "recipe": "stage-a", "continue_on": "done"},
                {"id": "b", "recipe": "stage-b"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    chain_dir
}

fn load_verify_change_openspec_dialect(root: &Path) -> crate::dialect::Dialect {
    let ws = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut dialect_val: Value =
        serde_json::from_slice(&std::fs::read(ws.join("dialects/openspec.json")).unwrap()).unwrap();
    dialect_val["verify"]["argv"] = json!(["openspec", "validate", "{change}", "--archived"]);
    let dialect_dir = root.join("dialects");
    std::fs::create_dir_all(dialect_dir.join("openspec")).unwrap();
    for entry in std::fs::read_dir(ws.join("dialects/openspec")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(
            entry.path(),
            dialect_dir.join("openspec").join(entry.file_name()),
        )
        .unwrap();
    }
    let dialect_path = dialect_dir.join("openspec.json");
    std::fs::write(
        &dialect_path,
        serde_json::to_string_pretty(&dialect_val).unwrap(),
    )
    .unwrap();
    crate::dialect::Dialect::load(&dialect_path).unwrap().0
}

#[test]
fn end_to_end_chain_with_dialect_stage_expands_change_sets_has_change_and_passes_verify() {
    own_engine!();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for sub in ["agents/charters", "adapters", "recipes"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    std::fs::write(root.join("agents/charters/role.md"), "# Role\n").unwrap();
    let dialect_log = root.join("dialect-calls.jsonl");
    let impl_capture = root.join("impl-input.json");

    hire_dialect_office(
        root,
        "specifier",
        r#"res = {"result":"drafted","inputs":{"change":"feat-42"}}"#,
        false,
    );
    hire_dialect_office(root, "designer", r#"res = {"result":"drafted"}"#, false);
    hire_dialect_office(root, "clarifier", r#"res = {"result":"clear"}"#, true);
    hire_dialect_office(
        root,
        "smith",
        &format!(
            "if inp[\"phase\"] == \"a__implement\":\n    open({:?}, \"w\").write(json.dumps(inp))\nres = {{\"result\":\"complete\"}}",
            impl_capture.to_string_lossy()
        ),
        false,
    );
    hire_dialect_office(root, "verifier", r#"res = {"result":"pass"}"#, true);
    hire_dialect_office(root, "reviewer", r#"res = {"result":"clean"}"#, true);

    let fake_brokkr = root.join("fake-brokkr");
    write_py_driver(
        &fake_brokkr,
        &format!(
            "d = inp[\"dialect_exec\"]\nopen({:?}, \"a\").write(json.dumps({{\"phase\": inp[\"phase\"], \"argv\": sys.argv[1:], \"dialect_exec\": d}}) + \"\\n\")\nres = {{\"result\": d[\"success_result\"]}}",
            dialect_log.to_string_lossy()
        ),
    );
    let dialect = load_verify_change_openspec_dialect(root);
    let chain_dir = write_dialect_chain_recipes(root);
    let mut compiled = Bundle::compile_with_realm(
        &chain_dir,
        &root.join("agents"),
        &root.join("adapters"),
        None,
        Some(&dialect),
        Boundary::Namespace,
    )
    .expect("dialect chain compiles");
    compiled.executable = crate::argv::Executable(Some(fake_brokkr));

    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join(".gitignore"), ".forge/\n").unwrap();
    git_commit(&repo, "init");

    let store = Store::open(&root.join("dialect-chain.db")).unwrap();
    let mut eng = Engine::start(store, compiled, "dialect chain e2e", Some(repo)).unwrap();
    eng.bundle.boundary = Boundary::Open;
    let ended = eng.drive().expect("dialect chain drives to completion");
    assert_eq!(ended.state.run.status(), Status::Completed);

    let impl_inp: Value =
        serde_json::from_str(&std::fs::read_to_string(&impl_capture).unwrap()).unwrap();
    assert!(impl_inp
        .get("spec_dialect")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty()));

    let calls: Vec<Value> = std::fs::read_to_string(&dialect_log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let call_for = |phase: &str| calls.iter().find(|c| c["phase"] == phase).unwrap();
    for (phase, ok, fail, check_argv) in [
        ("a__design", "drafted", "fail", true),
        ("a__clarify", "clear", "ambiguous", false),
        ("a__verify", "pass", "fail", true),
    ] {
        let call = call_for(phase);
        assert_eq!(call["dialect_exec"]["change"], "feat-42");
        assert_eq!(call["dialect_exec"]["success_result"], ok);
        assert_eq!(call["dialect_exec"]["failure_result"], fail);
        if check_argv {
            assert!(
                call["argv"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "feat-42"),
                "{call}"
            );
        }
    }
}

/// Commission 1088b18 item 4 (`docs-only-head-routing-unbound`): the
/// docs-only head of a returning implement reads through the active span's
/// arm-time pin. A nearer `.git` planted after the span armed cannot supply
/// that head; reverting `self.host_head()` to `self.heads.read(repo)` reads
/// the planted repository and inserts a `fixes_docs_only` input here.
#[test]
fn docs_only_return_head_reads_through_the_armed_span_pin() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    carry_definitions(&repo);
    git_commit(&repo, "base");
    let entered = commit_file(&repo, CLASSES, DOCS_CLASS, "classes");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let compiled = Bundle::compile_with(
        &root.join("recipes/self"),
        &root.join("agents"),
        &root.join("adapters"),
    )
    .unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    let mut engine = Engine::start(store, compiled, "docs pin", Some(repo.clone())).unwrap();
    let app = repo.join("pkg/app");
    std::fs::create_dir_all(&app).unwrap();
    engine.repo = app.clone();
    engine
        .store
        .append_next(
            &engine.run_id,
            EventType::PhaseEntered,
            json!({"phase": "implement", "head": entered}),
            None,
            None,
        )
        .unwrap();
    commit_file(&repo, "docs/answer.md", "# answer\n", "answer finding");
    let _ = engine.begin_effect_span(false, false, false);
    let copied = Command::new("cp")
        .args(["-a"])
        .arg(repo.join(".git"))
        .arg(app.join(".git"))
        .status()
        .unwrap();
    assert!(copied.success());
    let mut returned = state(Some("implement"), Cursor::RequestEffect);
    returned.visits.insert("implement".into(), 2);
    returned.last_decision = Some(decided(json!({"from": "review", "result": "residual"})));
    engine
        .decide(
            &returned,
            json!({"result": "complete", "inputs": {"fixes_docs_only": false}}),
        )
        .unwrap();
    let event = engine.store.load(&engine.run_id).unwrap().pop().unwrap();
    assert!(
        event.payload["inputs"].get("fixes_docs_only").is_none(),
        "the armed span pin must refuse the nearer .git head: {}",
        event.payload["inputs"]
    );
}
