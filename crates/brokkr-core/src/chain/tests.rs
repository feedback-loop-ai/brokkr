use serde_json::json;

use super::*;
use crate::envelope::EventType;
use crate::envelope_builder::EnvelopeBuilder;

fn sample_record() -> ChainManifestRecord {
    let mut endings = BTreeMap::new();
    endings.insert(
        "done".into(),
        EndingSpec {
            outputs: vec!["artifact".into()],
        },
    );
    endings.insert("stop".into(), EndingSpec::default());
    ChainManifestRecord {
        stages: vec![
            ChainStageRecord {
                id: "plan".into(),
                recipe: "plan-recipe".into(),
                base_recipe_digest: "a".repeat(64),
                stage_digest: "b".repeat(64),
                continue_on: Some("done".into()),
                junction: None,
                crew_name: Some("fast-crew".into()),
                crew_digest: Some("c".repeat(64)),
                phases: vec!["plan__draft".into(), "plan__review".into()],
                protected_phases: vec!["plan__review".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            },
            ChainStageRecord {
                id: "build".into(),
                recipe: "build-recipe".into(),
                base_recipe_digest: "d".repeat(64),
                stage_digest: "e".repeat(64),
                continue_on: None,
                junction: None,
                crew_name: None,
                crew_digest: None,
                phases: vec!["build__implement".into(), "build__review".into()],
                protected_phases: vec!["build__review".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            },
        ],
        outline: RecipeOutline {
            needs: vec!["brief".into()],
            endings,
        },
    }
}

#[test]
fn valid_outline_item_enforces_closed_grammar() {
    let max_len = "a".repeat(OUTLINE_ITEM_MAX_BYTES);
    for ok in ["plan", "spec.md", "review_report", "a1-b2.c_3", &max_len] {
        assert!(valid_outline_item(ok), "expected valid: {ok}");
    }
    let too_long = "a".repeat(OUTLINE_ITEM_MAX_BYTES + 1);
    for bad in [
        "", "Plan", "1plan", "_plan", "../plan", "plan doc", &too_long,
    ] {
        assert!(!valid_outline_item(bad), "expected invalid: {bad}");
    }
}

#[test]
fn implicit_outline_maps_every_terminal_to_empty_outputs() {
    let outline = RecipeOutline::implicit_for(&["done".into(), "stop".into()]);
    assert!(outline.needs.is_empty());
    assert_eq!(outline.endings.len(), 2);
    assert!(outline.endings["done"].outputs.is_empty());
    assert!(outline.endings["stop"].outputs.is_empty());
    assert!(!outline.is_empty());
    assert!(RecipeOutline::default().is_empty());
    assert!(!RecipeOutline {
        needs: vec!["brief".into()],
        endings: BTreeMap::new(),
    }
    .is_empty());
}

#[test]
fn chain_manifest_record_reads_from_started_event_and_formats_label() {
    let record = sample_record();
    let started = EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({
            "manifest": {
                "bundle_name": "plan-and-build",
                "chain": record,
            }
        }),
    )
    .seq(1)
    .sealed();
    let read = ChainManifestRecord::of_events(&[started]).expect("chain record present");
    assert_eq!(read, record);
    assert_eq!(read.label(), "plan(fast-crew) -> build");
}

#[test]
fn standalone_started_event_yields_no_chain_record() {
    let started = EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({
            "manifest": {
                "bundle_name": "fast",
            }
        }),
    )
    .seq(1)
    .sealed();
    assert_eq!(ChainManifestRecord::of_events(&[started]), None);
    assert_eq!(ChainManifestRecord::of_events(&[]), None);
}

