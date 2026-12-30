//! Hermetic compile-time, runtime, replay, and resume-drift tests for closed-table
//! recipe junctions (decision 0136, Slice 3).

use std::path::{Path, PathBuf};

use brokkr_core::chain::{taken_junctions, ChainManifestRecord, JunctionTarget};
use brokkr_core::fold::fold;
use brokkr_core::Status;
use brokkr_runtime::bundle::{
    Bundle, ChainError, CompileError, CrewError, CrewRequest, CrewSeatSpec,
};
use brokkr_runtime::engine::{Engine, EngineError};
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::chain_library::{self, write_json};
use crate::in_own_home::own_home;

struct JunctionFixture {
    root: tempfile::TempDir,
}

impl JunctionFixture {
    fn new() -> Self {
        let root = chain_library::seed_library("Worker agent.", "Reviewer gate agent.");
        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn hire_exec_agent(&self, agent_name: &str, result_word: &str, trust: bool) {
        self.hire_exec_agent_with_before(agent_name, ":", result_word, trust);
    }

    fn hire_exec_agent_with_before(
        &self,
        agent_name: &str,
        before: &str,
        result_word: &str,
        trust: bool,
    ) {
        let cmd = crate::office::answering(before, result_word);
        chain_library::hire_office(self.root.path(), agent_name, &cmd, trust);
    }

    fn add_crew(&self, name: &str, seats: Value) {
        write_json(
            &self.path(&format!("crews/{name}.json")),
            &json!({
                "name": name,
                "description": format!("Crew {name}"),
                "seats": seats
            }),
        );
    }

    fn hire_stage_agents(&self, name: &str, review_result: &str) -> (String, String) {
        let work_agent = format!("{name}-work");
        let rev_agent = format!("{name}-rev");
        self.hire_exec_agent(&work_agent, "complete", false);
        self.hire_exec_agent(&rev_agent, review_result, true);
        (work_agent, rev_agent)
    }

    fn add_router_stage(&self, name: &str, review_result: &str, outline: Value) {
        let dir = self.path(&format!("recipes/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let (work_agent, rev_agent) = self.hire_stage_agents(name, review_result);
        write_json(
            &dir.join("policy.json"),
            &json!({
                "schema": "forge.phase-machine/v2",
                "phases": ["draft", "review", "fast", "deep", "blocked", "stop"],
                "initial": "draft",
                "terminal": ["fast", "deep", "blocked", "stop"],
                "rules": [
                    {"id": "D-OK", "from": "draft", "result": "complete", "next": "review", "reason": "ok"},
                    {"id": "D-FAIL", "from": "draft", "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"},
                    {"id": "R-FAST", "from": "review", "result": "fast", "next": "fast", "reason": "fast path"},
                    {"id": "R-DEEP", "from": "review", "result": "deep", "next": "deep", "reason": "deep path"},
                    {"id": "R-BLK", "from": "review", "result": "blocked", "next": "blocked", "reason": "blocked"},
                    {"id": "R-STOP", "from": "review", "result": "hold", "next": "stop", "severity": "hard", "reason": "hard hold"}
                ]
            }),
        );
        write_json(
            &dir.join("bundle.json"),
            &json!({
                "name": name,
                "policy": "policy.json",
                "outline": outline,
                "seats": {
                    "draft": {
                        "agent": work_agent,
                        "results": ["complete", "broken"]
                    },
                    "review": {
                        "agent": rev_agent,
                        "results": ["fast", "deep", "blocked", "hold"]
                    }
                }
            }),
        );
    }

    fn add_leaf_stage(&self, name: &str, work_phase: &str, outline: Value) {
        let dir = self.path(&format!("recipes/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let (work_agent, rev_agent) = self.hire_stage_agents(name, "clean");
        write_json(
            &dir.join("policy.json"),
            &leaf_policy(work_phase, "W-OK", "W-STOP", false),
        );
        write_json(
            &dir.join("bundle.json"),
            &json!({
                "name": name,
                "policy": "policy.json",
                "outline": outline,
                "seats": {
                    work_phase: {
                        "agent": work_agent,
                        "results": ["complete", "broken"]
                    },
                    "review": {
                        "agent": rev_agent,
                        "results": ["clean", "hold"]
                    }
                }
            }),
        );
    }

    fn add_chain(&self, name: &str, doc: Value) -> PathBuf {
        chain_library::write_chain(self.root.path(), name, &doc)
    }

    fn compile(&self, rel: &str, crew: Option<&CrewRequest>) -> Result<Bundle, CompileError> {
        chain_library::compile(self.root.path(), rel, crew)
    }
}

fn init_repo(dir: &Path) {
    chain_library::init_repository(dir, "J", "j@example.com", "junction\n");
}

fn run_bundle(
    bundle: Bundle,
    repo: &Path,
    label: &str,
) -> (Status, Vec<brokkr_core::EventEnvelope>) {
    let db = repo.parent().unwrap().join(format!("{label}.db"));
    let mut engine = Engine::start(
        Store::open(&db).unwrap(),
        bundle,
        label,
        Some(repo.to_path_buf()),
    )
    .unwrap();
    drive_and_replay(&mut engine)
}

fn drive_and_replay(engine: &mut Engine) -> (Status, Vec<brokkr_core::EventEnvelope>) {
    crate::own_home::required();
    let state = engine.drive().unwrap().state;
    let events = engine.store.load(&engine.run_id).unwrap();
    let replayed = fold(&events).unwrap();
    assert_eq!(replayed, state);
    (state.run.status(), events)
}

fn leaf_policy(work_phase: &str, ok_rule: &str, stop_rule: &str, can_escalate: bool) -> Value {
    let mut endings = vec!["done"];
    let mut rules = vec![
        json!({"id": ok_rule, "from": work_phase, "result": "complete", "next": "review", "reason": "ok"}),
        json!({"id": stop_rule, "from": work_phase, "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"}),
        json!({"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"}),
    ];
    if can_escalate {
        endings.push("escalated");
        rules.push(json!({"id": "R-ESC", "from": "review", "result": "escalate", "next": "escalated", "reason": "esc"}));
    }
    endings.push("stop");
    rules.push(json!({"id": "R-STOP", "from": "review", "result": "hold", "next": "stop", "severity": "hard", "reason": "stop"}));
    chain_library::review_policy(work_phase, &endings, json!(rules))
}

fn leaf_outline(needs: &[&str], outputs: &[&str]) -> Value {
    json!({"needs": needs, "endings": {"done": {"outputs": outputs}, "stop": {}}})
}

fn router_outline(deep: &[&str]) -> Value {
    json!({
        "needs": ["brief"],
        "endings": {
            "fast": {"outputs": ["plan"]},
            "deep": {"outputs": deep},
            "blocked": {"outputs": ["reason"]},
            "stop": {}
        }
    })
}

fn setup_branch_fixture() -> JunctionFixture {
    let fx = JunctionFixture::new();
    fx.add_leaf_stage("fast-r", "implement", leaf_outline(&["plan"], &["patch"]));
    fx.add_leaf_stage(
        "deep-r",
        "design",
        leaf_outline(&["plan", "spec"], &["patch", "audit"]),
    );
    fx.add_chain(
        "branch-delivery",
        json!({
            "name": "branch-delivery",
            "stages": [
                {
                    "id": "triage",
                    "recipe": "router-r",
                    "junction": {
                        "on_ending": {
                            "fast": {"stage": "fast-path"},
                            "deep": {"stage": "deep-path"},
                            "blocked": {"end": "blocked"}
                        }
                    }
                },
                {
                    "id": "fast-path",
                    "recipe": "fast-r",
                    "junction": {"on_ending": {"done": {"end": "done"}}}
                },
                {"id": "deep-path", "recipe": "deep-r"}
            ]
        }),
    );
    fx
}

fn branch_run_repo() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo);
    (tmp, repo)
}

#[test]
fn branching_junction_executes_stage_branches_and_must_analysis_outline() {
    own_home!();
    let fx = setup_branch_fixture();
    let outline = router_outline(&["plan", "spec"]);
    let (_tmp, repo_dir) = branch_run_repo();

    fx.add_router_stage("router-r", "fast", outline.clone());
    let bundle = fx.compile("recipes/branch-delivery", None).unwrap();
    assert_eq!(
        bundle.outline.endings["done"].outputs,
        vec!["plan", "patch"]
    );
    assert_eq!(bundle.outline.endings["blocked"].outputs, vec!["reason"]);
    let (status, events) = run_bundle(bundle, &repo_dir, "run-fast");
    assert_eq!(status, Status::Completed);
    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].label(), "triage.fast -> fast-path");
    assert_eq!(taken[0].to_phase, "fast-path__implement");
    assert_eq!(taken[1].label(), "fast-path.done -> end:done");
    assert!(!events
        .iter()
        .any(|e| e.payload.get("phase") == Some(&json!("deep-path__design"))));

    fx.add_router_stage("router-r", "deep", outline);
    let bundle = fx.compile("recipes/branch-delivery", None).unwrap();
    let (status, events) = run_bundle(bundle, &repo_dir, "run-deep");
    assert_eq!(status, Status::Completed);
    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].label(), "triage.deep -> deep-path");
    assert!(!events
        .iter()
        .any(|e| e.payload.get("phase") == Some(&json!("fast-path__implement"))));
}

