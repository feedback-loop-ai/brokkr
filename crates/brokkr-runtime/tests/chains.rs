//! Hermetic unit and integration tests for recipe outlines and ordered chains
//! (decision 0136, Slice 2).

use std::path::{Path, PathBuf};

use brokkr_core::chain::ChainManifestRecord;
use brokkr_core::Status;
use brokkr_runtime::bundle::{Bundle, ChainError, CompileError, CrewError, CrewRequest};
use brokkr_runtime::engine::{Engine, EngineError};
use brokkr_store::Store;
use serde_json::{json, Value};

fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

fn init_git_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let run_git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?} failed");
    };
    run_git(&["init", "-q"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test"]);
    run_git(&["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README.md"), "chain fixture\n").unwrap();
    run_git(&["add", "README.md"]);
    run_git(&["commit", "-q", "-m", "init"]);
}

struct ChainFixture {
    root: tempfile::TempDir,
}

impl ChainFixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        for sub in ["agents/charters", "adapters", "crews", "recipes"] {
            std::fs::create_dir_all(r.join(sub)).unwrap();
        }
        let ws = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let raw_claude = std::fs::read_to_string(ws.join("adapters/claude.json")).unwrap();
        let mut claude: Value = serde_json::from_str(&raw_claude).unwrap();
        claude["models"]["flash"] = json!({"id": "claude-flash-test", "tier": "provisional"});
        write_json(&r.join("adapters/claude.json"), &claude);
        std::fs::copy(ws.join("adapters/exec.json"), r.join("adapters/exec.json")).unwrap();

        std::fs::write(r.join("agents/charters/work.md"), "# Work\n").unwrap();
        std::fs::write(r.join("agents/charters/review.md"), "# Review\n").unwrap();
        write_json(
            &r.join("agents/worker.json"),
            &json!({
                "description": "Chain worker agent.",
                "charter": "charters/work.md",
                "models": ["opus"],
                "efforts": {"opus": "high"}
            }),
        );
        write_json(
            &r.join("agents/reviewer.json"),
            &json!({
                "description": "Chain review gate agent.",
                "charter": "charters/review.md",
                "models": ["fable"],
                "efforts": {"fable": "xhigh"}
            }),
        );
        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn stage_policy(work_phase: &str) -> Value {
        json!({
            "schema": "forge.phase-machine/v2",
            "phases": [work_phase, "review", "done", "stop"],
            "initial": work_phase,
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "W-OK", "from": work_phase, "result": "complete", "next": "review", "reason": "to review"},
                {"id": "W-FAIL", "from": work_phase, "result": "broken", "next": "stop", "severity": "hard", "reason": "broken"},
                {"id": "R-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "clean"},
                {"id": "R-HOLD", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "hold"}
            ]
        })
    }

    fn add_exec_stage(
        &self,
        name: &str,
        work_phase: &str,
        work_result: &str,
        review_result: &str,
        outline: Option<Value>,
    ) {
        let dir = self.path(&format!("recipes/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let work_agent = format!("{name}-work");
        let rev_agent = format!("{name}-rev");
        let work_cmd = crate::office::answering(":", work_result);
        let rev_cmd = crate::office::answering(":", review_result);
        let work_refs: Vec<&str> = work_cmd.iter().map(String::as_str).collect();
        let rev_refs: Vec<&str> = rev_cmd.iter().map(String::as_str).collect();
        crate::office::hire(self.root.path(), &work_agent, &work_refs, None);
        crate::office::hire(self.root.path(), &rev_agent, &rev_refs, None);
        let rev_adapter_path = self.path(&format!("adapters/{rev_agent}.json"));
        let mut rev_adapter: Value =
            serde_json::from_str(&std::fs::read_to_string(&rev_adapter_path).unwrap()).unwrap();
        rev_adapter["trust_tier"] = json!("trusted");
        rev_adapter["judges"] = json!([rev_agent]);
        write_json(&rev_adapter_path, &rev_adapter);
        self.write_stage_bundle(name, work_phase, (&work_agent, &rev_agent), outline);
    }

    fn add_agent_stage(&self, name: &str, work_phase: &str, outline: Option<Value>) {
        self.write_stage_bundle(name, work_phase, ("worker", "reviewer"), outline);
    }

    fn write_stage_bundle(
        &self,
        name: &str,
        work_phase: &str,
        (work_agent, rev_agent): (&str, &str),
        outline: Option<Value>,
    ) {
        let dir = self.path(&format!("recipes/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        write_json(&dir.join("policy.json"), &Self::stage_policy(work_phase));
        let mut bundle = json!({
            "name": name,
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                work_phase: {"class": "work", "results": ["complete", "broken"], "agent": work_agent},
                "review": {"class": "gate", "results": ["clean", "security-hold"], "agent": rev_agent}
            }
        });
        if let Some(outline) = outline {
            bundle["outline"] = outline;
        }
        write_json(&dir.join("bundle.json"), &bundle);
    }

    fn add_chain(&self, name: &str, body: Value) {
        let dir = self.path(&format!("recipes/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        write_json(&dir.join("bundle.json"), &body);
    }

    fn compile(&self, recipe: &str, crew: Option<&CrewRequest>) -> Result<Bundle, CompileError> {
        Bundle::compile_with_crew(
            &self.path(&format!("recipes/{recipe}")),
            &self.path("agents"),
            &self.path("adapters"),
            crew,
        )
    }
}

#[test]
fn two_stage_chain_compiles_pins_manifest_and_executes_end_to_end() {
    let fx = ChainFixture::new();
    fx.add_exec_stage(
        "plan-stage",
        "draft",
        "complete",
        "clean",
        Some(json!({
            "needs": ["brief"],
            "endings": {"done": {"outputs": ["plan_doc"]}, "stop": {}}
        })),
    );
    fx.add_exec_stage(
        "build-stage",
        "implement",
        "complete",
        "clean",
        Some(json!({
            "needs": ["plan_doc"],
            "endings": {"done": {"outputs": ["artifact"]}, "stop": {}}
        })),
    );
    fx.add_chain(
        "plan-and-build",
        json!({
            "name": "plan-and-build",
            "description": "Two-stage delivery chain.",
            "cost": "medium",
            "outline": {
                "needs": ["brief"],
                "endings": {"done": {"outputs": ["plan_doc", "artifact"]}, "stop": {}}
            },
            "stages": [
                {"id": "plan", "recipe": "plan-stage", "continue_on": "done"},
                {"id": "build", "recipe": "build-stage"}
            ]
        }),
    );

    let bundle = fx.compile("plan-and-build", None).expect("chain compiles");
    assert_eq!(bundle.machine.initial, "plan__draft");
    assert_eq!(
        bundle.machine.phases,
        vec![
            "plan__draft",
            "plan__review",
            "build__implement",
            "build__review",
            "done",
            "stop"
        ]
    );
    assert_eq!(
        bundle.protected_phases,
        vec!["plan__review", "build__review"]
    );
    assert_eq!(bundle.outline.needs, vec!["brief"]);
    assert_eq!(
        bundle.outline.endings["done"].outputs,
        vec!["plan_doc", "artifact"]
    );
    assert!(bundle.manifest.get("crew").is_none());
    let chain_rec: ChainManifestRecord =
        serde_json::from_value(bundle.manifest["chain"].clone()).expect("pinned chain record");
    assert_eq!(chain_rec.stages.len(), 2);
    assert_eq!(chain_rec.stages[0].id, "plan");
    assert_eq!(chain_rec.stages[0].continue_on.as_deref(), Some("done"));
    assert_eq!(chain_rec.stages[1].id, "build");
    assert_eq!(chain_rec.stages[1].continue_on, None);

    let repo = fx.path("repo");
    init_git_repo(&repo);
    let db = fx.path("state/journal.db");
    let mut engine = Engine::start(
        Store::open(&db).unwrap(),
        bundle,
        "Deliver Slice 2",
        Some(repo),
    )
    .unwrap();
    let run_id = engine.run_id.clone();
    engine.drive().unwrap();
    let store = Store::open(&db).unwrap();
    let events = store.load(&run_id).unwrap();
    let state = brokkr_core::fold(&events).unwrap();
    assert_eq!(state.run.status(), Status::Completed);
    assert_eq!(state.phase.as_deref(), Some("done"));
    for visited in [
        "plan__draft",
        "plan__review",
        "build__implement",
        "build__review",
    ] {
        assert_eq!(
            state.visits.get(visited).copied(),
            Some(1),
            "expected phase {visited} visited once"
        );
    }
    let from_journal = ChainManifestRecord::of_events(&events).expect("chain in run/started");
    assert_eq!(from_journal, chain_rec);
    assert_eq!(from_journal.label(), "plan -> build");
}

#[test]
fn three_stage_chain_executes_and_stage_stop_halts_without_entering_later_stages() {
    let fx = ChainFixture::new();
    fx.add_exec_stage(
        "s1",
        "spec",
        "complete",
        "clean",
        Some(json!({"endings": {"done": {"outputs": ["spec_doc"]}}})),
    );
    fx.add_exec_stage(
        "s2",
        "code",
        "complete",
        "clean",
        Some(json!({"needs": ["spec_doc"], "endings": {"done": {"outputs": ["patch"]}}})),
    );
    fx.add_exec_stage(
        "s2-stop",
        "code",
        "broken",
        "clean",
        Some(json!({"needs": ["spec_doc"], "endings": {"done": {"outputs": ["patch"]}}})),
    );
    fx.add_exec_stage(
        "s3",
        "ship",
        "complete",
        "clean",
        Some(json!({"needs": ["patch"], "endings": {"done": {"outputs": ["release"]}}})),
    );
    fx.add_chain(
        "three-ok",
        json!({
            "name": "three-ok",
            "stages": [
                {"id": "spec", "recipe": "s1"},
                {"id": "code", "recipe": "s2"},
                {"id": "ship", "recipe": "s3"}
            ]
        }),
    );
    fx.add_chain(
        "three-stop",
        json!({
            "name": "three-stop",
            "stages": [
                {"id": "spec", "recipe": "s1"},
                {"id": "code", "recipe": "s2-stop"},
                {"id": "ship", "recipe": "s3"}
            ]
        }),
    );

    let repo = fx.path("repo");
    init_git_repo(&repo);
    let db = fx.path("state/journal.db");

    let ok_bundle = fx.compile("three-ok", None).unwrap();
    let mut ok_engine = Engine::start(
        Store::open(&db).unwrap(),
        ok_bundle,
        "3-stage ok",
        Some(repo.clone()),
    )
    .unwrap();
    let ok_id = ok_engine.run_id.clone();
    ok_engine.drive().unwrap();
    let ok_state = brokkr_core::fold(&Store::open(&db).unwrap().load(&ok_id).unwrap()).unwrap();
    assert_eq!(ok_state.run.status(), Status::Completed);
    assert_eq!(ok_state.visits.get("ship__review").copied(), Some(1));

    let stop_bundle = fx.compile("three-stop", None).unwrap();
    let mut stop_engine = Engine::start(
        Store::open(&db).unwrap(),
        stop_bundle,
        "3-stage stop",
        Some(repo),
    )
    .unwrap();
    let stop_id = stop_engine.run_id.clone();
    stop_engine.drive().unwrap();
    let stop_state = brokkr_core::fold(&Store::open(&db).unwrap().load(&stop_id).unwrap()).unwrap();
    assert_eq!(stop_state.run.status(), Status::Stopped);
    assert_eq!(stop_state.phase.as_deref(), Some("stop"));
    assert_eq!(stop_state.visits.get("spec__review").copied(), Some(1));
    assert_eq!(stop_state.visits.get("code__code").copied(), Some(1));
    assert_eq!(stop_state.visits.get("ship__ship").copied(), None);
}

#[test]
fn stage_joint_outline_mismatch_refuses_at_compile_time() {
    let fx = ChainFixture::new();
    fx.add_agent_stage(
        "producer",
        "draft",
        Some(json!({"endings": {"done": {"outputs": ["plan_doc"]}}})),
    );
    fx.add_agent_stage(
        "consumer",
        "implement",
        Some(json!({"needs": ["plan_doc", "api_spec"], "endings": {"done": {"outputs": ["bin"]}}})),
    );
    fx.add_chain(
        "mismatch",
        json!({
            "name": "mismatch",
            "stages": [
                {"id": "plan", "recipe": "producer"},
                {"id": "build", "recipe": "consumer"}
            ]
        }),
    );

    let err = fx.compile("mismatch", None).unwrap_err();
    match err {
        CompileError::Chain(err) => match *err {
            ChainError::UnsatisfiedStageNeeds(mismatch) => {
                assert_eq!(mismatch.from_stage, "plan");
                assert_eq!(mismatch.from_ending, "done");
                assert_eq!(mismatch.to_stage, "build");
                assert_eq!(mismatch.missing, vec!["api_spec"]);
                assert_eq!(mismatch.produced, vec!["plan_doc"]);
            }
            other => panic!("expected UnsatisfiedStageNeeds, got {other:?}"),
        },
        other => panic!("expected Chain error, got {other:?}"),
    }
}

#[test]
fn nested_chain_in_chain_composes_and_enforces_outline_encapsulation() {
    let fx = ChainFixture::new();
    fx.add_agent_stage(
        "spec-stage",
        "spec",
        Some(json!({"needs": ["brief"], "endings": {"done": {"outputs": ["spec_doc"]}}})),
    );
    fx.add_agent_stage(
        "plan-stage",
        "plan",
        Some(json!({"needs": ["spec_doc"], "endings": {"done": {"outputs": ["plan_doc"]}}})),
    );
    fx.add_agent_stage(
        "build-stage",
        "implement",
        Some(json!({"needs": ["plan_doc"], "endings": {"done": {"outputs": ["artifact"]}}})),
    );
    fx.add_agent_stage(
        "leaky-consumer",
        "implement",
        Some(json!({"needs": ["spec_doc"], "endings": {"done": {"outputs": ["artifact"]}}})),
    );

    fx.add_chain(
        "prep-chain",
        json!({
            "name": "prep-chain",
            "outline": {
                "needs": ["brief"],
                "endings": {"done": {"outputs": ["plan_doc"]}, "stop": {}}
            },
            "stages": [
                {"id": "spec", "recipe": "spec-stage"},
                {"id": "plan", "recipe": "plan-stage"}
            ]
        }),
    );
    fx.add_chain(
        "outer-ok",
        json!({
            "name": "outer-ok",
            "stages": [
                {"id": "prep", "recipe": "prep-chain"},
                {"id": "build", "recipe": "build-stage"}
            ]
        }),
    );
    fx.add_chain(
        "outer-encapsulation-break",
        json!({
            "name": "outer-encapsulation-break",
            "stages": [
                {"id": "prep", "recipe": "prep-chain"},
                {"id": "build", "recipe": "leaky-consumer"}
            ]
        }),
    );
    fx.add_chain(
        "bogus-output-claim",
        json!({
            "name": "bogus-output-claim",
            "outline": {
                "needs": ["brief"],
                "endings": {"done": {"outputs": ["phantom"]}}
            },
            "stages": [
                {"id": "spec", "recipe": "spec-stage"},
                {"id": "plan", "recipe": "plan-stage"}
            ]
        }),
    );

    let outer = fx.compile("outer-ok", None).expect("nested chain compiles");
    assert_eq!(outer.machine.initial, "prep__spec__spec");
    assert_eq!(
        outer.protected_phases,
        vec!["prep__spec__review", "prep__plan__review", "build__review"]
    );
    assert_eq!(outer.outline.needs, vec!["brief"]);
    assert_eq!(
        outer.outline.endings["done"].outputs,
        vec!["plan_doc", "artifact"]
    );

    assert!(matches!(
        fx.compile("outer-encapsulation-break", None).unwrap_err(),
        CompileError::Chain(e) if matches!(*e, ChainError::UnsatisfiedStageNeeds(_))
    ));
    assert!(matches!(
        fx.compile("bogus-output-claim", None).unwrap_err(),
        CompileError::Chain(e) if matches!(&*e, ChainError::UndeclaredChainOutput { output, .. } if output == "phantom")
    ));
}

#[test]
fn cycle_duplicate_stage_unknown_recipe_and_bad_schema_refuse() {
    let fx = ChainFixture::new();
    fx.add_agent_stage("s1", "draft", None);
    fx.add_chain(
        "cyc-a",
        json!({
            "name": "cyc-a",
            "stages": [
                {"id": "first", "recipe": "s1"},
                {"id": "loop", "recipe": "cyc-b"}
            ]
        }),
    );
    fx.add_chain(
        "cyc-b",
        json!({
            "name": "cyc-b",
            "stages": [
                {"id": "first", "recipe": "s1"},
                {"id": "back", "recipe": "cyc-a"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("cyc-a", None).unwrap_err(),
        CompileError::Chain(e) if matches!(*e, ChainError::Cycle { .. })
    ));

    fx.add_chain(
        "dup-id",
        json!({
            "name": "dup-id",
            "stages": [
                {"id": "same", "recipe": "s1"},
                {"id": "same", "recipe": "s1"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("dup-id", None).unwrap_err(),
        CompileError::Chain(e) if matches!(&*e, ChainError::DuplicateStageId { id, .. } if id == "same")
    ));

    fx.add_chain(
        "missing-stage",
        json!({
            "name": "missing-stage",
            "stages": [
                {"id": "first", "recipe": "s1"},
                {"id": "second", "recipe": "does-not-exist"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("missing-stage", None).unwrap_err(),
        CompileError::Chain(e) if matches!(&*e, ChainError::UnknownStageRecipe { recipe, .. } if recipe == "does-not-exist")
    ));

    fx.add_chain(
        "one-stage",
        json!({
            "name": "one-stage",
            "stages": [{"id": "only", "recipe": "s1"}]
        }),
    );
    assert!(matches!(
        fx.compile("one-stage", None).unwrap_err(),
        CompileError::Chain(e) if matches!(*e, ChainError::TooFewStages { count: 1, .. })
    ));

    fx.add_chain(
        "mixed-policy",
        json!({
            "name": "mixed-policy",
            "policy": "policy.json",
            "stages": [
                {"id": "a", "recipe": "s1"},
                {"id": "b", "recipe": "s1"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("mixed-policy", None).unwrap_err(),
        CompileError::Chain(e) if matches!(*e, ChainError::ParseChainDoc { .. })
    ));
}

#[test]
fn unknown_ending_stop_continuation_and_final_continue_on_refuse() {
    let fx = ChainFixture::new();
    fx.add_agent_stage("s1", "draft", None);
    fx.add_agent_stage("s2", "implement", None);

    fx.add_chain(
        "bad-ending",
        json!({
            "name": "bad-ending",
            "stages": [
                {"id": "plan", "recipe": "s1", "continue_on": "approved"},
                {"id": "build", "recipe": "s2"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("bad-ending", None).unwrap_err(),
        CompileError::Chain(e) if matches!(&*e, ChainError::UnknownStageEnding { ending, .. } if ending == "approved")
    ));

    fx.add_chain(
        "continue-stop",
        json!({
            "name": "continue-stop",
            "stages": [
                {"id": "plan", "recipe": "s1", "continue_on": "stop"},
                {"id": "build", "recipe": "s2"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("continue-stop", None).unwrap_err(),
        CompileError::Chain(e) if matches!(*e, ChainError::ContinueOnStop { .. })
    ));

    fx.add_chain(
        "final-continue",
        json!({
            "name": "final-continue",
            "stages": [
                {"id": "plan", "recipe": "s1"},
                {"id": "build", "recipe": "s2", "continue_on": "done"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("final-continue", None).unwrap_err(),
        CompileError::Chain(e) if matches!(*e, ChainError::FinalStageContinueOn { .. })
    ));

    fx.add_agent_stage(
        "bad-standalone-outline",
        "draft",
        Some(json!({"endings": {"done": {}, "phantom": {}}})),
    );
    assert!(matches!(
        fx.compile("bad-standalone-outline", None).unwrap_err(),
        CompileError::Chain(e) if matches!(&*e, ChainError::UnknownOutlineEnding { ending, .. } if ending == "phantom")
    ));
}

#[test]
fn custom_non_done_continuation_ending_preserves_uncontinued_terminals() {
    let fx = ChainFixture::new();
    let custom_dir = fx.path("recipes/custom-stage");
    std::fs::create_dir_all(&custom_dir).unwrap();
    write_json(
        &custom_dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["draft", "review", "approved", "rejected", "stop"],
            "initial": "draft",
            "terminal": ["approved", "rejected", "stop"],
            "rules": [
                {"id": "D-OK", "from": "draft", "result": "complete", "next": "review", "reason": "review"},
                {"id": "R-APP", "from": "review", "result": "clean", "next": "approved", "reason": "approved"},
                {"id": "R-REJ", "from": "review", "result": "residual", "next": "rejected", "reason": "rejected"},
                {"id": "R-HOLD", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "hold"}
            ]
        }),
    );
    write_json(
        &custom_dir.join("bundle.json"),
        &json!({
            "name": "custom-stage",
            "policy": "policy.json",
            "protected_phase": "review",
            "outline": {
                "endings": {
                    "approved": {"outputs": ["spec_ok"]},
                    "rejected": {"outputs": ["rejection_note"]},
                    "stop": {}
                }
            },
            "seats": {
                "draft": {"class": "work", "results": ["complete"], "agent": "worker"},
                "review": {"class": "gate", "results": ["clean", "residual", "security-hold"], "agent": "reviewer"}
            }
        }),
    );
    fx.add_agent_stage(
        "after-custom",
        "implement",
        Some(json!({"needs": ["spec_ok"], "endings": {"done": {"outputs": ["bin"]}}})),
    );
    fx.add_chain(
        "custom-ending-chain",
        json!({
            "name": "custom-ending-chain",
            "stages": [
                {"id": "gate", "recipe": "custom-stage", "continue_on": "approved"},
                {"id": "build", "recipe": "after-custom"}
            ]
        }),
    );
    let compiled = fx.compile("custom-ending-chain", None).unwrap();
    assert!(compiled
        .machine
        .terminal
        .contains(&"gate__rejected".to_string()));
    assert!(compiled.machine.terminal.contains(&"done".to_string()));
    assert_eq!(
        compiled.outline.endings["gate__rejected"].outputs,
        vec!["rejection_note"]
    );
}

#[test]
fn stage_crew_binding_top_override_and_protected_gate_invariant() {
    let fx = ChainFixture::new();
    seed_crewed_stages(&fx, "crewed-chain");
    write_json(
        &fx.path("crews/provisional-gate.json"),
        &json!({
            "name": "provisional-gate",
            "seats": {
                "review": {"models": ["flash"], "efforts": {"flash": "high"}}
            }
        }),
    );
    fx.add_chain(
        "bad-gate-chain",
        json!({
            "name": "bad-gate-chain",
            "stages": [
                {"id": "plan", "recipe": "s1", "crew": "provisional-gate"},
                {"id": "build", "recipe": "s2"}
            ]
        }),
    );

    let top_req = CrewRequest::from_cli(
        None,
        &["build__implement=models=sonnet,effort=high".to_string()],
    )
    .unwrap()
    .unwrap();
    let bundle = fx.compile("crewed-chain", Some(&top_req)).unwrap();

    let chain_rec: ChainManifestRecord =
        serde_json::from_value(bundle.manifest["chain"].clone()).unwrap();
    assert_eq!(chain_rec.stages[0].crew_name.as_deref(), Some("stage-crew"));
    assert!(chain_rec.stages[0].crew_digest.is_some());
    assert_eq!(
        chain_rec.stages[1].crew_name.as_deref(),
        Some("implement=sonnet")
    );
    assert!(chain_rec.stages[1].crew_digest.is_some());
    assert!(bundle.manifest.get("crew").is_some());
    assert!(bundle.manifest["crew"]["bindings"]
        .get("build__implement")
        .is_some());

    assert!(matches!(
        fx.compile("bad-gate-chain", None).unwrap_err(),
        CompileError::Provisional(_)
    ));

    let bad_req = CrewRequest::from_cli(None, &["draft=models=sonnet,effort=high".to_string()])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("crewed-chain", Some(&bad_req)).unwrap_err(),
        CompileError::Crew(CrewError::UnknownSeats { .. })
    ));
}

fn seed_crewed_stages(fx: &ChainFixture, chain_name: &str) {
    fx.add_agent_stage("s1", "draft", None);
    fx.add_agent_stage("s2", "implement", None);
    write_json(
        &fx.path("crews/stage-crew.json"),
        &json!({
            "name": "stage-crew",
            "seats": {
                "draft": {"models": ["sonnet"], "efforts": {"sonnet": "medium"}}
            }
        }),
    );
    fx.add_chain(
        chain_name,
        json!({
            "name": chain_name,
            "stages": [
                {"id": "plan", "recipe": "s1", "crew": "stage-crew"},
                {"id": "build", "recipe": "s2"}
            ]
        }),
    );
}

#[test]
fn resume_refuses_stage_recipe_and_stage_crew_drift() {
    let fx = ChainFixture::new();
    seed_crewed_stages(&fx, "drift-chain");

    let repo = fx.path("repo");
    init_git_repo(&repo);
    let db = fx.path("state/journal.db");
    let original = fx.compile("drift-chain", None).unwrap();
    let original_digest = original.manifest_digest();
    let started = Engine::start(
        Store::open(&db).unwrap(),
        original,
        "drift test",
        Some(repo.clone()),
    )
    .unwrap();
    let run_id = started.run_id.clone();
    drop(started);

    let s1_bundle_path = fx.path("recipes/s1/bundle.json");
    let orig_s1_bytes = std::fs::read(&s1_bundle_path).unwrap();
    let mut s1_doc: Value = serde_json::from_slice(&orig_s1_bytes).unwrap();
    s1_doc["description"] = json!("mutated after start");
    write_json(&s1_bundle_path, &s1_doc);
    let mutated_recipe_bundle = fx.compile("drift-chain", None).unwrap();
    let err = Engine::resume(
        Store::open(&db).unwrap(),
        mutated_recipe_bundle,
        &run_id,
        Some(repo.clone()),
    )
    .err()
    .expect("recipe drift must refuse");
    match err {
        EngineError::ManifestMismatch { detail, .. } => {
            assert!(
                detail.contains("stage 'plan'") && detail.contains("base recipe"),
                "unexpected detail: {detail}"
            );
        }
        other => panic!("expected ManifestMismatch, got {other:?}"),
    }
    std::fs::write(&s1_bundle_path, &orig_s1_bytes).unwrap();

    let crew_path = fx.path("crews/stage-crew.json");
    let orig_crew_bytes = std::fs::read(&crew_path).unwrap();
    write_json(
        &crew_path,
        &json!({
            "name": "stage-crew",
            "seats": {
                "draft": {"models": ["sonnet"], "efforts": {"sonnet": "high"}}
            }
        }),
    );
    let mutated_crew_bundle = fx.compile("drift-chain", None).unwrap();
    let err = Engine::resume(
        Store::open(&db).unwrap(),
        mutated_crew_bundle,
        &run_id,
        Some(repo.clone()),
    )
    .err()
    .expect("crew drift must refuse");
    match err {
        EngineError::ManifestMismatch { detail, .. } => {
            assert!(
                detail.contains("stage 'plan'") && detail.contains("bound crew"),
                "unexpected detail: {detail}"
            );
        }
        other => panic!("expected ManifestMismatch, got {other:?}"),
    }
    std::fs::write(&crew_path, &orig_crew_bytes).unwrap();

    let restored = fx.compile("drift-chain", None).unwrap();
    assert_eq!(restored.manifest_digest(), original_digest);
    Engine::resume(Store::open(&db).unwrap(), restored, &run_id, Some(repo))
        .expect("restored chain resumes cleanly");
}

#[test]
fn non_chain_baseline_manifest_and_digest_remain_byte_identical() {
    let ws = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let schema_text =
        std::fs::read_to_string(ws.join("contracts/run-manifest.v14.schema.json")).unwrap();
    let schema: Value = serde_json::from_str(&schema_text).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();

    // Pinned pre-Slice-2 (`b0d6f05a9b`) golden manifest digest and canonical JSON
    // on a self-contained deterministic standalone recipe fixture.
    const GOLDEN_PRE_SLICE2_DIGEST: &str =
        "52b19b25d3b2791b54d5f6c8026f437c4ca5d00fe198bea27b6a581aa1ecc4c4";
    const GOLDEN_PRE_SLICE2_CANONICAL: &str = r#"{"bundle_name":"golden-standalone","capabilities":{"definitions":{},"dialects":{},"grants":{},"realm":"<unmapped>","sites":{"review":{"asks":{},"candidates":[{"held":{},"model_pins":{"read":[]},"native":{"inventory":"unmeasured","reason":"no adapter declares provider 'exec'"},"not_held":{},"notices":[],"provider":"exec"}],"office":"review","subtracted":[]},"work":{"asks":{},"candidates":[{"held":{},"model_pins":{"read":[]},"native":{"inventory":"unmeasured","reason":"no adapter declares provider 'exec'"},"not_held":{},"notices":[],"provider":"exec"}],"office":"work","subtracted":[]}}},"database_schema":1,"driver_protocol":1,"engine":"0.18.0","event_schema":1,"files":{"bundle.json":"ce4112af72980a3e9edbb8488286b46ffd0f203462c6bca08caa75662840dc98","policy.json":"6bf9dc95236e9ca932f38a0d081264729c695010b73881293405e9525d56f32d","roles/review.md":"c63f564fc0fa10863e13c094c10255866edc675e04ed0046555ec30740a49e49","roles/work.md":"20ae93e096f81486b8c0f9cf63d1bcdcd3ee67895720a41bbf82ec7272c4b2c7"}}"#;

    let tmp = tempfile::tempdir().unwrap();
    let fixture = tmp.path().join("golden");
    std::fs::create_dir_all(fixture.join("roles")).unwrap();
    std::fs::write(fixture.join("roles/work.md"), "# Work\nDo the work.\n").unwrap();
    std::fs::write(
        fixture.join("roles/review.md"),
        "# Review\nReview the work.\n",
    )
    .unwrap();
    std::fs::write(fixture.join("policy.json"), "{\n  \"schema\": \"forge.phase-machine/v2\",\n  \"phases\": [\n    \"work\",\n    \"review\",\n    \"done\",\n    \"stop\"\n  ],\n  \"initial\": \"work\",\n  \"terminal\": [\n    \"done\",\n    \"stop\"\n  ],\n  \"rules\": [\n    {\n      \"id\": \"W-OK\",\n      \"from\": \"work\",\n      \"result\": \"complete\",\n      \"next\": \"review\",\n      \"reason\": \"review\"\n    },\n    {\n      \"id\": \"R-OK\",\n      \"from\": \"review\",\n      \"result\": \"clean\",\n      \"next\": \"done\",\n      \"reason\": \"done\"\n    },\n    {\n      \"id\": \"R-BAD\",\n      \"from\": \"review\",\n      \"result\": \"fail\",\n      \"next\": \"stop\",\n      \"severity\": \"hard\",\n      \"reason\": \"stop\"\n    }\n  ]\n}\n").unwrap();
    std::fs::write(fixture.join("bundle.json"), "{\n  \"name\": \"golden-standalone\",\n  \"policy\": \"policy.json\",\n  \"seats\": {\n    \"work\": {\n      \"class\": \"work\",\n      \"role\": \"roles/work.md\",\n      \"driver\": {\n        \"command\": [\n          \"{brokkr}\",\n          \"driver\",\n          \"exec\",\n          \"--\",\n          \"sh\",\n          \"-c\",\n          \"true\"\n        ]\n      },\n      \"results\": [\n        \"complete\"\n      ],\n      \"limits\": {\n        \"max_attempts\": 1,\n        \"timeout_seconds\": 60\n      }\n    },\n    \"review\": {\n      \"class\": \"work\",\n      \"role\": \"roles/review.md\",\n      \"driver\": {\n        \"command\": [\n          \"{brokkr}\",\n          \"driver\",\n          \"exec\",\n          \"--\",\n          \"sh\",\n          \"-c\",\n          \"true\"\n        ]\n      },\n      \"results\": [\n        \"clean\",\n        \"fail\"\n      ],\n      \"limits\": {\n        \"max_attempts\": 1,\n        \"timeout_seconds\": 60\n      }\n    }\n  }\n}\n").unwrap();
    let empty_agents = tmp.path().join("agents");
    let empty_adapters = tmp.path().join("adapters");
    std::fs::create_dir_all(&empty_agents).unwrap();
    std::fs::create_dir_all(&empty_adapters).unwrap();

    let golden = Bundle::compile_with(&fixture, &empty_agents, &empty_adapters).unwrap();
    assert!(golden.manifest.get("chain").is_none());
    assert!(golden.manifest.get("crew").is_none());
    assert_eq!(golden.manifest_digest(), GOLDEN_PRE_SLICE2_DIGEST);
    assert_eq!(
        brokkr_core::canonical::to_bytes(&golden.manifest),
        GOLDEN_PRE_SLICE2_CANONICAL.as_bytes()
    );
    assert!(validator.is_valid(&golden.manifest));

    let agents = ws.join("agents");
    let adapters = ws.join("adapters");
    for recipe in ["recipes/self", "recipes/verify"] {
        let dir = ws.join(recipe);
        let first = Bundle::compile_with(&dir, &agents, &adapters).unwrap();
        let second = Bundle::compile_with(&dir, &agents, &adapters).unwrap();
        assert!(first.manifest.get("chain").is_none());
        assert!(first.manifest.get("crew").is_none());
        assert_eq!(first.manifest_digest(), second.manifest_digest());
        assert_eq!(
            brokkr_core::canonical::to_bytes(&first.manifest),
            brokkr_core::canonical::to_bytes(&second.manifest)
        );
        assert!(
            validator.is_valid(&first.manifest),
            "{recipe} manifest must remain run-manifest/v14 valid"
        );
    }
}

fn toggle_review_cmd(flag: &Path) -> Vec<String> {
    let script = format!(
        "import json,os,sys\n\
         sys.stdin.readline()\n\
         print(json.dumps({{'proto':'forge-driver/v1','msg_id':'cap','type':'capabilities','driver':'test','version':'1','supports':[]}}), flush=True)\n\
         s = json.loads(sys.stdin.readline())\n\
         eid, aid = s['effect_id'], s['attempt_id']\n\
         res = 'clean' if os.path.exists({flag:?}) else 'residual'\n\
         open({flag:?}, 'w').close()\n\
         print(json.dumps({{'proto':'forge-driver/v1','msg_id':'accepted','type':'accepted','effect_id':eid,'attempt_id':aid,'session_ref':None}}), flush=True)\n\
         print(json.dumps({{'proto':'forge-driver/v1','msg_id':'result','type':'result','effect_id':eid,'attempt_id':aid,'status':'succeeded','result':{{'result':res}},'error':None}}), flush=True)\n\
         sys.stdin.readline()\n",
        flag = flag.to_string_lossy()
    );
    vec!["python3".into(), "-c".into(), script]
}

fn hire_scripted(fx: &ChainFixture, offices: &[(&str, &Vec<String>, bool)]) {
    for (name, cmd, trusted) in offices {
        let refs: Vec<&str> = cmd.iter().map(String::as_str).collect();
        crate::office::hire(fx.root.path(), name, &refs, None);
        if *trusted {
            let p = fx.path(&format!("adapters/{name}.json"));
            let mut a: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            a["trust_tier"] = json!("trusted");
            a["judges"] = json!([name]);
            write_json(&p, &a);
        }
    }
}

#[test]
fn standalone_double_underscore_phase_cannot_bypass_protected_review_via_enter() {
    use brokkr_runtime::bundle::entry::{admit, EntryRefusal};

    let fx = ChainFixture::new();
    let dir = fx.path("recipes/standalone-dunder");
    std::fs::create_dir_all(&dir).unwrap();
    write_json(
        &dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["implement", "review", "qa__check", "done", "stop"],
            "initial": "implement",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "I-OK", "from": "implement", "result": "complete", "next": "review", "reason": "to review"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "qa__check", "reason": "to qa"},
                {"id": "R-BAD", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "Q-OK", "from": "qa__check", "result": "clean", "next": "done", "reason": "done"},
                {"id": "Q-BAD", "from": "qa__check", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "stop"}
            ]
        }),
    );
    write_json(
        &dir.join("bundle.json"),
        &json!({
            "name": "standalone-dunder",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "implement": {"class": "work", "results": ["complete"], "agent": "worker"},
                "review": {"class": "gate", "results": ["clean", "security-hold"], "agent": "reviewer"},
                "qa__check": {"class": "gate", "results": ["clean", "security-hold"], "agent": "reviewer"}
            }
        }),
    );

    let bundle = fx
        .compile("standalone-dunder", None)
        .expect("standalone compiles");
    let err = admit(&bundle, "qa__check").expect_err("entering qa__check must not bypass review");
    assert_eq!(
        *err.refusal,
        EntryRefusal::AvoidsProtected {
            protected: "review".into(),
            terminal: "done".into(),
        }
    );
}

#[test]
fn standalone_double_underscore_protected_review_still_enforces_candidate_hold() {
    let fx = ChainFixture::new();
    let dir = fx.path("recipes/dunder-hold");
    std::fs::create_dir_all(&dir).unwrap();
    let hold_flag = fx.path("hold_seen");
    let impl_cmd = crate::office::answering(
        &format!(
            "if [ -f \"{0}\" ]; then echo drift >> README.md; fi",
            hold_flag.display()
        ),
        "complete",
    );
    let verify_cmd = crate::office::answering(":", "pass");
    let rev_cmd = toggle_review_cmd(&hold_flag);
    hire_scripted(
        &fx,
        &[
            ("dh-impl", &impl_cmd, false),
            ("dh-ver", &verify_cmd, true),
            ("dh-rev", &rev_cmd, true),
        ],
    );
    write_json(
        &dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["implement", "verify", "gate__review", "done", "stop"],
            "initial": "implement",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "I-V2", "from": "implement", "result": "complete", "when": {"visits_implement_gte": 2}, "next": "gate__review", "reason": "shortcut"},
                {"id": "I-OK", "from": "implement", "result": "complete", "next": "verify", "reason": "verify"},
                {"id": "V-OK", "from": "verify", "result": "pass", "next": "gate__review", "reason": "review"},
                {"id": "V-BAD", "from": "verify", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "R-OK", "from": "gate__review", "result": "clean", "next": "done", "reason": "done"},
                {"id": "R-RES", "from": "gate__review", "result": "residual", "next": "implement", "reason": "rework"},
                {"id": "R-BAD", "from": "gate__review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}
            ]
        }),
    );
    write_json(
        &dir.join("bundle.json"),
        &json!({
            "name": "dunder-hold",
            "policy": "policy.json",
            "protected_phase": "gate__review",
            "seats": {
                "implement": {"class": "work", "results": ["complete"], "agent": "dh-impl"},
                "verify": {"class": "gate", "results": ["pass", "fail"], "agent": "dh-ver"},
                "gate__review": {"class": "gate", "results": ["clean", "residual", "fail"], "agent": "dh-rev"}
            }
        }),
    );
    let bundle = fx.compile("dunder-hold", None).unwrap();
    let repo = fx.path("repo-hold");
    init_git_repo(&repo);
    let db = fx.path("hold.db");
    let mut engine = Engine::start(Store::open(&db).unwrap(), bundle, "hold", Some(repo)).unwrap();
    let state = engine.drive().unwrap().state;
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    assert_eq!(state.phase.as_deref(), Some("gate__review"));
    assert!(
        state
            .run
            .park_reason()
            .is_some_and(|r| r.as_str().contains("verified HEAD/tree")),
        "expected verified-candidate hold park, got {:?}",
        state.run.park_reason()
    );
}

#[test]
fn standalone_custom_double_underscore_offices_are_not_misclassified_as_verify_or_ship() {
    let fx = ChainFixture::new();
    let verify_cmd = crate::office::answering(":", "pass");
    hire_scripted(&fx, &[("dh-ver", &verify_cmd, true)]);
    let capture_path = fx.path("custom_ship_context.json");
    let custom_ship_cmd = crate::office::answering(
        &format!(
            "echo dirty >> README.md && START=\"$start\" python3 -c 'import os,json; \
             d=json.loads(os.environ[\"START\"])[\"input\"]; open(\"{}\",\"w\").write(json.dumps(d[\"context\"]))'",
            capture_path.display()
        ),
        "shipped",
    );
    let clean_rev_cmd = crate::office::answering(":", "clean");
    hire_scripted(
        &fx,
        &[
            ("co-cver", &verify_cmd, false),
            ("co-rev", &clean_rev_cmd, true),
            ("co-cship", &custom_ship_cmd, false),
        ],
    );
    let dir2 = fx.path("recipes/custom-offices");
    std::fs::create_dir_all(&dir2).unwrap();
    write_json(
        &dir2.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["custom__verify", "verify", "review", "custom__ship", "done", "stop"],
            "initial": "custom__verify",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "CV-OK", "from": "custom__verify", "result": "pass", "next": "verify", "reason": "next"},
                {"id": "V-OK", "from": "verify", "result": "pass", "next": "review", "reason": "review"},
                {"id": "V-BAD", "from": "verify", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "custom__ship", "reason": "custom ship"},
                {"id": "R-BAD", "from": "review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "CS-OK", "from": "custom__ship", "result": "shipped", "next": "done", "reason": "done"}
            ]
        }),
    );
    write_json(
        &dir2.join("bundle.json"),
        &json!({
            "name": "custom-offices",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "custom__verify": {"class": "work", "results": ["pass"], "agent": "co-cver"},
                "verify": {"class": "gate", "results": ["pass", "fail"], "agent": "dh-ver"},
                "review": {"class": "gate", "results": ["clean", "fail"], "agent": "co-rev"},
                "custom__ship": {"class": "work", "results": ["shipped"], "agent": "co-cship"}
            }
        }),
    );
    let bundle2 = fx.compile("custom-offices", None).unwrap();
    let repo2 = fx.path("repo-custom");
    init_git_repo(&repo2);
    let db2 = fx.path("custom.db");
    let mut engine2 =
        Engine::start(Store::open(&db2).unwrap(), bundle2, "custom", Some(repo2)).unwrap();
    let state2 = engine2.drive().unwrap().state;
    assert_eq!(state2.run.status(), Status::Completed);
    let cver_res = state2.phase_results.get("custom__verify").unwrap();
    assert!(
        cver_res
            .inputs
            .as_ref()
            .and_then(|m| m.get("verified_candidate"))
            .is_none(),
        "custom__verify must not bind verified_candidate"
    );
    let ctx: Value =
        serde_json::from_str(&std::fs::read_to_string(&capture_path).unwrap()).unwrap();
    assert!(
        ctx.get("journal").is_none(),
        "standalone custom__ship must not receive context.journal: {ctx}"
    );
}

#[test]
fn chain_stage_local_helper_script_drift_refuses_dispatch() {
    use std::os::unix::fs::PermissionsExt;

    let fx = ChainFixture::new();
    let s1 = fx.path("recipes/helper-s1");
    std::fs::create_dir_all(s1.join("scripts")).unwrap();
    std::fs::create_dir_all(s1.join("roles")).unwrap();
    std::fs::write(s1.join("roles/work.md"), "# Work\n").unwrap();
    std::fs::write(s1.join("roles/review.md"), "# Review\n").unwrap();
    std::fs::write(s1.join("scripts/helper.sh"), "RESULT=complete\n").unwrap();
    let check_script = s1.join("scripts/check.sh");
    std::fs::write(
        &check_script,
        "#!/bin/sh\n. \"$(dirname \"$0\")/helper.sh\"\n\
         cat >/dev/null\n\
         printf '{\"result\":\"%s\"}\\n' \"$RESULT\" > \"$BROKKR_RESULT_PATH\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&check_script, std::fs::Permissions::from_mode(0o755)).unwrap();
    write_json(&s1.join("policy.json"), &ChainFixture::stage_policy("work"));
    write_json(
        &s1.join("bundle.json"),
        &json!({
            "name": "helper-s1",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "work": {
                    "class": "work",
                    "role": "roles/work.md",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "./scripts/check.sh"]},
                    "results": ["complete", "broken"],
                    "limits": {"max_attempts": 1, "timeout_seconds": 30}
                },
                "review": {
                    "class": "work",
                    "role": "roles/review.md",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "-c", "printf '{\"result\":\"clean\"}' > \"$BROKKR_RESULT_PATH\""]},
                    "results": ["clean", "security-hold"],
                    "limits": {"max_attempts": 1, "timeout_seconds": 30}
                }
            }
        }),
    );
    fx.add_exec_stage("helper-s2", "build", "complete", "clean", None);
    fx.add_chain(
        "helper-chain",
        json!({
            "name": "helper-chain",
            "stages": [
                {"id": "first", "recipe": "helper-s1"},
                {"id": "second", "recipe": "helper-s2"}
            ]
        }),
    );

    let bundle = fx.compile("helper-chain", None).expect("chain compiles");
    std::fs::write(s1.join("scripts/helper.sh"), "RESULT=tampered\n").unwrap();

    let repo = fx.path("repo-helper");
    init_git_repo(&repo);
    let db = fx.path("helper.db");
    let mut engine = Engine::start(Store::open(&db).unwrap(), bundle, "drift", Some(repo)).unwrap();
    let state = engine.drive().unwrap().state;
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    let events = Store::open(&db).unwrap().load(&engine.run_id).unwrap();
    let failed = events
        .iter()
        .find(|e| e.event_type == brokkr_core::EventType::EffectFailed)
        .expect("mutated stage-local helper must refuse dispatch");
    let err_text = failed.payload["error"].as_str().unwrap_or("");
    assert!(
        err_text.contains("changed: scripts/helper.sh"),
        "expected layer drift naming helper.sh, got: {err_text}"
    );
}

#[test]
fn chain_stage_local_inline_role_passes_unchanged_and_refuses_when_modified() {
    let fx = ChainFixture::new();
    let s1 = fx.path("recipes/inline-role-s1");
    std::fs::create_dir_all(s1.join("roles")).unwrap();
    std::fs::write(s1.join("roles/worker.md"), "# Stage 1 Worker\n").unwrap();
    let reviewer_role = s1.join("roles/reviewer.md");
    std::fs::write(&reviewer_role, "# Stage 1 Reviewer\n").unwrap();
    write_json(&s1.join("policy.json"), &ChainFixture::stage_policy("work"));
    write_json(
        &s1.join("bundle.json"),
        &json!({
            "name": "inline-role-s1",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "work": {
                    "class": "work",
                    "role": "roles/worker.md",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "-c", "true"]},
                    "results": ["complete", "broken"],
                    "limits": {"max_attempts": 1, "timeout_seconds": 30}
                },
                "review": {
                    "class": "work",
                    "role": "roles/reviewer.md",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "-c", "true"]},
                    "results": ["clean", "security-hold"],
                    "limits": {"max_attempts": 1, "timeout_seconds": 30}
                }
            }
        }),
    );
    fx.add_exec_stage("inline-role-s2", "build", "complete", "clean", None);
    fx.add_chain(
        "inline-role-chain",
        json!({
            "name": "inline-role-chain",
            "stages": [
                {"id": "first", "recipe": "inline-role-s1"},
                {"id": "second", "recipe": "inline-role-s2"}
            ]
        }),
    );

    let bundle = fx
        .compile("inline-role-chain", None)
        .expect("chain compiles");
    assert_eq!(
        brokkr_runtime::bundle::charter_text(&bundle, &reviewer_role.canonicalize().unwrap())
            .expect("stage-local inline role resolves intact"),
        "# Stage 1 Reviewer\n"
    );
    let repo_ok = fx.path("repo-role-ok");
    init_git_repo(&repo_ok);
    let db_ok = fx.path("role-ok.db");
    Engine::start(
        Store::open(&db_ok).unwrap(),
        bundle.clone(),
        "role-ok",
        Some(repo_ok),
    )
    .expect("unchanged stage-local inline role must pass charters_intact on start");

    std::fs::write(&reviewer_role, "# Tampered Reviewer\n").unwrap();
    let repo_bad = fx.path("repo-role-bad");
    init_git_repo(&repo_bad);
    let db_bad = fx.path("role-bad.db");
    let err = Engine::start(
        Store::open(&db_bad).unwrap(),
        bundle,
        "role-bad",
        Some(repo_bad),
    )
    .err()
    .expect("modified stage-local inline role must refuse on start");
    let msg = err.to_string();
    assert!(
        msg.contains("roles/reviewer.md") && msg.contains("changed"),
        "expected charter drift error naming roles/reviewer.md, got: {msg}"
    );
}