#[test]
fn stage_index_resolves_nested_stages_and_preserves_standalone_double_underscore() {
    let empty = StageIndex::default();
    assert!(empty.is_empty());
    assert_eq!(empty.get("qa__check"), None);
    assert_eq!(empty.local_phase("qa__check"), "qa__check");
    assert_eq!(empty.sibling_phase("gate__review", "verify"), "verify");
    assert_eq!(empty.sibling_phase("gate__design", "specify"), "specify");
    assert!(!empty.is_office("custom__verify", "verify"));
    assert!(empty.is_office("verify", "verify"));
    assert!(empty.phases_for_office("triage").is_empty());

    let inner = ChainStageRecord {
        id: "z".into(),
        recipe: "inner-chain".into(),
        base_recipe_digest: "a".repeat(64),
        stage_digest: "b".repeat(64),
        continue_on: None,
        junction: None,
        crew_name: None,
        crew_digest: None,
        phases: vec![
            "z__x__triage".into(),
            "z__x__qa__check".into(),
            "z__x__review".into(),
            "z__y__implement".into(),
            "z__y__review".into(),
        ],
        protected_phases: vec!["z__x__review".into(), "z__y__review".into()],
        stages: vec![
            ChainStageRecord {
                id: "x".into(),
                recipe: "r1".into(),
                base_recipe_digest: "c".repeat(64),
                stage_digest: "d".repeat(64),
                continue_on: Some("done".into()),
                junction: None,
                crew_name: None,
                crew_digest: None,
                phases: vec![
                    "x__triage".into(),
                    "x__qa__check".into(),
                    "x__review".into(),
                    "bare_fallback".into(),
                ],
                protected_phases: vec!["x__review".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            },
            ChainStageRecord {
                id: "y".into(),
                recipe: "r2".into(),
                base_recipe_digest: "e".repeat(64),
                stage_digest: "f".repeat(64),
                continue_on: None,
                junction: None,
                crew_name: None,
                crew_digest: None,
                phases: vec!["y__implement".into(), "y__review".into()],
                protected_phases: vec!["y__review".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            },
        ],
        instances: Vec::new(),
    };
    let record = ChainManifestRecord {
        stages: vec![sample_record().stages.remove(0), inner],
        outline: RecipeOutline::default(),
    };
    let idx = record.stage_index();
    assert!(!idx.is_empty());
    assert_eq!(idx.local_phase("plan__review"), "review");
    assert_eq!(idx.sibling_phase("plan__review", "verify"), "plan__verify");
    assert_eq!(idx.local_phase("z__x__qa__check"), "qa__check");
    assert_eq!(
        idx.sibling_phase("z__x__qa__check", "verify"),
        "z__x__verify"
    );
    let leaf = idx.get("z__x__qa__check").expect("nested leaf entry");
    assert_eq!(leaf.stage_id, "z__x");
    assert_eq!(leaf.protected_phases, vec!["z__x__review".to_string()]);
    assert_eq!(idx.local_phase("z__bare_fallback"), "bare_fallback");
    assert_eq!(idx.phases_for_office("triage"), vec!["z__x__triage"]);
    assert!(idx.is_office("z__y__implement", "implement"));
    assert_eq!(
        idx.sibling_phase("plan__review", "specify"),
        "plan__specify"
    );
    assert_eq!(idx.sibling_phase("z__x__qa__check", "tasks"), "z__x__tasks");
    assert_eq!(idx.sibling_phase("outside", "specify"), "specify");

    let started = EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({"manifest": {"chain": record}}),
    )
    .seq(1)
    .sealed();
    assert_eq!(StageIndex::of_events(std::slice::from_ref(&started)), idx);
    assert!(StageIndex::of_events(&[]).is_empty());
    assert!(StageIndex::of_started(&json!({"manifest": {}})).is_empty());
}

fn stage_rec(
    id: &str,
    phases: &[&str],
    protected: &[&str],
    cont: Option<&str>,
) -> ChainStageRecord {
    ChainStageRecord {
        id: id.into(),
        recipe: format!("{id}-recipe"),
        base_recipe_digest: "a".repeat(64),
        stage_digest: "b".repeat(64),
        continue_on: cont.map(str::to_string),
        junction: None,
        crew_name: None,
        crew_digest: None,
        phases: phases.iter().map(|s| (*s).into()).collect(),
        protected_phases: protected.iter().map(|s| (*s).into()).collect(),
        stages: Vec::new(),
        instances: Vec::new(),
    }
}

struct JournalBuilder {
    evs: Vec<EventEnvelope>,
    seq: u64,
    prev: String,
}

impl JournalBuilder {
    fn start(payload: serde_json::Value) -> Self {
        let mut jb = Self {
            evs: Vec::new(),
            seq: 0,
            prev: crate::canonical::ZERO_HASH.to_string(),
        };
        jb.emit(EventType::RunStarted, payload);
        jb
    }

    fn emit(&mut self, kind: EventType, payload: serde_json::Value) {
        self.seq += 1;
        let env = EnvelopeBuilder::new(kind, payload)
            .seq(self.seq)
            .previous(self.prev.as_str())
            .sealed();
        self.prev = env.event_hash.clone();
        self.evs.push(env);
    }

    fn phase(&mut self, phase: &str, eid: &str, result: &str, decision: serde_json::Value) {
        self.emit(EventType::PhaseEntered, json!({"phase": phase}));
        self.emit(
            EventType::EffectRequested,
            json!({"effect_id": eid, "seat": phase, "phase": phase}),
        );
        self.emit(
            EventType::EffectStarted,
            json!({"effect_id": eid, "attempt_id": format!("a-{eid}")}),
        );
        self.emit(
            EventType::EffectSucceeded,
            json!({"effect_id": eid, "attempt_id": format!("a-{eid}"), "result": {"result": result}}),
        );
        self.emit(EventType::TransitionDecided, decision);
    }

    fn conclude(mut self, terminal: &str, event: EventType) -> Vec<EventEnvelope> {
        self.emit(EventType::PhaseEntered, json!({"phase": terminal}));
        self.emit(event, json!({}));
        self.evs
    }
}

fn build_chain_journal(mode: &str) -> Vec<EventEnvelope> {
    let chain_record = ChainManifestRecord {
        stages: vec![
            stage_rec(
                "a",
                &["a__triage", "a__implement", "a__verify", "a__review"],
                &["a__review"],
                Some("done"),
            ),
            stage_rec("b", &["b__implement", "b__ship"], &["b__ship"], None),
        ],
        outline: RecipeOutline::default(),
    };
    let mut jb = JournalBuilder::start(
        json!({"feature": "chain-test", "manifest": {"bundle_name": "chained", "chain": chain_record}}),
    );
    jb.phase(
        "a__triage",
        "e1",
        "feature",
        json!({"rule_id": "a__T1", "from": "a__triage", "result": "feature", "next": "a__implement", "severity": "normal", "inputs": {}}),
    );
    jb.phase(
        "a__implement",
        "e2",
        "complete",
        json!({"rule_id": "a__I1", "from": "a__implement", "result": "complete", "next": "a__verify", "severity": "normal", "inputs": {}}),
    );
    jb.phase(
        "a__verify",
        "e3",
        "pass",
        json!({"rule_id": "a__V1", "from": "a__verify", "result": "pass", "next": "a__review", "severity": "normal", "inputs": {"max_residual_severity": "low"}}),
    );
    if mode == "refused" {
        jb.phase(
            "a__review",
            "e4",
            "residual",
            json!({"rule_id": "a__R-HARD", "from": "a__review", "result": "residual", "next": "stop", "severity": "hard", "inputs": {"max_residual_severity": "high"}}),
        );
        return jb.conclude("stop", EventType::RunStopped);
    }
    jb.phase(
        "a__review",
        "e4",
        "residual",
        json!({"rule_id": "a__R-FLAG", "from": "a__review", "result": "residual", "next": "b__implement", "severity": "flagged", "inputs": {"max_residual_severity": "low"}}),
    );
    if mode == "ship-blocked" {
        jb.phase(
            "b__implement",
            "e5",
            "complete",
            json!({"rule_id": "b__I1", "from": "b__implement", "result": "complete", "next": "b__ship", "severity": "normal", "inputs": {}}),
        );
        jb.phase(
            "b__ship",
            "e6",
            "ready",
            json!({"rule_id": "b__S1", "from": "b__ship", "result": "ready", "next": "stop", "severity": "hard", "inputs": {}}),
        );
        return jb.conclude("stop", EventType::RunStopped);
    }
    jb.phase(
        "b__implement",
        "e5",
        "complete",
        json!({"rule_id": "b__I1", "from": "b__implement", "result": "complete", "next": "done", "severity": "normal", "inputs": {}}),
    );
    jb.conclude("done", EventType::RunCompleted)
}

#[test]
fn chained_triage_residuals_endings_and_aggregate_ignore_standalone_double_underscore() {
    use crate::ending::{closing, Ending};
    use crate::fold::fold;
    use crate::residual::{residuals, ResidualPhase};
    use crate::summary::{aggregate, Account, Carried};

    let completed = build_chain_journal("flagged");
    let state = fold(&completed).expect("chain journal folds");
    assert_eq!(state.strategy.as_deref(), Some("feature"));
    assert_eq!(
        state.phase_strategies.get("a__triage").map(String::as_str),
        Some("feature")
    );
    assert_eq!(state.strategy_for("a__implement"), Some("feature"));
    let res = residuals(&completed);
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].phase, ResidualPhase::Verify);
    assert_eq!(res[1].phase, ResidualPhase::Review);
    assert_eq!(
        closing(&completed, &state).unwrap().ended.ending,
        Ending::ShippedFlagged
    );
    assert_eq!(aggregate(&completed, Some(&state)).implement_visits, 2);
    let whole = Account::whole("run-1", &completed);
    let mut inc = Account::empty("run-1");
    for ev in &completed {
        match inc.onto(std::slice::from_ref(ev)) {
            Carried::Account(acc) => inc = *acc,
            Carried::Refold => panic!("unexpected refold"),
        }
    }
    assert_eq!(whole, inc);

    let refused = build_chain_journal("refused");
    assert_eq!(
        closing(&refused, &fold(&refused).unwrap())
            .unwrap()
            .ended
            .ending,
        Ending::Refused
    );
    let blocked = build_chain_journal("ship-blocked");
    assert_eq!(
        closing(&blocked, &fold(&blocked).unwrap())
            .unwrap()
            .ended
            .ending,
        Ending::Blocked
    );

    let mut plain =
        JournalBuilder::start(json!({"feature": "plain", "manifest": {"bundle_name": "plain"}}));
    plain.phase(
        "foo__triage",
        "e1",
        "feature",
        json!({"rule_id": "T1", "from": "foo__triage", "result": "feature", "next": "custom__verify", "severity": "normal", "inputs": {}}),
    );
    plain.phase(
        "custom__verify",
        "e2",
        "pass",
        json!({"rule_id": "V1", "from": "custom__verify", "result": "pass", "next": "done", "severity": "flagged", "inputs": {"max_residual_severity": "low"}}),
    );
    let evs = plain.conclude("done", EventType::RunCompleted);
    let st = fold(&evs).unwrap();
    assert_eq!(st.strategy, None);
    assert!(residuals(&evs).is_empty());
    assert_eq!(closing(&evs, &st).unwrap().ended.ending, Ending::Shipped);
    assert_eq!(aggregate(&evs, Some(&st)).implement_visits, 0);
}