#[test]
fn branching_junction_handles_end_arm_and_hard_stop_without_junction_record() {
    own_home!();
    let fx = setup_branch_fixture();
    let outline = router_outline(&["plan", "spec"]);
    let (_tmp, repo_dir) = branch_run_repo();

    fx.add_router_stage("router-r", "blocked", outline.clone());
    let bundle = fx.compile("recipes/branch-delivery", None).unwrap();
    let (status, events) = run_bundle(bundle, &repo_dir, "run-blocked");
    assert_eq!(status, Status::Completed);
    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].label(), "triage.blocked -> end:blocked");
    assert_eq!(taken[0].to_phase, "blocked");

    fx.add_router_stage("router-r", "hold", outline);
    let bundle = fx.compile("recipes/branch-delivery", None).unwrap();
    let (status, events) = run_bundle(bundle, &repo_dir, "run-stop");
    assert_eq!(status, Status::Stopped);
    assert!(taken_junctions(&events).is_empty());
}

fn setup_diamond_fixture(router_result: &str) -> JunctionFixture {
    let fx = JunctionFixture::new();
    fx.hire_exec_agent("fast-worker", "complete", false);
    fx.hire_exec_agent("frontier-worker", "complete", false);
    fx.hire_exec_agent("override-worker", "complete", false);
    fx.add_crew("fast-crew", json!({"implement": {"agent": "fast-worker"}}));
    fx.add_crew(
        "frontier-crew",
        json!({"implement": {"agent": "frontier-worker"}}),
    );
    fx.add_router_stage("router-r", router_result, router_outline(&["plan"]));
    fx.add_leaf_stage(
        "build-r",
        "implement",
        leaf_outline(&["plan"], &["artifact"]),
    );
    fx.add_leaf_stage(
        "ship-r",
        "publish",
        leaf_outline(&["artifact"], &["release"]),
    );
    fx.add_chain(
        "diamond",
        json!({
            "name": "diamond",
            "outline": {
                "needs": ["brief"],
                "endings": {
                    "done": {"outputs": ["plan", "artifact", "release"]},
                    "blocked": {"outputs": ["reason"]},
                    "stop": {}
                }
            },
            "stages": [
                {
                    "id": "triage",
                    "recipe": "router-r",
                    "junction": {
                        "on_ending": {
                            "fast": {"stage": "build", "crew": "fast-crew"},
                            "deep": {"stage": "build", "crew": "frontier-crew"},
                            "blocked": {"end": "blocked"}
                        }
                    }
                },
                {"id": "build", "recipe": "build-r", "continue_on": "done"},
                {"id": "ship", "recipe": "ship-r"}
            ]
        }),
    );
    fx
}

#[test]
fn diamond_arm_crew_specialization_executes_both_crews_and_top_overrides() {
    own_home!();
    let fx = setup_diamond_fixture("fast");
    let bundle = fx.compile("recipes/diamond", None).unwrap();
    let chain_rec: ChainManifestRecord =
        serde_json::from_value(bundle.manifest["chain"].clone()).unwrap();
    assert_eq!(chain_rec.stages[1].instances.len(), 2);
    assert_eq!(chain_rec.stages[1].instances[0].instance, "build_arm1");
    assert_eq!(
        chain_rec.stages[1].instances[0].crew_name.as_deref(),
        Some("frontier-crew")
    );
    assert_eq!(chain_rec.stages[1].instances[1].instance, "build_arm2");
    assert_eq!(
        chain_rec.stages[1].instances[1].crew_name.as_deref(),
        Some("fast-crew")
    );
    assert!(bundle
        .protected_phases
        .contains(&"build_arm1__review".to_string()));
    assert!(bundle
        .protected_phases
        .contains(&"build_arm2__review".to_string()));

    let (_tmp, repo_dir) = branch_run_repo();
    let (status, events) = run_bundle(bundle, &repo_dir, "run-diamond-fast");
    assert_eq!(status, Status::Completed);
    let taken = taken_junctions(&events);
    assert_eq!(taken[0].label(), "triage.fast -> build(fast-crew)");
    assert_eq!(taken[0].to_phase, "build_arm2__implement");

    let override_req =
        CrewRequest::from_cli(None, &["build__implement=override-worker".to_string()], &[])
            .unwrap();
    let overridden = fx
        .compile("recipes/diamond", override_req.as_ref())
        .unwrap();
    let crew_bindings = overridden.manifest["crew"]["bindings"].as_object().unwrap();
    assert!(crew_bindings.contains_key("build_arm1__implement"));
    assert!(crew_bindings.contains_key("build_arm2__implement"));

    let bad_req =
        CrewRequest::from_cli(None, &["bogus__implement=override-worker".to_string()], &[])
            .unwrap();
    let err = fx.compile("recipes/diamond", bad_req.as_ref()).unwrap_err();
    assert!(matches!(
        err,
        CompileError::Crew(CrewError::UnknownSeats { .. })
    ));

    assert_model_crew_conflict(&fx, "recipes/diamond", "build__implement");
}

fn assert_model_crew_conflict(fx: &JunctionFixture, recipe: &str, seat_addr: &str) {
    let req = CrewRequest::from_cli(None, &[], &[format!("{seat_addr}=sonnet")]).unwrap();
    let err = fx.compile(recipe, req.as_ref()).unwrap_err();
    assert!(
        matches!(
            err,
            CompileError::Crew(CrewError::ConflictingModelAndCrew { ref seat })
                if seat == seat_addr
        ),
        "expected ConflictingModelAndCrew for {seat_addr}, got {err:?}"
    );
}

#[test]
fn nested_junction_chain_and_replay_pin_compile_and_execute() {
    own_home!();
    let fx = setup_diamond_fixture("deep");
    let dedup_dir = fx.path("recipes/dedup-r");
    std::fs::create_dir_all(dedup_dir.join("roles")).unwrap();
    std::fs::write(dedup_dir.join("roles/publish.md"), "# Publish\n").unwrap();
    fx.hire_exec_agent("dedup-r-rev", "clean", true);
    write_json(
        &dedup_dir.join("policy.json"),
        &leaf_policy("publish", "P-OK", "P-STOP", false),
    );
    write_json(
        &dedup_dir.join("bundle.json"),
        &json!({
            "name": "dedup-r",
            "policy": "policy.json",
            "outline": {"needs": ["plan"], "endings": {"done": {"outputs": ["release"]}, "stop": {}}},
            "seats": {
                "publish": {
                    "role": "roles/publish.md",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
                    "replay": "deduplicates",
                    "results": ["complete", "broken"]
                },
                "review": {"agent": "dedup-r-rev", "results": ["clean", "hold"]}
            }
        }),
    );
    fx.add_chain(
        "replay-junc",
        json!({
            "name": "replay-junc",
            "stages": [
                {"id": "triage", "recipe": "router-r", "junction": {"on_ending": {"fast": {"stage": "ship"}, "deep": {"stage": "ship"}, "blocked": {"end": "blocked"}}}},
                {"id": "ship", "recipe": "dedup-r"}
            ]
        }),
    );
    let replay_bundle = fx.compile("recipes/replay-junc", None).unwrap();
    assert_eq!(
        replay_bundle.manifest["replay"]["ship__publish"],
        json!("deduplicates")
    );

    fx.add_leaf_stage(
        "post-r",
        "announce",
        leaf_outline(&["release"], &["published"]),
    );
    fx.add_chain(
        "outer-junc",
        json!({
            "name": "outer-junc",
            "stages": [
                {"id": "inner", "recipe": "diamond", "junction": {"on_ending": {"done": {"stage": "post"}, "blocked": {"end": "outer-blocked"}}}},
                {"id": "post", "recipe": "post-r"}
            ]
        }),
    );
    let outer = fx.compile("recipes/outer-junc", None).unwrap();
    let (_tmp, repo_dir) = branch_run_repo();
    let (status, events) = run_bundle(outer, &repo_dir, "run-nested-junc");
    assert_eq!(status, Status::Completed);
    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].selection.from_stage, "inner__triage");
    assert_eq!(taken[0].selection.ending, "deep");
    assert_eq!(taken[1].selection.from_stage, "inner");
    assert!(
        matches!(taken[1].selection.target, JunctionTarget::Stage { ref stage, .. } if stage == "post")
    );
}