fn write_triage_stage_named(
    fx: &ChainFixture,
    recipe_name: &str,
    with_intake: bool,
    triage_verdict: &str,
    triage_ctx_path: Option<&Path>,
    selected_marker: &Path,
) {
    let triage_body = match triage_ctx_path {
        Some(path) => format!(
            "START=\"$start\" python3 -c 'import os,json; \
             d=json.loads(os.environ[\"START\"])[\"input\"]; open(\"{}\",\"w\").write(json.dumps(d[\"context\"]))'",
            path.display()
        ),
        None => ":".to_string(),
    };
    let triage_cmd = crate::office::answering(&triage_body, triage_verdict);
    let intake_cmd = crate::office::answering(":", "framed");
    let chore_cmd = crate::office::answering(
        &format!("echo chore > \"{}\"", selected_marker.display()),
        "complete",
    );
    let feature_cmd = crate::office::answering(
        &format!("echo feature > \"{}\"", selected_marker.display()),
        "complete",
    );
    let rev_cmd = crate::office::answering(":", "clean");
    let (a_in, a_tr, a_ch, a_fe, a_rv) = (
        format!("{recipe_name}-intake"),
        format!("{recipe_name}-triage"),
        format!("{recipe_name}-chore"),
        format!("{recipe_name}-feature"),
        format!("{recipe_name}-rev"),
    );
    hire_scripted(
        fx,
        &[
            (&a_in, &intake_cmd, true),
            (&a_tr, &triage_cmd, true),
            (&a_ch, &chore_cmd, true),
            (&a_fe, &feature_cmd, true),
            (&a_rv, &rev_cmd, true),
        ],
    );
    let dir = fx.path(&format!("recipes/{recipe_name}"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut phases = if with_intake { vec!["intake"] } else { vec![] };
    phases.extend(["triage", "implement", "review", "done", "stop"]);
    let mut rules = if with_intake {
        vec![
            json!({"id": "IN-OK", "from": "intake", "result": "framed", "next": "triage", "reason": "triage"}),
        ]
    } else {
        vec![]
    };
    rules.extend([
        json!({"id": "T-CHORE", "from": "triage", "result": "chore", "next": "implement", "reason": "chore"}),
        json!({"id": "T-FEAT", "from": "triage", "result": "feature", "next": "implement", "reason": "feature"}),
        json!({"id": "T-ESC", "from": "triage", "result": "escalate", "next": "stop", "severity": "hard", "reason": "esc"}),
        json!({"id": "I-OK", "from": "implement", "result": "complete", "next": "review", "reason": "review"}),
        json!({"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"}),
        json!({"id": "R-BAD", "from": "review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}),
    ]);
    write_json(
        &dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": phases,
            "initial": phases[0],
            "terminal": ["done", "stop"],
            "rules": rules
        }),
    );
    let mut seats = json!({
        "triage": {"class": "gate", "results": ["chore", "feature", "escalate"], "agent": a_tr},
        "implement": {
            "results": ["complete"],
            "select": {
                "on": "strategy",
                "cases": {
                    "chore": {"class": "gate", "agent": a_ch},
                    "feature": {"class": "gate", "agent": a_fe},
                    "design": {"class": "gate", "agent": a_ch},
                    "engine": {"class": "gate", "agent": a_ch}
                }
            }
        },
        "review": {"class": "gate", "results": ["clean", "fail"], "agent": a_rv}
    });
    if with_intake {
        seats["intake"] = json!({"class": "gate", "results": ["framed"], "agent": a_in});
    }
    write_json(
        &dir.join("bundle.json"),
        &json!({
            "name": recipe_name,
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": seats
        }),
    );
}

fn write_triage_stage(fx: &ChainFixture, triage_ctx_path: &Path, selected_marker: &Path) {
    write_triage_stage_named(
        fx,
        "triage-s2",
        false,
        "feature",
        Some(triage_ctx_path),
        selected_marker,
    );
}

#[test]
fn chain_stage_triage_sets_strategy_for_select_and_stays_fresh_and_blind() {
    use brokkr_runtime::bundle::entry::{admit, EntryRefusal};

    let fx = ChainFixture::new();
    fx.add_exec_stage("prep-s1", "work", "complete", "clean", None);
    let triage_ctx_path = fx.path("stage2_triage_context.json");
    let selected_marker = fx.path("stage2_selected_feature.txt");
    write_triage_stage(&fx, &triage_ctx_path, &selected_marker);
    fx.add_chain(
        "triage-chain",
        json!({
            "name": "triage-chain",
            "stages": [
                {"id": "prep", "recipe": "prep-s1"},
                {"id": "build", "recipe": "triage-s2"}
            ]
        }),
    );

    let bundle = fx
        .compile("triage-chain", None)
        .expect("triage chain compiles");
    admit(&bundle, "build__triage").expect("entering chained triage stage must be admitted");
    admit(&bundle, "prep__review").expect(
        "entering stage before build__triage must not be blocked by build__implement select",
    );
    let need_strategy = admit(&bundle, "build__implement")
        .expect_err("entering select without triage must refuse with NeedsStrategy");
    assert!(matches!(
        *need_strategy.refusal,
        EntryRefusal::NeedsStrategy { ref seat, .. } if seat == "build__implement"
    ));

    let (state, _, _) = drive_in_fresh_repo(&fx, "triage", bundle);
    assert_eq!(state.run.status(), Status::Completed);
    assert_eq!(state.strategy.as_deref(), Some("feature"));
    assert_eq!(
        std::fs::read_to_string(&selected_marker).unwrap().trim(),
        "feature"
    );
    let ctx: Value =
        serde_json::from_str(&std::fs::read_to_string(&triage_ctx_path).unwrap()).unwrap();
    let obj = ctx.as_object().expect("triage context is an object");
    assert_eq!(
        obj.keys().cloned().collect::<Vec<_>>(),
        vec!["run_id".to_string()],
        "chained triage must stay fresh and blind: {ctx}"
    );
}

fn drive_in_fresh_repo(
    fx: &ChainFixture,
    label: &str,
    bundle: Bundle,
) -> (brokkr_core::RunState, std::path::PathBuf, String) {
    let repo = fx.path(&format!("repo-{label}"));
    init_git_repo(&repo);
    let db = fx.path(&format!("{label}.db"));
    let mut engine = Engine::start(Store::open(&db).unwrap(), bundle, label, Some(repo)).unwrap();
    let run_id = engine.run_id.clone();
    let state = engine.drive().unwrap().state;
    (state, db, run_id)
}

fn phase_entered_case(db: &Path, run_id: &str, phase: &str) -> Option<String> {
    Store::open(db)
        .unwrap()
        .load(run_id)
        .unwrap()
        .into_iter()
        .find(|ev| {
            ev.event_type == brokkr_core::EventType::PhaseEntered && ev.payload["phase"] == phase
        })
        .and_then(|ev| {
            ev.payload
                .get("case")
                .and_then(Value::as_str)
                .map(String::from)
        })
}

#[test]
fn chain_stage_ship_receives_context_journal() {
    // Part A: chain stage with `ship` receives context.journal.
    let fx = ChainFixture::new();
    fx.add_exec_stage("ship-s1", "work", "complete", "clean", None);

    let journal_capture = fx.path("stage2_ship_journal.txt");
    let work_cmd = crate::office::answering(":", "complete");
    let rev_cmd = crate::office::answering(":", "clean");
    let ship_cmd = crate::office::answering(
        &format!(
            "START=\"$start\" python3 -c 'import os,json; \
             d=json.loads(os.environ[\"START\"])[\"input\"]; open(\"{}\",\"w\").write(d[\"context\"].get(\"journal\",\"\"))'",
            journal_capture.display()
        ),
        "shipped",
    );
    hire_scripted(
        &fx,
        &[
            ("cs-work", &work_cmd, false),
            ("cs-rev", &rev_cmd, true),
            ("cs-ship", &ship_cmd, false),
        ],
    );
    let s2 = fx.path("recipes/ship-s2");
    std::fs::create_dir_all(&s2).unwrap();
    write_json(
        &s2.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["work", "review", "ship", "done", "stop"],
            "initial": "work",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "review"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "ship", "reason": "ship"},
                {"id": "R-BAD", "from": "review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "S-OK", "from": "ship", "result": "shipped", "next": "done", "reason": "done"}
            ]
        }),
    );
    write_json(
        &s2.join("bundle.json"),
        &json!({
            "name": "ship-s2",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "work": {"class": "work", "results": ["complete"], "agent": "cs-work"},
                "review": {"class": "gate", "results": ["clean", "fail"], "agent": "cs-rev"},
                "ship": {"class": "work", "results": ["shipped"], "agent": "cs-ship"}
            }
        }),
    );
    fx.add_chain(
        "ship-chain",
        json!({
            "name": "ship-chain",
            "stages": [
                {"id": "prep", "recipe": "ship-s1"},
                {"id": "deliver", "recipe": "ship-s2"}
            ]
        }),
    );
    let bundle = fx.compile("ship-chain", None).unwrap();
    let repo = fx.path("repo-ship");
    init_git_repo(&repo);
    let db = fx.path("ship.db");
    let mut engine = Engine::start(Store::open(&db).unwrap(), bundle, "ship", Some(repo)).unwrap();
    let state = engine.drive().unwrap().state;
    assert_eq!(state.run.status(), Status::Completed);
    let delivered_journal = std::fs::read_to_string(&journal_capture).unwrap();
    assert_eq!(
        PathBuf::from(delivered_journal),
        std::fs::canonicalize(&db).unwrap(),
        "chained ship phase must receive context.journal"
    );
}