#[test]
fn computed_inputs_scopes_strategy_to_each_chain_stage_and_preserves_standalone() {
    use crate::fold::{computed_inputs, fold};

    let mut plain =
        JournalBuilder::start(json!({"feature": "plain", "manifest": {"bundle_name": "plain"}}));
    plain.phase(
        "triage",
        "e1",
        "chore",
        json!({"rule_id": "T1", "from": "triage", "result": "chore", "next": "implement", "severity": "normal", "inputs": {}}),
    );
    let plain_state = fold(&plain.evs).unwrap();
    assert_eq!(plain_state.strategy_for("implement"), Some("chore"));
    assert_eq!(
        computed_inputs(&plain_state, "implement", "complete", false).get("strategy"),
        Some(&json!("chore"))
    );

    let chain_manifest = serde_json::to_value(ChainManifestRecord {
        stages: vec![
            stage_rec(
                "a",
                &["a__triage", "a__implement"],
                &["a__implement"],
                Some("done"),
            ),
            stage_rec(
                "b",
                &["b__intake", "b__triage", "b__implement"],
                &["b__implement"],
                None,
            ),
        ],
        outline: RecipeOutline::default(),
    })
    .unwrap();
    let mut chain = JournalBuilder::start(json!({
        "feature": "chained",
        "manifest": {"bundle_name": "c", "chain": chain_manifest}
    }));
    chain.phase(
        "a__triage",
        "e1",
        "chore",
        json!({"rule_id": "a__T1", "from": "a__triage", "result": "chore", "next": "a__implement", "severity": "normal", "inputs": {}}),
    );
    let after_a = fold(&chain.evs).unwrap();
    assert_eq!(after_a.strategy.as_deref(), Some("chore"));
    assert_eq!(after_a.strategy_for("a__implement"), Some("chore"));
    assert_eq!(after_a.strategy_for("b__intake"), None);
    assert_eq!(
        computed_inputs(&after_a, "a__implement", "complete", false).get("strategy"),
        Some(&json!("chore"))
    );
    assert_eq!(
        computed_inputs(&after_a, "b__intake", "complete", false).get("strategy"),
        None,
        "stage b intake before b__triage must not inherit stage a strategy"
    );

    chain.phase(
        "a__implement",
        "e2",
        "complete",
        json!({"rule_id": "a__I1", "from": "a__implement", "result": "complete", "next": "b__intake", "severity": "normal", "inputs": {}}),
    );
    chain.phase(
        "b__intake",
        "e3",
        "framed",
        json!({"rule_id": "b__IN1", "from": "b__intake", "result": "framed", "next": "b__triage", "severity": "normal", "inputs": {}}),
    );
    chain.phase(
        "b__triage",
        "e4",
        "design",
        json!({"rule_id": "b__T1", "from": "b__triage", "result": "design", "next": "b__implement", "severity": "normal", "inputs": {}}),
    );
    let after_b = fold(&chain.evs).unwrap();
    assert_eq!(after_b.strategy_for("a__implement"), Some("chore"));
    assert_eq!(after_b.strategy_for("b__implement"), Some("design"));
    assert_eq!(
        computed_inputs(&after_b, "b__implement", "complete", false).get("strategy"),
        Some(&json!("design"))
    );
}