fn setup_refusal_fixture() -> JunctionFixture {
    let fx = JunctionFixture::new();
    fx.add_router_stage("router-r", "fast", router_outline(&["plan"]));
    fx.add_leaf_stage(
        "fast-r",
        "implement",
        leaf_outline(&["plan"], &["a_only", "shared"]),
    );
    fx.add_leaf_stage(
        "deep-bad",
        "design",
        leaf_outline(&["missing_artifact"], &["b_only", "shared"]),
    );
    fx.add_leaf_stage(
        "deep-ok",
        "design",
        leaf_outline(&["plan"], &["b_only", "shared"]),
    );
    fx
}

fn refusal_chain(name: &str, arms: Value, deep_recipe: Option<&str>) -> Value {
    let mut stages = vec![
        json!({"id": "triage", "recipe": "router-r", "junction": {"on_ending": arms}}),
        json!({"id": "fast-path", "recipe": "fast-r"}),
    ];
    if let Some(recipe) = deep_recipe {
        stages[1]["junction"] = json!({"on_ending": {"done": {"end": "done"}}});
        stages.push(json!({"id": "deep-path", "recipe": recipe}));
    }
    json!({"name": name, "stages": stages})
}

#[test]
fn compile_refuses_incomplete_coverage_unknown_ending_and_outline_mismatches() {
    let fx = setup_refusal_fixture();
    fx.add_chain(
        "missing-ending",
        refusal_chain(
            "missing-ending",
            json!({"fast": {"stage": "fast-path"}, "deep": {"stage": "fast-path"}}),
            None,
        ),
    );
    assert!(matches!(
        fx.compile("recipes/missing-ending", None).unwrap_err(),
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::MissingJunctionEnding { ending, .. } if ending == "blocked")
    ));

    fx.add_chain(
        "unknown-ending",
        refusal_chain("unknown-ending", json!({"fast": {"stage": "fast-path"}, "deep": {"stage": "fast-path"}, "blocked": {"end": "blocked"}, "ghost": {"end": "ghost"}}), None),
    );
    assert!(matches!(
        fx.compile("recipes/unknown-ending", None).unwrap_err(),
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::UnknownJunctionEnding { ending, .. } if ending == "ghost")
    ));

    fx.add_chain(
        "bad-needs",
        refusal_chain("bad-needs", json!({"fast": {"stage": "fast-path"}, "deep": {"stage": "deep-path"}, "blocked": {"end": "blocked"}}), Some("deep-bad")),
    );
    assert!(matches!(
        fx.compile("recipes/bad-needs", None).unwrap_err(),
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::UnsatisfiedStageNeeds(m) if m.from_stage == "triage" && m.from_ending == "deep" && m.to_stage == "deep-path")
    ));

    let mut bad_outline = refusal_chain(
        "bad-outline",
        json!({"fast": {"stage": "fast-path"}, "deep": {"stage": "deep-path"}, "blocked": {"end": "blocked"}}),
        Some("deep-ok"),
    );
    bad_outline["outline"] = json!({"needs": ["brief"], "endings": {"done": {"outputs": ["a_only"]}, "blocked": {"outputs": ["reason"]}, "stop": {}}});
    fx.add_chain("bad-outline", bad_outline);
    assert!(matches!(
        fx.compile("recipes/bad-outline", None).unwrap_err(),
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::UndeclaredChainOutput { output, .. } if output == "a_only")
    ));
}

#[test]
fn compile_refuses_bad_arm_crew_unknown_field_and_resume_refuses_junction_drift() {
    let fx = setup_refusal_fixture();
    fx.add_chain(
        "bad-arm-crew",
        refusal_chain("bad-arm-crew", json!({"fast": {"stage": "fast-path", "crew": "no-such-crew"}, "deep": {"stage": "deep-path"}, "blocked": {"end": "blocked"}}), Some("deep-ok")),
    );
    assert!(matches!(
        fx.compile("recipes/bad-arm-crew", None).unwrap_err(),
        CompileError::Crew(CrewError::MissingCrewFile { .. })
    ));

    fx.add_chain(
        "unknown-field",
        refusal_chain(
            "unknown-field",
            json!({"fast": {"stage": "fast-path", "target": "prod"}}),
            None,
        ),
    );
    assert!(matches!(
        fx.compile("recipes/unknown-field", None).unwrap_err(),
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::ParseChainDoc { .. })
    ));

    fx.add_crew(
        "arm-crew",
        json!({"design": {"limits": {"max_attempts": 2}}}),
    );
    let drift_dir = fx.add_chain(
        "drift-chain",
        refusal_chain("drift-chain", json!({"fast": {"stage": "fast-path"}, "deep": {"stage": "deep-path", "crew": "arm-crew"}, "blocked": {"end": "blocked"}}), Some("deep-ok")),
    );
    let orig = fx.compile("recipes/drift-chain", None).unwrap();
    let repo = tempfile::tempdir().unwrap();
    let db = repo.path().join("drift.db");
    let repo_path = Some(repo.path().to_path_buf());
    let run_id = Engine::start(Store::open(&db).unwrap(), orig, "drift", repo_path.clone())
        .unwrap()
        .run_id;
    let resume_err = |bundle: Bundle| {
        Engine::resume(
            Store::open(&db).unwrap(),
            bundle,
            &run_id,
            repo_path.clone(),
        )
        .err()
        .unwrap()
    };

    fx.add_crew(
        "arm-crew",
        json!({"design": {"limits": {"max_attempts": 3}}}),
    );
    let err = resume_err(fx.compile("recipes/drift-chain", None).unwrap());
    assert!(
        matches!(err, EngineError::ManifestMismatch { ref detail, .. } if detail.contains("bound crew changed"))
    );

    fx.add_crew(
        "arm-crew",
        json!({"design": {"limits": {"max_attempts": 2}}}),
    );
    write_json(
        &drift_dir.join("bundle.json"),
        &refusal_chain(
            "drift-chain",
            json!({"fast": {"stage": "fast-path"}, "deep": {"stage": "deep-path", "crew": "arm-crew"}, "blocked": {"end": "escalated"}}),
            Some("deep-ok"),
        ),
    );
    let err = resume_err(fx.compile("recipes/drift-chain", None).unwrap());
    let expected = "junction arm 'blocked' target changed from 'end:blocked' to 'end:escalated'";
    assert!(
        matches!(err, EngineError::ManifestMismatch { ref detail, .. } if detail.contains(expected))
    );
}

fn setup_mixed_linear_fixture() -> JunctionFixture {
    let fx = JunctionFixture::new();
    fx.hire_exec_agent("crew-worker", "complete", false);
    fx.add_crew(
        "shared-crew",
        json!({"implement": {"agent": "crew-worker"}}),
    );
    let mid_dir = fx.path("recipes/mid-r");
    std::fs::create_dir_all(&mid_dir).unwrap();
    fx.hire_exec_agent("mid-work", "complete", false);
    fx.hire_exec_agent("mid-rev", "clean", true);
    write_json(
        &mid_dir.join("policy.json"),
        &leaf_policy("implement", "W-OK", "W-STOP", true),
    );
    write_json(
        &mid_dir.join("bundle.json"),
        &json!({
            "name": "mid-r",
            "policy": "policy.json",
            "outline": {"needs": ["plan"], "endings": {"done": {"outputs": ["artifact"]}, "escalated": {"outputs": ["note"]}, "stop": {}}},
            "seats": {
                "implement": {"agent": "mid-work", "results": ["complete", "broken"]},
                "review": {"agent": "mid-rev", "results": ["clean", "escalate", "hold"]}
            }
        }),
    );
    fx.add_router_stage("router-r", "fast", router_outline(&["plan"]));
    fx.add_leaf_stage("final-r", "ship", leaf_outline(&["artifact"], &["shipped"]));
    fx
}

fn mixed_chain(name: &str, fast: Value, deep: Value, continuation: &str) -> Value {
    json!({
        "name": name,
        "stages": [
            {"id": "triage", "recipe": "router-r", "junction": {"on_ending": {
                "fast": fast, "deep": deep, "blocked": {"end": "blocked"}
            }}},
            {"id": "mid", "recipe": "mid-r", "continue_on": continuation},
            {"id": "final", "recipe": "final-r"}
        ]
    })
}