#[test]
fn chain_stage_verify_and_protected_review_enforce_per_stage_candidate_hold() {
    let fx = ChainFixture::new();
    fx.add_exec_stage("ship-s1", "work", "complete", "clean", None);
    // Chain stage with `verify` -> protected `review` binds per-stage candidate hold.
    let vflag = fx.path("vchain_seen");
    let vimpl_cmd = crate::office::answering(
        &format!(
            "if [ -f \"{0}\" ]; then echo drift >> README.md; fi",
            vflag.display()
        ),
        "complete",
    );
    let ver_cmd = crate::office::answering(":", "pass");
    let vrev_cmd = toggle_review_cmd(&vflag);
    hire_scripted(
        &fx,
        &[
            ("cv-impl", &vimpl_cmd, false),
            ("cv-ver", &ver_cmd, true),
            ("cv-rev", &vrev_cmd, true),
        ],
    );
    let sv1 = fx.path("recipes/verify-s1");
    std::fs::create_dir_all(&sv1).unwrap();
    write_json(
        &sv1.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["implement", "verify", "review", "done", "stop"],
            "initial": "implement",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "I-V2", "from": "implement", "result": "complete", "when": {"visits_implement_gte": 2}, "next": "review", "reason": "shortcut"},
                {"id": "I-OK", "from": "implement", "result": "complete", "next": "verify", "reason": "verify"},
                {"id": "V-OK", "from": "verify", "result": "pass", "next": "review", "reason": "review"},
                {"id": "V-BAD", "from": "verify", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"},
                {"id": "R-RES", "from": "review", "result": "residual", "next": "implement", "reason": "rework"},
                {"id": "R-BAD", "from": "review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}
            ]
        }),
    );
    write_json(
        &sv1.join("bundle.json"),
        &json!({
            "name": "verify-s1",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "implement": {"class": "work", "results": ["complete"], "agent": "cv-impl"},
                "verify": {"class": "gate", "results": ["pass", "fail"], "agent": "cv-ver"},
                "review": {"class": "gate", "results": ["clean", "residual", "fail"], "agent": "cv-rev"}
            }
        }),
    );
    fx.add_chain(
        "verify-chain",
        json!({
            "name": "verify-chain",
            "stages": [
                {"id": "first", "recipe": "verify-s1"},
                {"id": "second", "recipe": "ship-s1"}
            ]
        }),
    );
    let vbundle = fx.compile("verify-chain", None).unwrap();
    let vrepo = fx.path("repo-vchain");
    init_git_repo(&vrepo);
    let vdb = fx.path("vchain.db");
    let mut vengine =
        Engine::start(Store::open(&vdb).unwrap(), vbundle, "vchain", Some(vrepo)).unwrap();
    let vstate = vengine.drive().unwrap().state;
    assert_eq!(vstate.run.status(), Status::AwaitingOperator);
    assert_eq!(vstate.phase.as_deref(), Some("first__review"));
    assert!(
        vstate
            .run
            .park_reason()
            .is_some_and(|r| r.as_str().contains("verified HEAD/tree")),
        "expected per-stage candidate hold park, got {:?}",
        vstate.run.park_reason()
    );
}