#[test]
fn valid_junction_terminal_enforces_closed_grammar_and_boundaries() {
    let max_len = "a".repeat(OUTLINE_ITEM_MAX_BYTES);
    for ok in ["done", "needs_rework", "fast-done", "a1_b2-c3", &max_len] {
        assert!(valid_junction_terminal(ok), "expected valid: {ok}");
    }
    let too_long = "a".repeat(OUTLINE_ITEM_MAX_BYTES + 1);
    for bad in [
        "",
        "stop",
        "a__b",
        "Done",
        "1done",
        "_done",
        "-done",
        "done.md",
        "done space",
        "done/x",
        &too_long,
    ] {
        assert!(!valid_junction_terminal(bad), "expected invalid: {bad}");
    }
}

#[test]
fn junction_target_and_linear_stage_record_serialization_boundaries() {
    let linear = sample_record();
    let linear_json = serde_json::to_value(&linear).unwrap();
    let stage0 = linear_json["stages"][0].as_object().unwrap();
    assert!(!stage0.contains_key("junction"));
    assert!(!stage0.contains_key("instances"));
    assert!(!linear.has_junctions());

    let stage_target = JunctionTarget::Stage {
        stage: "build".into(),
        instance: None,
        crew_name: None,
        crew_digest: None,
        stage_digest: None,
    };
    assert_eq!(stage_target.label(), "build");
    let stage_val = serde_json::to_value(&stage_target).unwrap();
    assert_eq!(stage_val, json!({"kind": "stage", "stage": "build"}));

    let crew_target = JunctionTarget::Stage {
        stage: "build".into(),
        instance: Some("build_arm1".into()),
        crew_name: Some("frontier".into()),
        crew_digest: Some("f".repeat(64)),
        stage_digest: Some("e".repeat(64)),
    };
    assert_eq!(crew_target.label(), "build(frontier)");
    let rt: JunctionTarget =
        serde_json::from_value(serde_json::to_value(&crew_target).unwrap()).unwrap();
    assert_eq!(rt, crew_target);

    let end_target = JunctionTarget::End {
        terminal: "blocked".into(),
    };
    assert_eq!(end_target.label(), "end:blocked");
    let end_val = serde_json::to_value(&end_target).unwrap();
    assert_eq!(end_val, json!({"kind": "end", "terminal": "blocked"}));

    let err = serde_json::from_value::<JunctionTarget>(json!({
        "kind": "end",
        "terminal": "done",
        "extra": true
    }))
    .unwrap_err();
    assert!(err.to_string().contains("unknown field"));
}