#[test]
fn shared_arm_crew_dedups_and_mixed_default_linear_step_preserves_extra_endings() {
    let fx = setup_mixed_linear_fixture();
    fx.add_chain(
        "mixed-default-and-crew",
        mixed_chain(
            "mixed-default-and-crew",
            json!({"stage": "mid"}),
            json!({"stage": "mid", "crew": "shared-crew"}),
            "done",
        ),
    );
    let mixed = fx.compile("recipes/mixed-default-and-crew", None).unwrap();
    let rec: ChainManifestRecord = serde_json::from_value(mixed.manifest["chain"].clone()).unwrap();
    assert_eq!(rec.stages[1].instances.len(), 2);
    assert_eq!(rec.stages[1].instances[0].instance, "mid");
    assert_eq!(rec.stages[1].instances[1].instance, "mid_arm1");
    assert!(mixed.outline.endings.contains_key("mid__escalated"));
    assert!(!mixed.outline.endings.contains_key("mid_arm1__escalated"));
    assert!(mixed.machine.terminal.iter().any(|t| t == "mid__escalated"));
    assert!(!mixed
        .machine
        .terminal
        .iter()
        .any(|t| t == "mid_arm1__escalated"));

    fx.add_chain(
        "dedup-arm-crew",
        mixed_chain(
            "dedup-arm-crew",
            json!({"stage": "mid", "crew": "shared-crew"}),
            json!({"stage": "mid", "crew": "shared-crew"}),
            "done",
        ),
    );
    let dedup = fx.compile("recipes/dedup-arm-crew", None).unwrap();
    let dedup_rec: ChainManifestRecord =
        serde_json::from_value(dedup.manifest["chain"].clone()).unwrap();
    assert!(dedup_rec.stages[1].instances.is_empty());
    assert_eq!(
        dedup_rec.stages[1].crew_name.as_deref(),
        Some("shared-crew")
    );

    fx.add_chain(
        "bad-linear-cont",
        mixed_chain(
            "bad-linear-cont",
            json!({"stage": "mid"}),
            json!({"stage": "mid"}),
            "no_such",
        ),
    );
    assert!(matches!(
        fx.compile("recipes/bad-linear-cont", None).unwrap_err(),
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::UnknownStageEnding { ending, .. } if ending == "no_such")
    ));
}

#[test]
fn engine_owned_junction_input_refused_and_strategy_isolated_across_junction() {
    own_home!();
    let fx = JunctionFixture::new();
    fx.hire_exec_agent("mid-rev", "clean", true);
    let spoof_dir = fx.path("recipes/spoof-r");
    std::fs::create_dir_all(spoof_dir.join("roles")).unwrap();
    std::fs::write(spoof_dir.join("roles/work.md"), "# Work\n").unwrap();
    write_json(
        &spoof_dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["work", "review", "done"],
            "initial": "work",
            "terminal": ["done"],
            "rules": [
                {"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "ok"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"}
            ]
        }),
    );
    write_json(
        &spoof_dir.join("bundle.json"),
        &json!({
            "name": "spoof-r",
            "policy": "policy.json",
            "seats": {
                "work": {"role": "roles/work.md", "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}, "results": ["complete"], "inputs": ["junction"]},
                "review": {"agent": "mid-rev", "results": ["clean"]}
            }
        }),
    );
    assert!(matches!(
        fx.compile("recipes/spoof-r", None).unwrap_err(),
        CompileError::Invalid(ref msg) if msg.contains("junction")
    ));

    let t_dir = fx.path("recipes/triage-s");
    std::fs::create_dir_all(&t_dir).unwrap();
    fx.hire_exec_agent("t-triage", "feature", false);
    fx.hire_exec_agent("t-rev", "clean", true);
    write_json(
        &t_dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["triage", "review", "done"],
            "initial": "triage",
            "terminal": ["done"],
            "rules": [
                {"id": "T-FEAT", "from": "triage", "result": "feature", "next": "review", "reason": "feature"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"}
            ]
        }),
    );
    write_json(
        &t_dir.join("bundle.json"),
        &json!({"name": "triage-s", "policy": "policy.json", "seats": {"triage": {"agent": "t-triage", "results": ["feature"]}, "review": {"agent": "t-rev", "results": ["clean"]}}}),
    );

    let sel_dir = fx.path("recipes/select-s");
    std::fs::create_dir_all(&sel_dir).unwrap();
    fx.hire_exec_agent("sel-feat", "complete", false);
    fx.hire_exec_agent("sel-rev", "clean", true);
    write_json(
        &sel_dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["implement", "review", "done"],
            "initial": "implement",
            "terminal": ["done"],
            "rules": [
                {"id": "I-OK", "from": "implement", "result": "complete", "next": "review", "reason": "ok"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "done"}
            ]
        }),
    );
    write_json(
        &sel_dir.join("bundle.json"),
        &json!({
            "name": "select-s",
            "policy": "policy.json",
            "seats": {
                "implement": {"select": {"on": "strategy", "cases": {"chore": {"agent": "sel-feat"}, "feature": {"agent": "sel-feat"}, "design": {"agent": "sel-feat"}, "engine": {"agent": "sel-feat"}}}, "results": ["complete"]},
                "review": {"agent": "sel-rev", "results": ["clean"]}
            }
        }),
    );
    fx.add_chain(
        "strategy-isolated-junc",
        json!({"name": "strategy-isolated-junc", "stages": [{"id": "intake", "recipe": "triage-s", "junction": {"on_ending": {"done": {"stage": "build"}}}}, {"id": "build", "recipe": "select-s"}]}),
    );
    let iso = fx.compile("recipes/strategy-isolated-junc", None).unwrap();
    let (_tmp, repo_dir) = branch_run_repo();
    let (status, events) = run_bundle(iso, &repo_dir, "run-iso");
    assert_eq!(status, Status::AwaitingOperator);
    let state = fold(&events).unwrap();
    assert_eq!(state.strategy_for("intake__review"), Some("feature"));
    assert_eq!(state.strategy_for("build__implement"), None);
    assert_eq!(taken_junctions(&events)[0].label(), "intake.done -> build");
}

