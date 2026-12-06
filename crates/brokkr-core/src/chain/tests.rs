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
                crew_name: Some("fast-crew".into()),
                crew_digest: Some("c".repeat(64)),
                phases: vec!["plan__draft".into(), "plan__review".into()],
                protected_phases: vec!["plan__review".into()],
                stages: Vec::new(),
            },
            ChainStageRecord {
                id: "build".into(),
                recipe: "build-recipe".into(),
                base_recipe_digest: "d".repeat(64),
                stage_digest: "e".repeat(64),
                continue_on: None,
                crew_name: None,
                crew_digest: None,
                phases: vec!["build__implement".into(), "build__review".into()],
                protected_phases: vec!["build__review".into()],
                stages: Vec::new(),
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
            },
            ChainStageRecord {
                id: "y".into(),
                recipe: "r2".into(),
                base_recipe_digest: "e".repeat(64),
                stage_digest: "f".repeat(64),
                continue_on: None,
                crew_name: None,
                crew_digest: None,
                phases: vec!["y__implement".into(), "y__review".into()],
                protected_phases: vec!["y__review".into()],
                stages: Vec::new(),
            },
        ],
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
        crew_name: None,
        crew_digest: None,
        phases: phases.iter().map(|s| (*s).into()).collect(),
        protected_phases: protected.iter().map(|s| (*s).into()).collect(),
        stages: Vec::new(),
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