fn leaf_stage(id: &str, phases: &[&str], protected: &[&str]) -> ChainStageRecord {
    ChainStageRecord {
        id: id.into(),
        recipe: format!("{id}-r"),
        base_recipe_digest: "a".repeat(64),
        stage_digest: "b".repeat(64),
        continue_on: None,
        junction: None,
        crew_name: None,
        crew_digest: None,
        phases: phases.iter().map(|s| (*s).to_string()).collect(),
        protected_phases: protected.iter().map(|s| (*s).to_string()).collect(),
        stages: Vec::new(),
        instances: Vec::new(),
    }
}

fn sample_junction_stage_record(
    id: &str,
    arms: BTreeMap<String, JunctionTarget>,
) -> ChainStageRecord {
    ChainStageRecord {
        id: id.into(),
        recipe: format!("{id}-r"),
        base_recipe_digest: "a".repeat(64),
        stage_digest: "b".repeat(64),
        continue_on: None,
        junction: Some(StageJunctionRecord { on_ending: arms }),
        crew_name: None,
        crew_digest: None,
        phases: vec![format!("{id}__decide")],
        protected_phases: vec![format!("{id}__decide")],
        stages: Vec::new(),
        instances: Vec::new(),
    }
}

fn fast_build_target() -> JunctionTarget {
    JunctionTarget::Stage {
        stage: "build".into(),
        instance: Some("build_arm1".into()),
        crew_name: Some("fast".into()),
        crew_digest: Some("1".repeat(64)),
        stage_digest: Some("2".repeat(64)),
    }
}