#[test]
fn compile_eagerly_refuses_bad_arm_seat_binding_and_graph_violations() {
    let fx = setup_refusal_fixture();
    fx.add_crew(
        "wrong-seat-crew",
        json!({"nonexistent": {"limits": {"max_attempts": 2}}}),
    );
    fx.add_chain(
        "bad-arm-seat",
        json!({
            "name": "bad-arm-seat",
            "stages": [
                {"id": "triage", "recipe": "router-r", "junction": {"on_ending": {"fast": {"stage": "fast-path"}, "deep": {"stage": "deep-ok-s", "crew": "wrong-seat-crew"}, "blocked": {"end": "blocked"}}}},
                {"id": "fast-path", "recipe": "fast-r", "junction": {"on_ending": {"done": {"end": "done"}}}},
                {"id": "deep-ok-s", "recipe": "deep-ok"}
            ]
        }),
    );
    assert!(matches!(
        fx.compile("recipes/bad-arm-seat", None).unwrap_err(),
        CompileError::Crew(CrewError::UnknownSeats { .. })
    ));

    type BadChainCase = (&'static str, Value, fn(&ChainError) -> bool);
    let bad_chains: [BadChainCase; 13] = [
        (
            "g-cycle",
            json!({"name": "g-cycle", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"stage": "b"}}}}, {"id": "b", "recipe": "fast-r", "junction": {"on_ending": {"done": {"stage": "a"}}}}]}),
            |e| matches!(e, ChainError::StageGraphCycle { cycle, .. } if cycle == "a -> b -> a"),
        ),
        (
            "g-dead",
            json!({"name": "g-dead", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"end": "done"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::UnreachableStage { stage, .. } if stage == "b"),
        ),
        (
            "g-self",
            json!({"name": "g-self", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"stage": "a"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::JunctionSelfLoop { stage, ending, .. } if stage == "a" && ending == "done"),
        ),
        (
            "g-fall",
            json!({"name": "g-fall", "stages": [{"id": "a", "recipe": "router-r", "junction": {"on_ending": {"fast": {"stage": "b"}, "deep": {"stage": "c"}, "blocked": {"end": "blocked"}}}}, {"id": "b", "recipe": "fast-r"}, {"id": "c", "recipe": "deep-ok"}]}),
            |e| matches!(e, ChainError::ImplicitFallthroughInJunctionChain { stage, next_stage, .. } if stage == "b" && next_stage == "c"),
        ),
        (
            "g-both",
            json!({"name": "g-both", "stages": [{"id": "a", "recipe": "fast-r", "continue_on": "done", "junction": {"on_ending": {"done": {"stage": "b"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::ContinueOnWithJunction { stage, .. } if stage == "a"),
        ),
        (
            "g-empty",
            json!({"name": "g-empty", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::EmptyJunction { stage, .. } if stage == "a"),
        ),
        (
            "g-stop",
            json!({"name": "g-stop", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"stop": {"stage": "b"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::JunctionOnStop { stage, .. } if stage == "a"),
        ),
        (
            "g-ambig",
            json!({"name": "g-ambig", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"stage": "b", "end": "done"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::JunctionArmAmbiguous { stage, ending, .. } if stage == "a" && ending == "done"),
        ),
        (
            "g-none",
            json!({"name": "g-none", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::JunctionArmMissingTarget { stage, ending, .. } if stage == "a" && ending == "done"),
        ),
        (
            "g-unk-t",
            json!({"name": "g-unk-t", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"stage": "missing"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::UnknownJunctionTarget { stage, ending, target, .. } if stage == "a" && ending == "done" && target == "missing"),
        ),
        (
            "g-end-c",
            json!({"name": "g-end-c", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"end": "done", "crew": "wrong-seat-crew"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::JunctionEndWithCrew { stage, ending, .. } if stage == "a" && ending == "done"),
        ),
        (
            "g-end-s",
            json!({"name": "g-end-s", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"end": "stop"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::JunctionEndStop { stage, ending, .. } if stage == "a" && ending == "done"),
        ),
        (
            "g-end-i",
            json!({"name": "g-end-i", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"end": "bad__end"}}}}, {"id": "b", "recipe": "fast-r"}]}),
            |e| matches!(e, ChainError::InvalidJunctionTerminal { stage, ending, terminal, .. } if stage == "a" && ending == "done" && terminal == "bad__end"),
        ),
    ];
    for (name, doc, check) in bad_chains {
        fx.add_chain(name, doc);
        let err = fx.compile(&format!("recipes/{name}"), None).unwrap_err();
        assert!(
            matches!(err, CompileError::Chain(ref e) if check(e)),
            "unexpected error for {name}: {err:?}"
        );
    }
}

#[test]
fn explicit_json_null_and_positional_arrays_refuse_while_linear_stage_crew_null_survives() {
    let fx = setup_refusal_fixture();
    // Slice 2 backwards compatibility: linear stage.crew: null remains an unbound stage.
    fx.add_chain(
        "linear-null-crew",
        json!({
            "name": "linear-null-crew",
            "stages": [
                {"id": "a", "recipe": "router-r", "crew": null, "continue_on": "fast"},
                {"id": "b", "recipe": "fast-r"}
            ]
        }),
    );
    let linear = fx.compile("recipes/linear-null-crew", None).unwrap();
    let linear_rec: ChainManifestRecord =
        serde_json::from_value(linear.manifest["chain"].clone()).unwrap();
    assert_eq!(linear_rec.stages[0].crew_name, None);
    assert_eq!(linear_rec.stages[0].crew_digest, None);

    for (name, doc, must_mention_null) in [
        (
            "null-junc",
            json!({"name": "null-junc", "stages": [{"id": "a", "recipe": "fast-r", "junction": null}, {"id": "b", "recipe": "fast-r"}]}),
            true,
        ),
        (
            "null-cont",
            json!({"name": "null-cont", "stages": [{"id": "a", "recipe": "fast-r", "continue_on": null}, {"id": "b", "recipe": "fast-r"}]}),
            true,
        ),
        (
            "null-arm-stage",
            json!({"name": "null-arm-stage", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"stage": null}}}}, {"id": "b", "recipe": "fast-r"}]}),
            true,
        ),
        (
            "null-arm-crew",
            json!({"name": "null-arm-crew", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": {"stage": "b", "crew": null}}}}, {"id": "b", "recipe": "fast-r"}]}),
            true,
        ),
        (
            "positional-stage",
            json!({"name": "positional-stage", "stages": [["a", "fast-r", null, "done", [{"done": ["b"]}]], {"id": "b", "recipe": "fast-r"}]}),
            false,
        ),
        (
            "positional-junc",
            json!({"name": "positional-junc", "stages": [{"id": "a", "recipe": "fast-r", "junction": [{"done": ["b"]}]}, {"id": "b", "recipe": "fast-r"}]}),
            false,
        ),
        (
            "positional-on-ending",
            json!({"name": "positional-on-ending", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": [["done", {"stage": "b"}]]}}, {"id": "b", "recipe": "fast-r"}]}),
            false,
        ),
        (
            "positional-arm",
            json!({"name": "positional-arm", "stages": [{"id": "a", "recipe": "fast-r", "junction": {"on_ending": {"done": ["b"]}}}, {"id": "b", "recipe": "fast-r"}]}),
            false,
        ),
    ] {
        fx.add_chain(name, doc);
        let err = fx.compile(&format!("recipes/{name}"), None).unwrap_err();
        assert!(
            matches!(err, CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::ParseChainDoc { reason, .. } if !must_mention_null || reason.contains("null"))),
            "expected ParseChainDoc refusal for {name}, got {err:?}"
        );
    }
}

#[test]
fn diamond_skip_edge_and_stage_crew_default_with_arm_override_compile_cleanly() {
    let fx = setup_mixed_linear_fixture();
    fx.hire_exec_agent("stage-worker", "complete", false);
    fx.add_crew(
        "stage-crew",
        json!({"implement": {"agent": "stage-worker"}}),
    );
    // Diamond: triage.fast -> mid (uses mid's own stage.crew = "stage-crew") -> final,
    // AND triage.deep -> final directly (DFS visits `final` via `mid`, then sees black `final` from `triage`!).
    fx.add_leaf_stage("final-any", "ship", leaf_outline(&["plan"], &["shipped"]));
    fx.add_leaf_stage(
        "mid-plan",
        "implement",
        leaf_outline(&["plan"], &["plan", "extra"]),
    );
    fx.add_chain(
        "diamond-skip",
        json!({
            "name": "diamond-skip",
            "stages": [
                {
                    "id": "triage",
                    "recipe": "router-r",
                    "junction": {
                        "on_ending": {
                            "fast": {"stage": "mid"},
                            "deep": {"stage": "final"},
                            "blocked": {"end": "blocked"}
                        }
                    }
                },
                {
                    "id": "mid",
                    "recipe": "mid-plan",
                    "crew": "stage-crew",
                    "continue_on": "done"
                },
                {"id": "final", "recipe": "final-any"}
            ]
        }),
    );
    let bundle = fx.compile("recipes/diamond-skip", None).unwrap();
    let rec: ChainManifestRecord =
        serde_json::from_value(bundle.manifest["chain"].clone()).unwrap();
    assert_eq!(rec.stages[1].crew_name.as_deref(), Some("stage-crew"));
    // Only outputs guaranteed on BOTH triage->mid->final and triage->final survive must-analysis!
    assert_eq!(
        bundle.outline.endings["done"].outputs,
        vec!["plan", "shipped"]
    );
    assert_model_crew_conflict(&fx, "recipes/diamond-skip", "mid__implement");
}

#[test]
fn nested_junction_in_junction_blocked_path_preserves_both_selections() {
    own_home!();
    let fx = setup_branch_fixture();
    fx.add_router_stage("router-r", "blocked", router_outline(&["plan", "spec"]));
    fx.add_leaf_stage(
        "post-r",
        "announce",
        leaf_outline(&["patch"], &["published"]),
    );
    fx.add_chain(
        "outer-junc-blocked",
        json!({
            "name": "outer-junc-blocked",
            "stages": [
                {
                    "id": "inner",
                    "recipe": "branch-delivery",
                    "junction": {
                        "on_ending": {
                            "done": {"stage": "post"},
                            "blocked": {"end": "outer-blocked"}
                        }
                    }
                },
                {"id": "post", "recipe": "post-r"}
            ]
        }),
    );
    let outer = fx.compile("recipes/outer-junc-blocked", None).unwrap();
    let (_tmp, repo_dir) = branch_run_repo();
    let (status, events) = run_bundle(outer, &repo_dir, "run-nested-blocked");
    assert_eq!(status, Status::Completed);

    let decided = events
        .iter()
        .find(|e| {
            e.event_type == brokkr_core::EventType::TransitionDecided
                && e.payload["rule_id"] == "inner__triage__R-BLK"
        })
        .expect("blocked decision event must be journaled");
    let raw_junction = &decided.payload["inputs"]["junction"];
    assert!(
        raw_junction.is_array() && raw_junction.as_array().unwrap().len() == 2,
        "expected 2-element ordered junction array, got: {raw_junction}"
    );
    assert_eq!(raw_junction[0]["from_stage"], "inner__triage");
    assert_eq!(raw_junction[0]["ending"], "blocked");
    assert_eq!(raw_junction[0]["target"]["terminal"], "blocked");
    assert_eq!(raw_junction[1]["from_stage"], "inner");
    assert_eq!(raw_junction[1]["ending"], "blocked");
    assert_eq!(raw_junction[1]["target"]["terminal"], "outer-blocked");

    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].label(), "inner__triage.blocked -> end:blocked");
    assert_eq!(taken[1].label(), "inner.blocked -> end:outer-blocked");
}

#[test]
fn linear_outer_chain_preserves_nested_junction_rules_and_label() {
    own_home!();
    let fx = setup_branch_fixture();
    fx.add_router_stage("router-r", "fast", router_outline(&["plan", "spec"]));
    fx.add_leaf_stage("prep-r", "prepare", leaf_outline(&[], &["brief"]));
    fx.add_leaf_stage(
        "post-r",
        "announce",
        leaf_outline(&["patch"], &["published"]),
    );
    fx.add_chain(
        "linear-over-junc",
        json!({
            "name": "linear-over-junc",
            "stages": [
                {"id": "prep", "recipe": "prep-r", "continue_on": "done"},
                {"id": "branch", "recipe": "branch-delivery", "continue_on": "done"},
                {"id": "post", "recipe": "post-r"}
            ]
        }),
    );
    let lin = fx.compile("recipes/linear-over-junc", None).unwrap();
    let (tmp, repo_dir) = branch_run_repo();
    let (status, events) = run_bundle(lin, &repo_dir, "run-lin-over-junc");
    assert_eq!(status, Status::Completed);

    let chain_rec = ChainManifestRecord::of_events(&events).expect("chain manifest record");
    assert_eq!(
        chain_rec.label(),
        "prep -> branch{triage[blocked->end:blocked, deep->deep-path, fast->fast-path] | fast-path[done->end:done] | deep-path} -> post"
    );
    let taken = taken_junctions(&events);
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].label(), "branch__triage.fast -> branch__fast-path");
    assert_eq!(taken[1].label(), "branch__fast-path.done -> end:done");

    // Also verify junction > linear > junction (3 levels) on the multi-hop blocked path.
    fx.add_router_stage("router-r", "blocked", router_outline(&["plan", "spec"]));
    fx.add_leaf_stage(
        "final-r",
        "finish",
        leaf_outline(&["published"], &["closed"]),
    );
    fx.add_chain(
        "junc-lin-junc",
        json!({
            "name": "junc-lin-junc",
            "stages": [
                {
                    "id": "mid",
                    "recipe": "linear-over-junc",
                    "junction": {
                        "on_ending": {
                            "done": {"stage": "finish"},
                            "branch__blocked": {"end": "escalated"}
                        }
                    }
                },
                {"id": "finish", "recipe": "final-r"}
            ]
        }),
    );
    let three = fx.compile("recipes/junc-lin-junc", None).unwrap();
    let repo_dir2 = tmp.path().join("repo2");
    init_repo(&repo_dir2);
    let (status2, events2) = run_bundle(three, &repo_dir2, "run-junc-lin-junc");
    assert_eq!(status2, Status::Completed);
    let multi_decided = events2
        .iter()
        .find(|ev| {
            ev.event_type == brokkr_core::EventType::TransitionDecided
                && ev.payload["inputs"].get("junction").is_some()
        })
        .expect("3-level nested run must record transition/decided junction input");
    assert!(
        multi_decided.payload["inputs"]["junction"].is_array(),
        "nested multi-junction rule must serialize as an array: {}",
        multi_decided.payload["inputs"]["junction"]
    );
    let taken2 = taken_junctions(&events2);
    assert_eq!(taken2.len(), 2);
    assert_eq!(
        taken2[0].label(),
        "mid__branch__triage.blocked -> end:blocked"
    );
    assert_eq!(taken2[1].label(), "mid.branch__blocked -> end:escalated");
    let rec2 = ChainManifestRecord::of_events(&events2).expect("3-level chain record");
    assert!(rec2.label().contains("mid{prep -> branch{triage["));
}

#[test]
fn default_stage_crew_and_identical_arm_crew_share_single_instance() {
    let fx = setup_mixed_linear_fixture();
    fx.hire_exec_agent("other-worker", "complete", false);
    fx.add_crew(
        "other-crew",
        json!({"implement": {"agent": "other-worker"}}),
    );
    let add_default_vs_arm_chain = |name: &str, deep_crew: &str| {
        fx.add_chain(
            name,
            json!({
                "name": name,
                "stages": [
                    {
                        "id": "triage",
                        "recipe": "router-r",
                        "junction": {
                            "on_ending": {
                                "fast": {"stage": "mid"},
                                "deep": {"stage": "mid", "crew": deep_crew},
                                "blocked": {"end": "blocked"}
                            }
                        }
                    },
                    {"id": "mid", "recipe": "mid-r", "crew": "shared-crew", "continue_on": "done"},
                    {"id": "final", "recipe": "final-r"}
                ]
            }),
        );
    };
    add_default_vs_arm_chain("default-eq-arm", "shared-crew");
    let bundle = fx.compile("recipes/default-eq-arm", None).unwrap();
    let rec: ChainManifestRecord =
        serde_json::from_value(bundle.manifest["chain"].clone()).unwrap();
    assert!(
        rec.stages[1].instances.is_empty(),
        "identical default and arm crew must share one instance: {:?}",
        rec.stages[1].instances
    );
    assert_eq!(rec.stages[1].crew_name.as_deref(), Some("shared-crew"));
    assert!(bundle.seats.contains_key("mid__implement"));
    assert!(!bundle.seats.contains_key("mid_arm1__implement"));

    // Top-level --seat overlay on mid keeps both arms equal -> still single instance.
    let mut top = CrewRequest::default();
    top.seats.insert(
        "mid__review".to_string(),
        CrewSeatSpec {
            limits: Some(brokkr_core::crew::CrewLimits {
                max_attempts: Some(3),
                timeout_seconds: None,
            }),
            ..Default::default()
        },
    );
    let overlaid = fx.compile("recipes/default-eq-arm", Some(&top)).unwrap();
    let overlaid_rec: ChainManifestRecord =
        serde_json::from_value(overlaid.manifest["chain"].clone()).unwrap();
    assert!(overlaid_rec.stages[1].instances.is_empty());
    assert!(!overlaid.seats.contains_key("mid_arm1__implement"));

    // Distinct arm crew against stage default still specializes into mid + mid_arm1.
    add_default_vs_arm_chain("default-ne-arm", "other-crew");
    let specialized = fx.compile("recipes/default-ne-arm", None).unwrap();
    let spec_rec: ChainManifestRecord =
        serde_json::from_value(specialized.manifest["chain"].clone()).unwrap();
    assert_eq!(spec_rec.stages[1].instances.len(), 2);
    assert_eq!(spec_rec.stages[1].instances[0].instance, "mid");
    assert_eq!(spec_rec.stages[1].instances[1].instance, "mid_arm1");
}

fn add_hard_escalation_chain(fx: &JunctionFixture, chain_name: &str, router_recipe: &str) {
    fx.add_leaf_stage("recover-r", "fix", leaf_outline(&["reason"], &["fixed"]));
    fx.add_chain(
        chain_name,
        json!({
            "name": chain_name,
            "stages": [
                {
                    "id": "gate",
                    "recipe": router_recipe,
                    "junction": {
                        "on_ending": {
                            "done": {"end": "done"},
                            "escalated": {"stage": "recover"}
                        }
                    }
                },
                {"id": "recover", "recipe": "recover-r"}
            ]
        }),
    );
}

#[test]
fn hard_non_stop_junction_rule_records_selection_while_stop_does_not() {
    own_home!();
    let fx = JunctionFixture::new();
    let mk_hard_router = |review_result: &str| {
        let dir = fx.path("recipes/hard-router");
        std::fs::create_dir_all(&dir).unwrap();
        fx.hire_exec_agent("hr-draft", "complete", false);
        fx.hire_exec_agent("hr-rev", review_result, true);
        write_json(
            &dir.join("policy.json"),
            &json!({
                "schema": "forge.phase-machine/v2",
                "phases": ["draft", "review", "done", "escalated", "stop"],
                "initial": "draft",
                "terminal": ["done", "escalated", "stop"],
                "rules": [
                    {"id": "D-OK", "from": "draft", "result": "complete", "next": "review", "reason": "ok"},
                    {"id": "D-STOP", "from": "draft", "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"},
                    {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "ok"},
                    {"id": "R-HARD-ESC", "from": "review", "result": "escalate", "next": "escalated", "severity": "hard", "reason": "hard-escalate"},
                    {"id": "R-STOP", "from": "review", "result": "hold", "next": "stop", "severity": "hard", "reason": "stop"}
                ]
            }),
        );
        write_json(
            &dir.join("bundle.json"),
            &router_bundle_doc(
                "hard-router",
                json!({
                    "draft": {"agent": "hr-draft", "results": ["complete", "broken"]},
                    "review": {"agent": "hr-rev", "results": ["clean", "escalate", "hold"]}
                }),
            ),
        );
    };
    add_hard_escalation_chain(&fx, "hard-junc", "hard-router");

    let tmp = tempfile::tempdir().unwrap();
    // Hard non-stop rule routing into `recover` MUST record its junction selection.
    mk_hard_router("escalate");
    let bundle_esc = fx.compile("recipes/hard-junc", None).unwrap();
    let repo_esc = tmp.path().join("repo-esc");
    init_repo(&repo_esc);
    let (status_esc, events_esc) = run_bundle(bundle_esc, &repo_esc, "run-hard-esc");
    assert_eq!(status_esc, Status::Completed);
    let single_decided = events_esc
        .iter()
        .find(|ev| {
            ev.event_type == brokkr_core::EventType::TransitionDecided
                && ev.payload["rule_id"] == "gate__R-HARD-ESC"
        })
        .expect("hard non-stop junction transition/decided event must exist");
    assert!(
        single_decided.payload["inputs"]["junction"].is_object(),
        "single junction selection must serialize as a JSON object, got: {}",
        single_decided.payload["inputs"]["junction"]
    );
    let taken_esc = taken_junctions(&events_esc);
    assert_eq!(taken_esc.len(), 1);
    assert_eq!(taken_esc[0].label(), "gate.escalated -> recover");
    assert_eq!(taken_esc[0].rule_id, "gate__R-HARD-ESC");

    // Hard stop rule (`next == "stop"`) MUST NOT record any junction selection.
    mk_hard_router("hold");
    let bundle_stop = fx.compile("recipes/hard-junc", None).unwrap();
    let repo_stop = tmp.path().join("repo-stop");
    init_repo(&repo_stop);
    let (status_stop, events_stop) = run_bundle(bundle_stop, &repo_stop, "run-hard-stop");
    assert_eq!(status_stop, Status::Stopped);
    assert!(taken_junctions(&events_stop).is_empty());
}

#[test]
fn outer_chain_seat_override_fans_out_across_specialized_nested_junction_instances() {
    let fx = setup_diamond_fixture("fast");
    fx.add_leaf_stage("post-r", "finalize", leaf_outline(&["release"], &["final"]));
    fx.add_chain(
        "outer-linear-diamond",
        json!({
            "name": "outer-linear-diamond",
            "stages": [
                {"id": "inner", "recipe": "diamond", "continue_on": "done"},
                {"id": "post", "recipe": "post-r"}
            ]
        }),
    );
    let req = CrewRequest::from_cli(
        None,
        &["inner__build__implement=override-worker".to_string()],
        &[],
    )
    .unwrap();
    let bundle = fx
        .compile("recipes/outer-linear-diamond", req.as_ref())
        .unwrap();
    let crew_bindings = bundle.manifest["crew"]["bindings"].as_object().unwrap();
    for expected in [
        "inner__build_arm1__implement",
        "inner__build_arm2__implement",
    ] {
        let rec = crew_bindings.get(expected).unwrap_or_else(|| {
            panic!("missing fanned-out crew binding for {expected}: {crew_bindings:?}")
        });
        assert_eq!(rec["agent"], "override-worker");
        assert!(bundle.seats.contains_key(expected));
    }
    assert!(!crew_bindings.contains_key("inner__build__implement"));
}

fn router_bundle_doc(name: &str, seats: Value) -> Value {
    json!({
        "name": name,
        "policy": "policy.json",
        "outline": {
            "needs": [],
            "endings": {
                "done": {"outputs": ["plan"]},
                "escalated": {"outputs": ["reason"]},
                "stop": {}
            }
        },
        "seats": seats
    })
}

fn write_verify_router(fx: &JunctionFixture, rework_before: &str, review_result: &str) {
    let dir = fx.path("recipes/verify-router");
    std::fs::create_dir_all(&dir).unwrap();
    fx.hire_exec_agent("vr-draft", "complete", false);
    fx.hire_exec_agent("vr-verify", "checks-good", false);
    fx.hire_exec_agent_with_before("vr-rework", rework_before, "complete", false);
    fx.hire_exec_agent("vr-review", review_result, true);
    write_json(
        &dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["draft", "verify", "rework", "review", "done", "escalated", "stop"],
            "initial": "draft",
            "terminal": ["done", "escalated", "stop"],
            "rules": [
                {"id": "D-OK", "from": "draft", "result": "complete", "next": "verify", "reason": "ok"},
                {"id": "D-STOP", "from": "draft", "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "V-OK", "from": "verify", "result": "checks-good", "next": "review", "reason": "verified"},
                {"id": "V-FAIL", "from": "verify", "result": "checks-bad", "next": "stop", "severity": "hard", "reason": "failed"},
                {"id": "RW-OK", "from": "rework", "result": "complete", "next": "review", "reason": "reworked"},
                {"id": "RW-STOP", "from": "rework", "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "ok"},
                {"id": "R-HARD-ESC", "from": "review", "result": "escalate", "when": {"visits_review_gte": 2}, "next": "escalated", "severity": "hard", "reason": "hard-escalate"},
                {"id": "R-ESC-REWORK", "from": "review", "result": "escalate", "next": "rework", "reason": "rework-before-escalate"},
                {"id": "R-STOP", "from": "review", "result": "hold", "when": {"visits_review_gte": 2}, "next": "stop", "severity": "hard", "reason": "stop"},
                {"id": "R-HOLD-REWORK", "from": "review", "result": "hold", "next": "rework", "reason": "rework-before-stop"}
            ]
        }),
    );
    write_json(
        &dir.join("bundle.json"),
        &router_bundle_doc(
            "verify-router",
            json!({
                "draft": {"agent": "vr-draft", "results": ["complete", "broken"]},
                "verify": {"agent": "vr-verify", "results": ["checks-good", "checks-bad"]},
                "rework": {"agent": "vr-rework", "results": ["complete", "broken"]},
                "review": {"agent": "vr-review", "results": ["clean", "escalate", "hold"]}
            }),
        ),
    );
}

fn init_rust_repo(dir: &Path) {
    init_repo(dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "pub fn verified() {}\n").unwrap();
    for args in [
        &["add", "src/lib.rs"][..],
        &["commit", "-q", "-m", "add lib.rs"],
    ] {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success());
    }
}

#[test]
fn hard_non_stop_junction_rule_enforces_verified_candidate_hold() {
    own_home!();
    let fx = JunctionFixture::new();
    add_hard_escalation_chain(&fx, "verify-hard-junc", "verify-router");
    let tmp = tempfile::tempdir().unwrap();
    let drift_script =
        "printf 'pub fn drifted() {}\n' >> src/lib.rs && git add src/lib.rs && git commit -qm drift";

    // 1. Clean candidate after verify: hard non-stop rule advances into recover and records selection.
    write_verify_router(&fx, ":", "escalate");
    let clean_bundle = fx.compile("recipes/verify-hard-junc", None).unwrap();
    let clean_repo = tmp.path().join("repo-clean");
    init_rust_repo(&clean_repo);
    let (clean_status, clean_events) = run_bundle(clean_bundle, &clean_repo, "run-vh-clean");
    assert_eq!(clean_status, Status::Completed);
    assert!(clean_events.iter().any(|ev| {
        ev.event_type == brokkr_core::EventType::TransitionDecided
            && ev.payload["from"] == "gate__verify"
            && ev.payload["inputs"].get("verified_candidate").is_some()
    }));
    let taken_clean = taken_junctions(&clean_events);
    assert_eq!(taken_clean.len(), 1);
    assert_eq!(taken_clean[0].label(), "gate.escalated -> recover");

    // 2. Tracked Rust file mutated after verify: hard non-stop rule MUST park on candidate drift.
    write_verify_router(&fx, drift_script, "escalate");
    let drift_bundle = fx.compile("recipes/verify-hard-junc", None).unwrap();
    let drift_repo = tmp.path().join("repo-drift");
    init_rust_repo(&drift_repo);
    let (drift_status, drift_events) = run_bundle(drift_bundle, &drift_repo, "run-vh-drift");
    assert_eq!(drift_status, Status::AwaitingOperator);
    let parked_decision = drift_events
        .iter()
        .rev()
        .find(|ev| ev.event_type == brokkr_core::EventType::TransitionDecided)
        .expect("parked decision event");
    assert_eq!(parked_decision.payload["rule_id"], "gate__R-HARD-ESC");
    assert_eq!(parked_decision.payload["next"], Value::Null);
    assert_eq!(
        parked_decision.payload["problem"],
        "candidate differs from the journaled verified HEAD/tree or is dirty"
    );
    assert!(
        taken_junctions(&drift_events).is_empty(),
        "parked candidate drift must not advance or record a junction selection"
    );

    // 3. Hard stop (`next == "stop"`) over a drifted tree still stops cleanly without parking.
    write_verify_router(&fx, drift_script, "hold");
    let stop_bundle = fx.compile("recipes/verify-hard-junc", None).unwrap();
    let stop_repo = tmp.path().join("repo-stop");
    init_rust_repo(&stop_repo);
    let (stop_status, stop_events) = run_bundle(stop_bundle, &stop_repo, "run-vh-stop");
    assert_eq!(stop_status, Status::Stopped);
    assert!(taken_junctions(&stop_events).is_empty());
}

// Replay a real run up to the consumer's entry, then change the candidate
// between effects. This keeps the gate's own worktree checks out of the way
// of the decision that must hold to the earlier verification.
fn run_after_candidate_drift(
    bundle: Bundle,
    repo: &Path,
    label: &str,
    phase: &str,
    drift_script: &str,
) -> (Status, Vec<brokkr_core::EventEnvelope>) {
    let (_, original) = run_bundle(bundle.clone(), repo, &format!("{label}-clean"));
    let entered = original
        .iter()
        .position(|event| {
            event.event_type == brokkr_core::EventType::PhaseEntered
                && event.payload["phase"] == phase
        })
        .unwrap_or_else(|| panic!("clean run did not enter {phase}"));
    let journal = original[..=entered]
        .iter()
        .map(|event| serde_json::to_string(event).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let db = repo.parent().unwrap().join(format!("{label}.db"));
    let mut store = Store::open(&db).unwrap();
    store
        .import_run(
            &journal,
            &serde_json::from_value(bundle.manifest.clone()).unwrap(),
            Path::new("candidate-prefix.ndjson"),
        )
        .unwrap();

    let drift = std::process::Command::new("sh")
        .args(["-c", drift_script])
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        drift.status.success(),
        "candidate drift: {}",
        String::from_utf8_lossy(&drift.stderr)
    );
    let mut engine =
        Engine::resume(store, bundle, &original[0].run_id, Some(repo.to_path_buf())).unwrap();
    drive_and_replay(&mut engine)
}

fn assert_candidate_parked(events: &[brokkr_core::EventEnvelope], phase: &str) {
    let decision = events
        .iter()
        .find(|ev| {
            ev.event_type == brokkr_core::EventType::TransitionDecided
                && ev.payload["from"] == phase
        })
        .unwrap_or_else(|| panic!("missing decision from {phase}"));
    assert_eq!(decision.payload["next"], Value::Null);
    assert_eq!(
        decision.payload["problem"],
        "candidate differs from the journaled verified HEAD/tree or is dirty"
    );
}

fn assert_working_stop_holds_candidate(fx: &JunctionFixture, tmp: &Path, drift_script: &str) {
    // 1. Standalone machine where `"stop"` is a working seat (terminal = ["done"]):
    // a hard `review -> stop` transition over a drifted tree MUST park instead of entering `stop`.
    let ws_dir = fx.path("recipes/working-stop");
    std::fs::create_dir_all(&ws_dir).unwrap();
    fx.hire_exec_agent("ws-verify", "checks-good", false);
    fx.hire_exec_agent("ws-review", "halt", true);
    fx.hire_exec_agent("ws-stop", "complete", false);
    write_json(
        &ws_dir.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["verify", "review", "stop", "done"],
            "initial": "verify",
            "terminal": ["done"],
            "rules": [
                {"id": "V-OK", "from": "verify", "result": "checks-good", "next": "review", "reason": "ok"},
                {"id": "R-HARD-WORK-STOP", "from": "review", "result": "halt", "next": "stop", "severity": "hard", "reason": "to-working-stop"},
                {"id": "S-OK", "from": "stop", "result": "complete", "next": "done", "reason": "done"}
            ]
        }),
    );
    write_json(
        &ws_dir.join("bundle.json"),
        &json!({
            "name": "working-stop",
            "policy": "policy.json",
            "seats": {
                "verify": {"agent": "ws-verify", "results": ["checks-good"]},
                "review": {"agent": "ws-review", "results": ["halt"]},
                "stop": {"agent": "ws-stop", "results": ["complete"]}
            }
        }),
    );
    let ws_bundle = fx.compile("recipes/working-stop", None).unwrap();
    let ws_repo = tmp.join("repo-ws");
    init_rust_repo(&ws_repo);
    let (ws_status, ws_events) = run_after_candidate_drift(
        ws_bundle,
        &ws_repo,
        "run-working-stop",
        "review",
        drift_script,
    );
    assert_eq!(ws_status, Status::AwaitingOperator);
    assert_candidate_parked(&ws_events, "review");
    assert!(
        !ws_events.iter().any(|ev| {
            ev.event_type == brokkr_core::EventType::PhaseEntered && ev.payload["phase"] == "stop"
        }),
        "hard transition to non-terminal working seat `stop` must park on drift"
    );
}