#[test]
fn nested_chain_with_uncontinued_terminals_compiles_both_orders_and_refuses_collisions() {
    use brokkr_core::policy::{Malformed, PolicyError};

    let fx = ChainFixture::new();
    let r1 = fx.path("recipes/r1-esc");
    std::fs::create_dir_all(&r1).unwrap();
    write_json(
        &r1.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["work", "review", "done", "escalate", "stop"],
            "initial": "work",
            "terminal": ["done", "escalate", "stop"],
            "rules": [
                {"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "review"},
                {"id": "R-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "done"},
                {"id": "R-RES", "from": "review", "result": "residual", "next": "escalate", "reason": "escalate"},
                {"id": "R-STOP", "from": "review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}
            ]
        }),
    );
    let w_cmd = crate::office::answering(":", "complete");
    let r_cmd = crate::office::answering(":", "clean");
    hire_scripted(&fx, &[("nc-w", &w_cmd, false), ("nc-r", &r_cmd, true)]);
    write_json(
        &r1.join("bundle.json"),
        &json!({
            "name": "r1-esc",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "work": {"class": "work", "results": ["complete"], "agent": "nc-w"},
                "review": {"class": "gate", "results": ["clean", "residual", "fail"], "agent": "nc-r"}
            }
        }),
    );
    fx.add_exec_stage("r2-plain", "build", "complete", "clean", None);
    fx.add_chain(
        "inner-esc",
        json!({
            "name": "inner-esc",
            "stages": [
                {"id": "x", "recipe": "r1-esc", "continue_on": "done"},
                {"id": "y", "recipe": "r2-plain"}
            ]
        }),
    );
    fx.add_chain(
        "outer-after",
        json!({
            "name": "outer-after",
            "stages": [
                {"id": "w", "recipe": "r1-esc", "continue_on": "done"},
                {"id": "z", "recipe": "inner-esc"}
            ]
        }),
    );
    fx.add_chain(
        "outer-before",
        json!({
            "name": "outer-before",
            "stages": [
                {"id": "z", "recipe": "inner-esc", "continue_on": "done"},
                {"id": "w", "recipe": "r1-esc"}
            ]
        }),
    );
    fx.add_chain(
        "outer-collide",
        json!({
            "name": "outer-collide",
            "stages": [
                {"id": "x", "recipe": "r1-esc", "continue_on": "done"},
                {"id": "z", "recipe": "inner-esc"}
            ]
        }),
    );

    let after = fx
        .compile("outer-after", None)
        .expect("outer=[w: r1, z: inner] must compile cleanly");
    assert!(after.machine.terminal.contains(&"w__escalate".to_string()));
    assert!(after.machine.terminal.contains(&"x__escalate".to_string()));

    let before = fx
        .compile("outer-before", None)
        .expect("outer=[z: inner, w: r1] must compile cleanly");
    assert!(before
        .machine
        .terminal
        .contains(&"z__x__escalate".to_string()));
    assert!(before.machine.terminal.contains(&"escalate".to_string()));

    let err = fx
        .compile("outer-collide", None)
        .expect_err("colliding x__escalate across outer stage x and final inner stage must refuse");
    assert!(
        matches!(
            err,
            CompileError::Policy(PolicyError::Malformed(Malformed::ChainTerminalCollision { ref terminal }))
                if terminal == "x__escalate"
        ),
        "expected ChainTerminalCollision('x__escalate'), got {err:?}"
    );
}