fn sample_specialized_chain_record() -> ChainManifestRecord {
    let mut junction_arms = BTreeMap::new();
    junction_arms.insert("chore".into(), fast_build_target());
    junction_arms.insert(
        "feature".into(),
        JunctionTarget::Stage {
            stage: "build".into(),
            instance: Some("build_arm2".into()),
            crew_name: Some("frontier".into()),
            crew_digest: Some("3".repeat(64)),
            stage_digest: Some("4".repeat(64)),
        },
    );
    let nested_leaf = leaf_stage("leaf", &["leaf__triage", "leaf__review"], &["leaf__review"]);
    ChainManifestRecord {
        stages: vec![
            sample_junction_stage_record("triage", junction_arms),
            ChainStageRecord {
                id: "build".into(),
                recipe: "build-r".into(),
                base_recipe_digest: "c".repeat(64),
                stage_digest: "d".repeat(64),
                continue_on: Some("done".into()),
                junction: None,
                crew_name: None,
                crew_digest: None,
                phases: Vec::new(),
                protected_phases: Vec::new(),
                stages: Vec::new(),
                instances: vec![
                    ChainStageInstanceRecord {
                        instance: "build_arm1".into(),
                        stage_digest: "2".repeat(64),
                        crew_name: Some("fast".into()),
                        crew_digest: Some("1".repeat(64)),
                        phases: vec!["build_arm1__implement".into(), "build_arm1__review".into()],
                        protected_phases: vec!["build_arm1__review".into()],
                        stages: Vec::new(),
                    },
                    ChainStageInstanceRecord {
                        instance: "build_arm2".into(),
                        stage_digest: "4".repeat(64),
                        crew_name: Some("frontier".into()),
                        crew_digest: Some("3".repeat(64)),
                        phases: Vec::new(),
                        protected_phases: Vec::new(),
                        stages: vec![nested_leaf],
                    },
                ],
            },
            ChainStageRecord {
                id: "ship".into(),
                recipe: "ship-r".into(),
                base_recipe_digest: "e".repeat(64),
                stage_digest: "f".repeat(64),
                continue_on: None,
                junction: None,
                crew_name: Some("ops".into()),
                crew_digest: Some("9".repeat(64)),
                phases: vec!["ship__publish".into()],
                protected_phases: vec!["ship__publish".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            },
        ],
        outline: RecipeOutline::default(),
    }
}

#[test]
fn stage_index_indexes_specialized_instances_and_nested_instance_chains() {
    let record = sample_specialized_chain_record();
    assert!(record.has_junctions());
    assert_eq!(
        record.label(),
        "triage[chore->build(fast), feature->build(frontier)] | build[done] | ship(ops)"
    );

    let index = record.stage_index();
    assert_eq!(index.local_phase("build_arm1__implement"), "implement");
    assert_eq!(
        index.sibling_phase("build_arm1__implement", "review"),
        "build_arm1__review"
    );
    assert_eq!(
        index.get("build_arm1__implement").unwrap().protected_phases,
        vec!["build_arm1__review"]
    );
    assert_eq!(index.local_phase("build_arm2__leaf__triage"), "triage");
    assert_eq!(
        index.sibling_phase("build_arm2__leaf__triage", "review"),
        "build_arm2__leaf__review"
    );
    assert_eq!(
        index
            .get("build_arm2__leaf__triage")
            .unwrap()
            .protected_phases,
        vec!["build_arm2__leaf__review"]
    );
}

#[test]
fn has_junctions_detects_nested_stage_and_instance_junctions() {
    let inner = sample_specialized_chain_record().stages[0].clone();
    let outer_nested = ChainManifestRecord {
        stages: vec![ChainStageRecord {
            stages: vec![inner.clone()],
            ..leaf_stage("outer", &[], &[])
        }],
        outline: RecipeOutline::default(),
    };
    assert!(outer_nested.has_junctions());

    assert!(chain_with_nested_instance(inner).has_junctions());
}

fn chain_with_nested_instance(inner: ChainStageRecord) -> ChainManifestRecord {
    ChainManifestRecord {
        stages: vec![ChainStageRecord {
            instances: vec![ChainStageInstanceRecord {
                instance: "outer_arm1".into(),
                stage_digest: "b".repeat(64),
                crew_name: None,
                crew_digest: None,
                phases: Vec::new(),
                protected_phases: Vec::new(),
                stages: vec![inner],
            }],
            ..leaf_stage("outer", &[], &[])
        }],
        outline: RecipeOutline::default(),
    }
}

fn decision_payload(
    from: &str,
    result: &str,
    rule_id: &str,
    next: Option<&str>,
    inputs: serde_json::Value,
) -> serde_json::Value {
    json!({
        "from": from,
        "result": result,
        "rule_id": rule_id,
        "next": next,
        "severity": next.map(|_| "normal"),
        "inputs": inputs,
        "problem": next.is_none().then_some("blocked")
    })
}

#[test]
fn taken_junctions_extracts_only_taken_valid_junction_decisions() {
    let mut seq = 0u64;
    let mut mk = |event_type: EventType, payload: serde_json::Value| {
        seq += 1;
        EnvelopeBuilder::new(event_type, payload)
            .run("run-junc-1")
            .seq(seq)
            .build()
    };
    let sel_stage = JunctionSelection {
        from_stage: "triage".into(),
        ending: "chore".into(),
        target: fast_build_target(),
    };
    let sel_end = JunctionSelection {
        from_stage: "build".into(),
        ending: "blocked".into(),
        target: JunctionTarget::End {
            terminal: "blocked".into(),
        },
    };
    let events = vec![
        mk(EventType::RunStarted, json!({"manifest": {}})),
        mk(EventType::TransitionDecided, json!({"bad": true})),
        mk(
            EventType::TransitionDecided,
            decision_payload(
                "triage__decide",
                "chore",
                "triage__R1",
                None,
                json!({"junction": sel_stage}),
            ),
        ),
        mk(
            EventType::TransitionDecided,
            decision_payload(
                "triage__draft",
                "ok",
                "triage__R0",
                Some("triage__decide"),
                json!({}),
            ),
        ),
        mk(
            EventType::TransitionDecided,
            decision_payload(
                "triage__decide",
                "chore",
                "triage__R1",
                Some("build_arm1__implement"),
                json!({"junction": {"bogus": 1}}),
            ),
        ),
        mk(
            EventType::TransitionDecided,
            decision_payload(
                "triage__decide",
                "chore",
                "triage__R1",
                Some("build_arm1__implement"),
                json!({"junction": sel_stage}),
            ),
        ),
        mk(
            EventType::TransitionDecided,
            decision_payload(
                "build_arm1__review",
                "blocked",
                "build_arm1__R2",
                Some("blocked"),
                json!({"junction": sel_end}),
            ),
        ),
    ];

    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].seq, 6);
    assert_eq!(taken[0].from_phase, "triage__decide");
    assert_eq!(taken[0].to_phase, "build_arm1__implement");
    assert_eq!(taken[0].rule_id, "triage__R1");
    assert_eq!(taken[0].selection, sel_stage);
    assert_eq!(taken[0].label(), "triage.chore -> build(fast)");

    assert_eq!(taken[1].seq, 7);
    assert_eq!(taken[1].from_phase, "build_arm1__review");
    assert_eq!(taken[1].to_phase, "blocked");
    assert_eq!(taken[1].rule_id, "build_arm1__R2");
    assert_eq!(taken[1].selection, sel_end);
    assert_eq!(taken[1].label(), "build.blocked -> end:blocked");
}