fn setup_cross_stage_verify_chain(fx: &JunctionFixture) {
    // Cross-stage junction `a__verify -> b__review` (stage `b` has no `b__verify` seat):
    // both `b__review` and downstream `b__ship` must hold to `a__verify`'s witness.
    let stage_a = fx.path("recipes/cross-a");
    std::fs::create_dir_all(&stage_a).unwrap();
    fx.hire_exec_agent("ca-prepare", "complete", false);
    fx.hire_exec_agent("ca-verify", "checks-good", false);
    write_json(
        &stage_a.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["prepare", "verify", "verified", "stop"],
            "initial": "prepare",
            "terminal": ["verified", "stop"],
            "rules": [
                {"id": "A-P-OK", "from": "prepare", "result": "complete", "next": "verify", "reason": "verify"},
                {"id": "A-V-OK", "from": "verify", "result": "checks-good", "next": "verified", "reason": "ok"},
                {"id": "A-V-BAD", "from": "verify", "result": "checks-bad", "next": "stop", "severity": "hard", "reason": "stop"}
            ]
        }),
    );
    write_json(
        &stage_a.join("bundle.json"),
        &json!({
            "name": "cross-a",
            "protected_phase": "verify",
            "policy": "policy.json",
            "outline": {"needs": [], "endings": {"verified": {"outputs": ["candidate"]}, "stop": {}}},
            "seats": {
                "prepare": {"agent": "ca-prepare", "results": ["complete"]},
                "verify": {"agent": "ca-verify", "results": ["checks-good", "checks-bad"]}
            }
        }),
    );
    fx.add_chain(
        "cross-verify-chain",
        json!({
            "name": "cross-verify-chain",
            "stages": [
                {"id": "a", "recipe": "cross-a", "junction": {"on_ending": {"verified": {"stage": "b"}}}},
                {"id": "b", "recipe": "cross-b"}
            ]
        }),
    );
}