fn write_two_triage_stages(fx: &ChainFixture, triage_b_ctx_path: &Path, selected_marker: &Path) {
    let stage_a_marker = fx.path("stage_a_selected.txt");
    write_triage_stage_named(fx, "triage-stage-a", false, "chore", None, &stage_a_marker);
    write_triage_stage_named(
        fx,
        "intake-triage-stage-b",
        true,
        "feature",
        Some(triage_b_ctx_path),
        selected_marker,
    );
}

#[test]
fn chain_second_stage_triage_keeps_same_stage_intake_without_leaking_prior_stage_strategy() {
    let fx = ChainFixture::new();
    let triage_b_ctx_path = fx.path("stage_b_triage_context.json");
    let selected_marker = fx.path("stage_b_selected.txt");
    write_two_triage_stages(&fx, &triage_b_ctx_path, &selected_marker);

    fx.add_chain(
        "two-triage-chain",
        json!({
            "name": "two-triage-chain",
            "stages": [
                {"id": "a", "recipe": "triage-stage-a"},
                {"id": "b", "recipe": "intake-triage-stage-b"}
            ]
        }),
    );
    let bundle = fx
        .compile("two-triage-chain", None)
        .expect("two-stage triage chain compiles");
    let (state, _, _) = drive_in_fresh_repo(&fx, "two-triage", bundle);
    assert_eq!(state.run.status(), Status::Completed);
    assert_eq!(state.strategy.as_deref(), Some("feature"));
    assert_eq!(
        state.phase_strategies.get("a__triage").map(String::as_str),
        Some("chore")
    );
    assert_eq!(
        state.phase_strategies.get("b__triage").map(String::as_str),
        Some("feature")
    );
    let stage_b_selected = std::fs::read_to_string(&selected_marker).unwrap();
    assert_eq!(stage_b_selected.trim(), "feature");

    let ctx: Value =
        serde_json::from_str(&std::fs::read_to_string(&triage_b_ctx_path).unwrap()).unwrap();
    let obj = ctx.as_object().expect("b__triage context is an object");
    assert_eq!(
        obj.keys().cloned().collect::<Vec<_>>(),
        vec!["results".to_string(), "run_id".to_string()],
        "b__triage must omit last_decision, entry, and returned_from: {ctx}"
    );
    let results = obj["results"].as_object().expect("results object");
    assert_eq!(
        results.keys().cloned().collect::<Vec<_>>(),
        vec!["b__intake".to_string()],
        "b__triage must keep same-stage b__intake and omit stage a results: {ctx}"
    );
    assert!(
        results["b__intake"]
            .get("inputs")
            .and_then(|inputs| inputs.get("strategy"))
            .is_none(),
        "b__intake must not leak stage a's strategy into b__triage: {ctx}"
    );
}