#[test]
fn label_preserves_nested_junction_arms_inside_linear_outer_chain_and_instances() {
    let inner = sample_specialized_chain_record();
    let linear_wrapping_junction = ChainManifestRecord {
        stages: vec![
            ChainStageRecord {
                continue_on: Some("done".into()),
                ..leaf_stage("prep", &["prep__work"], &["prep__review"])
            },
            ChainStageRecord {
                continue_on: Some("done".into()),
                stages: inner.stages.clone(),
                ..leaf_stage("branch", &[], &[])
            },
            leaf_stage("post", &["post__work"], &["post__review"]),
        ],
        outline: RecipeOutline::default(),
    };
    assert_eq!(
        linear_wrapping_junction.label(),
        "prep -> branch{triage[chore->build(fast), feature->build(frontier)] | build[done] | ship(ops)} -> post"
    );

    let junction_wrapping_linear_wrapping_junction = ChainManifestRecord {
        stages: vec![
            ChainStageRecord {
                junction: Some(StageJunctionRecord {
                    on_ending: BTreeMap::from([
                        (
                            "done".into(),
                            JunctionTarget::Stage {
                                stage: "release".into(),
                                instance: None,
                                crew_name: None,
                                crew_digest: None,
                                stage_digest: None,
                            },
                        ),
                        (
                            "blocked".into(),
                            JunctionTarget::End {
                                terminal: "outer-blocked".into(),
                            },
                        ),
                    ]),
                }),
                stages: linear_wrapping_junction.stages.clone(),
                ..leaf_stage("mid", &[], &[])
            },
            leaf_stage("release", &["release__work"], &["release__review"]),
        ],
        outline: RecipeOutline::default(),
    };
    assert_eq!(
        junction_wrapping_linear_wrapping_junction.label(),
        "mid{prep -> branch{triage[chore->build(fast), feature->build(frontier)] | build[done] | ship(ops)} -> post}[blocked->end:outer-blocked, done->release] | release"
    );

    let inst_nested = chain_with_nested_instance(inner.stages[0].clone());
    assert_eq!(
        inst_nested.label(),
        "outer{triage[chore->build(fast), feature->build(frontier)]}"
    );
}