fn write_cross_stage_consumer(fx: &JunctionFixture, review_result: &str) {
    let stage_b = fx.path("recipes/cross-b");
    std::fs::create_dir_all(&stage_b).unwrap();
    fx.hire_exec_agent("cb-review", review_result, true);
    fx.hire_exec_agent("cb-ship", "shipped", false);
    fx.hire_exec_agent("cb-recover", "complete", false);
    // A gate at stage entry only compiles when that stage has no successful
    // terminal that entry admission could reach without entering the gate.
    write_json(
        &stage_b.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["review", "ship", "recover", "stop"],
            "initial": "review",
            "terminal": ["stop"],
            "rules": [
                {"id": "B-R-OK", "from": "review", "result": "clean", "next": "ship", "reason": "ok"},
                {"id": "B-R-ESC", "from": "review", "result": "escalate", "next": "recover", "severity": "hard", "reason": "esc"},
                {"id": "B-S-OK", "from": "ship", "result": "shipped", "next": "recover", "reason": "done"},
                {"id": "B-X-STOP", "from": "recover", "result": "complete", "next": "stop", "severity": "hard", "reason": "stop"}
            ]
        }),
    );
    write_json(
        &stage_b.join("bundle.json"),
        &json!({
            "name": "cross-b",
            "policy": "policy.json",
            "outline": {
                "needs": ["candidate"],
                "endings": {"stop": {}}
            },
            "seats": {
                "review": {"agent": "cb-review", "results": ["clean", "escalate"]},
                "ship": {"agent": "cb-ship", "results": ["shipped"]},
                "recover": {"agent": "cb-recover", "results": ["complete"]}
            }
        }),
    );
}