fn setup_select_intake_chain(
    fx: &ChainFixture,
    chain_name: &str,
    with_default: bool,
    intake_marker: &Path,
    triage_b_ctx_path: Option<&Path>,
    stage_b_impl_marker: &Path,
) -> (String, Bundle) {
    let stage_a_marker = fx.path(&format!("{chain_name}_a_selected.txt"));
    write_triage_stage_named(
        fx,
        &format!("{chain_name}-a"),
        false,
        "chore",
        None,
        &stage_a_marker,
    );
    let stage_b_name = format!("{chain_name}-b");
    write_triage_stage_named(
        fx,
        &stage_b_name,
        true,
        "feature",
        triage_b_ctx_path,
        stage_b_impl_marker,
    );
    let (a_ch, a_def) = (
        format!("{stage_b_name}-in-chore"),
        format!("{stage_b_name}-in-default"),
    );
    let chore_cmd = crate::office::answering(
        &format!("echo chore > \"{}\"", intake_marker.display()),
        "framed",
    );
    let def_cmd = crate::office::answering(
        &format!("echo default > \"{}\"", intake_marker.display()),
        "framed",
    );
    hire_scripted(fx, &[(&a_ch, &chore_cmd, true), (&a_def, &def_cmd, true)]);
    let mut select = json!({
        "on": "strategy",
        "cases": {
            "chore": {"class": "gate", "agent": a_ch},
            "feature": {"class": "gate", "agent": a_ch},
            "design": {"class": "gate", "agent": a_ch},
            "engine": {"class": "gate", "agent": a_ch}
        }
    });
    if with_default {
        select["default"] = json!({"class": "gate", "agent": a_def});
    }
    let b_bundle_path = fx.path(&format!("recipes/{stage_b_name}/bundle.json"));
    let mut b_bundle: Value =
        serde_json::from_str(&std::fs::read_to_string(&b_bundle_path).unwrap()).unwrap();
    b_bundle["seats"]["intake"] = json!({"results": ["framed"], "select": select});
    write_json(&b_bundle_path, &b_bundle);

    fx.add_chain(
        chain_name,
        json!({
            "name": chain_name,
            "stages": [
                {"id": "a", "recipe": format!("{chain_name}-a")},
                {"id": "b", "recipe": stage_b_name}
            ]
        }),
    );
    let bundle = fx.compile(chain_name, None).expect("chain compiles");
    (stage_b_name, bundle)
}