#[test]
fn taken_junctions_unpacks_ordered_multi_hop_array_payload() {
    let inner_sel = JunctionSelection {
        from_stage: "inner__triage".into(),
        ending: "blocked".into(),
        target: JunctionTarget::End {
            terminal: "blocked".into(),
        },
    };
    let outer_sel = JunctionSelection {
        from_stage: "inner".into(),
        ending: "blocked".into(),
        target: JunctionTarget::End {
            terminal: "outer-blocked".into(),
        },
    };
    let events = vec![EnvelopeBuilder::new(
        EventType::TransitionDecided,
        decision_payload(
            "inner__triage__review",
            "blocked",
            "inner__triage__R-BLOCKED",
            Some("outer-blocked"),
            json!({"junction": [inner_sel.clone(), outer_sel.clone()]}),
        ),
    )
    .run("r1")
    .seq(4)
    .build()];
    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].seq, 4);
    assert_eq!(taken[0].rule_id, "inner__triage__R-BLOCKED");
    assert_eq!(taken[0].selection, inner_sel);
    assert_eq!(taken[0].label(), "inner__triage.blocked -> end:blocked");
    assert_eq!(taken[1].seq, 4);
    assert_eq!(taken[1].rule_id, "inner__triage__R-BLOCKED");
    assert_eq!(taken[1].selection, outer_sel);
    assert_eq!(taken[1].label(), "inner.blocked -> end:outer-blocked");
}