#[test]
fn working_seat_named_stop_and_cross_stage_verify_junction_enforce_candidate_hold() {
    own_home!();
    let fx = JunctionFixture::new();
    let tmp = tempfile::tempdir().unwrap();
    let drift_script =
        "printf 'pub fn drifted() {}\n' >> src/lib.rs && git add src/lib.rs && git commit -qm drift";

    assert_working_stop_holds_candidate(&fx, tmp.path(), drift_script);
    setup_cross_stage_verify_chain(&fx);

    // 2a. Drift before `b__review` decides hard `b__review -> b__recover`: parks on `a__verify`'s witness.
    write_cross_stage_consumer(&fx, "escalate");
    let b_rev_drift = fx.compile("recipes/cross-verify-chain", None).unwrap();
    let repo_a = tmp.path().join("repo-cross-rev");
    init_rust_repo(&repo_a);
    let (st_a, ev_a) = run_after_candidate_drift(
        b_rev_drift,
        &repo_a,
        "run-cross-rev",
        "b__review",
        drift_script,
    );
    assert_eq!(st_a, Status::AwaitingOperator);
    assert_candidate_parked(&ev_a, "b__review");

    // 2b. Clean `b__review`, drift before `b__ship`: walks across protected `b__review` to `a__verify` and parks.
    write_cross_stage_consumer(&fx, "clean");
    let b_ship_drift = fx.compile("recipes/cross-verify-chain", None).unwrap();
    let repo_b = tmp.path().join("repo-cross-ship");
    init_rust_repo(&repo_b);
    let (st_b, ev_b) = run_after_candidate_drift(
        b_ship_drift,
        &repo_b,
        "run-cross-ship",
        "b__ship",
        drift_script,
    );
    assert_eq!(st_b, Status::AwaitingOperator);
    assert_candidate_parked(&ev_b, "b__ship");
}