#[test]
fn chain_select_seat_without_default_parks_instead_of_inheriting_prior_stage_strategy() {
    let fx = ChainFixture::new();
    let intake_marker = fx.path("b_intake_no_default.txt");
    let impl_marker = fx.path("b_impl_no_default.txt");
    let (_, bundle) = setup_select_intake_chain(
        &fx,
        "select-nodef",
        false,
        &intake_marker,
        None,
        &impl_marker,
    );
    let (state, _, _) = drive_in_fresh_repo(&fx, "select-nodef", bundle);
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    assert_eq!(state.strategy.as_deref(), Some("chore"));
    assert_eq!(state.strategy_for("b__intake"), None);
    let reason = state
        .run
        .park_reason()
        .expect("park reason recorded")
        .as_str();
    assert!(
        reason.contains("SELECT-NO-DEFAULT") && reason.contains("b__intake"),
        "expected SELECT-NO-DEFAULT on b__intake, got: {reason}"
    );
    assert!(
        !intake_marker.exists(),
        "b__intake must park on entry and never dispatch stage a's chore case"
    );
}

#[test]
fn chain_select_seat_with_default_dispatches_default_and_matches_standalone() {
    let fx = ChainFixture::new();
    let chained_intake_marker = fx.path("b_intake_default.txt");
    let chained_ctx = fx.path("b_triage_ctx_default.json");
    let chained_impl_marker = fx.path("b_impl_default.txt");
    let (stage_b_name, chain_bundle) = setup_select_intake_chain(
        &fx,
        "select-def",
        true,
        &chained_intake_marker,
        Some(&chained_ctx),
        &chained_impl_marker,
    );

    let (state, db, run_id) = drive_in_fresh_repo(&fx, "select-def", chain_bundle);
    assert_eq!(state.run.status(), Status::Completed);
    assert_eq!(
        std::fs::read_to_string(&chained_intake_marker)
            .unwrap()
            .trim(),
        "default",
        "b__intake must dispatch default, never stage a's chore"
    );
    assert_eq!(
        std::fs::read_to_string(&chained_impl_marker)
            .unwrap()
            .trim(),
        "feature"
    );
    let chained_intake_inputs = state.phase_results["b__intake"].inputs.as_ref();
    assert!(
        chained_intake_inputs
            .and_then(|v| v.get("strategy"))
            .is_none(),
        "b__intake computed_inputs must carry no strategy: {chained_intake_inputs:?}"
    );
    let chained_case = phase_entered_case(&db, &run_id, "b__intake");
    assert_ne!(chained_case.as_deref(), Some("chore"));
    let ctx: Value = serde_json::from_str(&std::fs::read_to_string(&chained_ctx).unwrap()).unwrap();
    assert!(
        ctx["results"]["b__intake"]
            .get("inputs")
            .and_then(|v| v.get("strategy"))
            .is_none(),
        "b__triage context must carry no leaked strategy on b__intake: {ctx}"
    );

    // Run stage b standalone and confirm identical default dispatch and absent strategy input.
    std::fs::remove_file(&chained_intake_marker).unwrap();
    std::fs::remove_file(&chained_impl_marker).unwrap();
    let standalone_bundle = fx
        .compile(&stage_b_name, None)
        .expect("standalone stage b compiles");
    let (standalone_state, standalone_db, standalone_run_id) =
        drive_in_fresh_repo(&fx, "select-def-standalone", standalone_bundle);
    assert_eq!(standalone_state.run.status(), Status::Completed);
    assert_eq!(
        std::fs::read_to_string(&chained_intake_marker)
            .unwrap()
            .trim(),
        "default"
    );
    assert_eq!(
        phase_entered_case(&standalone_db, &standalone_run_id, "intake"),
        chained_case
    );
    assert_eq!(
        standalone_state.phase_results["intake"].inputs,
        state.phase_results["b__intake"].inputs
    );
}
