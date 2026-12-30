//! Unit and runtime-integration tests for launch-time crew binding
//! (decision 0136, Slice 1).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use brokkr_core::crew::{CrewBindingOrigin, CrewFileKind, CrewManifestRecord, RecipeIdentity};
use brokkr_store::Store;
use serde_json::{json, Value};

use brokkr_runtime::bundle::{Bundle, CompileError, SeatBody};
use brokkr_runtime::bundle::{CrewError, CrewRequest, CrewSource};
use brokkr_runtime::engine::{Engine, EngineError};
use brokkr_runtime::launch::{BundleSource, LaunchRequest, NewRun, QueuedLaunch, RunMap};

struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        for dir in [
            "agents/charters",
            "adapters",
            "crews",
            "recipes/base",
            "recipes/derived",
            "recipes/panel",
        ] {
            std::fs::create_dir_all(r.join(dir)).unwrap();
        }
        Self::write_adapters(r);
        Self::write_agents(r);
        Self::write_recipes(r);
        Self { root }
    }

    fn write_adapters(r: &Path) {
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let mut claude: Value = serde_json::from_str(
            &std::fs::read_to_string(workspace.join("adapters/claude.json")).unwrap(),
        )
        .unwrap();
        claude["models"]["flash"] = json!({"id": "claude-flash-test", "tier": "provisional"});
        std::fs::write(
            r.join("adapters/claude.json"),
            serde_json::to_string_pretty(&claude).unwrap(),
        )
        .unwrap();
        std::fs::copy(
            workspace.join("adapters/exec.json"),
            r.join("adapters/exec.json"),
        )
        .unwrap();
    }

    fn write_agents(r: &Path) {
        std::fs::write(r.join("agents/charters/work.md"), "# Work charter\n").unwrap();
        std::fs::write(r.join("agents/charters/alt.md"), "# Alt work charter\n").unwrap();
        std::fs::write(r.join("agents/charters/review.md"), "# Review charter\n").unwrap();

        let agents = [
            (
                "worker",
                json!({
                    "description": "Base implementer role.",
                    "charter": "charters/work.md",
                    "models": ["opus"],
                    "efforts": {"opus": "high"},
                    "limits": {"max_attempts": 2, "timeout_seconds": 1800}
                }),
            ),
            (
                "alt-worker",
                json!({
                    "description": "Alternate implementer role.",
                    "charter": "charters/alt.md",
                    "models": ["sonnet"],
                    "efforts": {"sonnet": "medium"},
                    "limits": {"max_attempts": 4, "timeout_seconds": 900}
                }),
            ),
            (
                "reviewer",
                json!({
                    "description": "Gate reviewer role.",
                    "charter": "charters/review.md",
                    "models": ["fable"],
                    "efforts": {"fable": "xhigh"}
                }),
            ),
            (
                "member-a",
                json!({
                    "description": "Panel reviewer A.",
                    "charter": "charters/review.md",
                    "models": ["fable"],
                    "efforts": {"fable": "high"},
                    "results": ["clean", "residual", "security-hold"]
                }),
            ),
            (
                "member-b",
                json!({
                    "description": "Panel reviewer B.",
                    "charter": "charters/review.md",
                    "models": ["opus"],
                    "efforts": {"opus": "high"},
                    "results": ["clean", "residual", "security-hold"]
                }),
            ),
        ];
        for (name, doc) in agents {
            std::fs::write(
                r.join(format!("agents/{name}.json")),
                serde_json::to_string_pretty(&doc).unwrap(),
            )
            .unwrap();
        }
    }

    fn write_recipes(r: &Path) {
        let policy = json!({
            "schema": "forge.phase-machine/v2",
            "phases": ["implement", "review", "done", "stop"],
            "initial": "implement",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "IMP-DONE", "from": "implement", "result": "complete", "next": "review", "reason": "proceed to review"},
                {"id": "IMP-FAIL", "from": "implement", "result": "broken", "next": "stop", "severity": "hard", "reason": "broken implementation"},
                {"id": "REV-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "review clean"},
                {"id": "REV-RES", "from": "review", "result": "residual", "next": "implement", "reason": "fix review findings"},
                {"id": "REV-SEC", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "security hold"}
            ]
        });
        let base_bundle = json!({
            "name": "base",
            "description": "Base recipe.",
            "policy": "policy.json",
            "seats": {
                "implement": {"agent": "worker", "results": ["complete", "broken"]},
                "review": {"class": "gate", "agent": "reviewer", "results": ["clean", "residual"]}
            }
        });
        let derived_bundle = json!({
            "name": "derived",
            "description": "Derived recipe overriding implement.",
            "extends": "base",
            "override": {"bundle": ["description"], "seats": ["implement"]},
            "seats": {
                "implement": {"agent": "alt-worker", "results": ["complete", "broken"]}
            }
        });
        let panel_bundle = json!({
            "name": "panel",
            "description": "Panel review recipe with inline implement.",
            "policy": "policy.json",
            "seats": {
                "implement": {
                    "role": "work.md",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]},
                    "results": ["complete", "broken"]
                },
                "review": {
                    "aggregate": "review-panel",
                    "inputs": ["has_security_residual", "max_residual_severity"],
                    "results": ["clean", "residual", "security-hold"],
                    "panel": {
                        "alpha": {"class": "gate", "agent": "member-a"},
                        "beta": {"class": "gate", "agent": "member-b"}
                    }
                }
            }
        });
        std::fs::write(
            r.join("recipes/base/policy.json"),
            serde_json::to_string_pretty(&policy).unwrap(),
        )
        .unwrap();
        std::fs::write(
            r.join("recipes/base/bundle.json"),
            serde_json::to_string_pretty(&base_bundle).unwrap(),
        )
        .unwrap();
        std::fs::write(
            r.join("recipes/derived/bundle.json"),
            serde_json::to_string_pretty(&derived_bundle).unwrap(),
        )
        .unwrap();
        std::fs::write(r.join("recipes/panel/work.md"), "# Inline work\n").unwrap();
        std::fs::write(
            r.join("recipes/panel/policy.json"),
            serde_json::to_string_pretty(&policy).unwrap(),
        )
        .unwrap();
        std::fs::write(
            r.join("recipes/panel/bundle.json"),
            serde_json::to_string_pretty(&panel_bundle).unwrap(),
        )
        .unwrap();
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn write_crew(&self, name: &str, body: Value) -> PathBuf {
        let p = self.path().join(format!("crews/{name}.json"));
        std::fs::write(&p, serde_json::to_string_pretty(&body).unwrap()).unwrap();
        p
    }

    fn compile(&self, recipe: &str, crew: Option<&CrewRequest>) -> Result<Bundle, CompileError> {
        Bundle::compile_with_crew(
            &self.path().join(format!("recipes/{recipe}")),
            &self.path().join("agents"),
            &self.path().join("adapters"),
            crew,
        )
    }
}

fn single_candidates<'a>(
    bundle: &'a Bundle,
    seat: &str,
) -> &'a [brokkr_runtime::agents::Candidate] {
    match &bundle.seats[seat].body {
        SeatBody::Invocation(brokkr_runtime::bundle::Invocation::Single { candidates, .. }) => {
            candidates
        }
        other => panic!("expected single invocation for seat '{seat}', got {other:?}"),
    }
}

#[test]
fn named_crew_and_explicit_path_both_resolve_and_pin() {
    let fx = Fixture::new();
    let crew_path = fx.write_crew(
        "fast",
        json!({
            "name": "fast",
            "description": "Fast work crew.",
            "seats": {
                "implement": {
                    "models": ["sonnet"],
                    "efforts": {"sonnet": "low"},
                    "limits": {"max_attempts": 5, "timeout_seconds": 1200}
                }
            }
        }),
    );

    let unbound = fx.compile("base", None).unwrap();
    assert!(unbound.manifest.get("crew").is_none());

    let by_name_req = CrewRequest::from_cli(Some("fast"), &[], &[])
        .unwrap()
        .unwrap();
    let by_name = fx.compile("base", Some(&by_name_req)).unwrap();

    // Base agent charter is preserved while model, effort, and limits change.
    let cands = single_candidates(&by_name, "implement");
    assert_eq!(cands[0].agent, "worker");
    assert_eq!(cands[0].model, "sonnet");
    assert_eq!(cands[0].effort.as_deref(), Some("low"));
    assert_eq!(by_name.seats["implement"].limits.max_attempts, 5);
    assert_eq!(by_name.seats["implement"].limits.timeout_seconds, 1200);
    assert_eq!(
        by_name.manifest["agents"]["implement"]["charter_digest"],
        unbound.manifest["agents"]["implement"]["charter_digest"]
    );
    assert_ne!(by_name.manifest_digest(), unbound.manifest_digest());

    let pin: CrewManifestRecord = serde_json::from_value(by_name.manifest["crew"].clone()).unwrap();
    assert_eq!(pin.name.as_deref(), Some("fast"));
    assert_eq!(pin.source.as_ref().unwrap().kind, CrewFileKind::Library);
    assert_eq!(
        pin.bindings["implement"].origin,
        CrewBindingOrigin::CrewFile
    );
    assert_eq!(
        pin.bindings["implement"].models.as_deref(),
        Some(&["sonnet".to_string()][..])
    );

    // Explicit path resolution.
    let explicit_req = CrewRequest::from_cli(Some(crew_path.to_str().unwrap()), &[], &[])
        .unwrap()
        .unwrap();
    let by_path = fx.compile("base", Some(&explicit_req)).unwrap();
    let path_pin: CrewManifestRecord =
        serde_json::from_value(by_path.manifest["crew"].clone()).unwrap();
    assert_eq!(path_pin.source.as_ref().unwrap().kind, CrewFileKind::Path);
    assert_eq!(path_pin.base_recipe_digest, pin.base_recipe_digest);
    assert_eq!(single_candidates(&by_path, "implement")[0].model, "sonnet");
}

#[test]
fn agent_swap_and_inline_to_agent_swap_work_cleanly() {
    let fx = Fixture::new();
    let req = CrewRequest::from_cli(None, &["implement=alt-worker".to_string()], &[])
        .unwrap()
        .unwrap();
    let bound = fx.compile("base", Some(&req)).unwrap();
    let cands = single_candidates(&bound, "implement");
    assert_eq!(cands[0].agent, "alt-worker");
    assert_eq!(cands[0].model, "sonnet");
    assert_eq!(bound.seats["implement"].limits.max_attempts, 4);
    assert_eq!(bound.seats["implement"].limits.timeout_seconds, 900);

    // Also swap an inline seat (panel's implement) to a named agent + overlay,
    // and bind a panel member by `<seat>:<member>`.
    let inline_req = CrewRequest::from_cli(
        None,
        &[
            "implement=agent=worker,models=sonnet,effort=low".to_string(),
            "review:alpha=models=opus,efforts=opus:high".to_string(),
        ],
        &[],
    )
    .unwrap()
    .unwrap();
    let panel = fx.compile("panel", Some(&inline_req)).unwrap();
    assert_eq!(single_candidates(&panel, "implement")[0].agent, "worker");
    assert_eq!(single_candidates(&panel, "implement")[0].model, "sonnet");
    assert_eq!(
        single_candidates(&panel, "implement")[0].effort.as_deref(),
        Some("low")
    );
    assert_eq!(panel.manifest["agents"]["review:alpha"]["model"], "opus");
}

#[test]
fn precedence_is_extends_then_crew_then_seat_with_whole_seat_replacement() {
    let fx = Fixture::new();
    fx.write_crew(
        "panel-crew",
        json!({
            "name": "panel-crew",
            "seats": {
                "implement": {
                    "models": ["opus"],
                    "efforts": {"opus": "low"},
                    "limits": {"max_attempts": 7, "timeout_seconds": 300}
                },
                "review": {
                    "models": ["opus"],
                    "efforts": {"opus": "high"}
                }
            }
        }),
    );
    // `derived` extends `base` and overrides implement -> alt-worker (sonnet, max_attempts=4).
    // `--crew panel-crew` binds implement -> opus (low, max_attempts=7) and review -> opus.
    // `--seat implement=models=sonnet,efforts=sonnet:high` replaces `--crew`'s implement wholesale
    // (so max_attempts reverts to alt-worker's 4, NOT leaked from panel-crew's 7).
    let req = CrewRequest::from_cli(
        Some("panel-crew"),
        &["implement=models=sonnet,efforts=sonnet:high".to_string()],
        &[],
    )
    .unwrap()
    .unwrap();
    let compiled = fx.compile("derived", Some(&req)).unwrap();
    let imp = single_candidates(&compiled, "implement");
    assert_eq!(imp[0].agent, "alt-worker");
    assert_eq!(imp[0].model, "sonnet");
    assert_eq!(imp[0].effort.as_deref(), Some("high"));
    assert_eq!(compiled.seats["implement"].limits.max_attempts, 4);

    let rev = single_candidates(&compiled, "review");
    assert_eq!(rev[0].model, "opus");

    let pin: CrewManifestRecord =
        serde_json::from_value(compiled.manifest["crew"].clone()).unwrap();
    assert_eq!(pin.bindings["implement"].origin, CrewBindingOrigin::CliFlag);
    assert_eq!(pin.bindings["review"].origin, CrewBindingOrigin::CrewFile);
    assert_eq!(pin.label(), "panel-crew (+implement)");
}

#[test]
fn fail_closed_refusals_cover_invalid_crew_files_and_flags() {
    let fx = Fixture::new();

    // 1. Unknown seat in crew file.
    fx.write_crew("bad-seat", json!({"seats": {"ghost": {"agent": "worker"}}}));
    let req = CrewRequest::from_cli(Some("bad-seat"), &[], &[])
        .unwrap()
        .unwrap();
    match fx.compile("base", Some(&req)) {
        Err(CompileError::Crew(CrewError::UnknownSeats { unknown, .. })) => {
            assert_eq!(unknown, vec!["ghost".to_string()]);
        }
        other => panic!("expected UnknownSeats, got {other:?}"),
    }

    // 2. Unknown key in crew file.
    fx.write_crew(
        "bad-key",
        json!({"seats": {"implement": {"agent": "worker"}}, "mystery": true}),
    );
    let req = CrewRequest::from_cli(Some("bad-key"), &[], &[])
        .unwrap()
        .unwrap();
    match fx.compile("base", Some(&req)) {
        Err(CompileError::Crew(CrewError::ParseCrewFile { reason, .. })) => {
            assert!(
                reason.contains("unknown field `mystery`"),
                "reason: {reason}"
            );
        }
        other => panic!("expected ParseCrewFile for unknown key, got {other:?}"),
    }

    // 3. Duplicate JSON key in crew file (strict JSON).
    std::fs::write(
        fx.path().join("crews/dup-json.json"),
        r#"{"seats":{"implement":{"agent":"worker"},"implement":{"agent":"alt-worker"}}}"#,
    )
    .unwrap();
    let req = CrewRequest::from_cli(Some("dup-json"), &[], &[])
        .unwrap()
        .unwrap();
    match fx.compile("base", Some(&req)) {
        Err(CompileError::Crew(CrewError::StrictJson { reason, .. })) => {
            assert!(reason.contains("written twice"), "reason: {reason}");
        }
        other => panic!("expected StrictJson for duplicate key, got {other:?}"),
    }

    // 4. Missing crew file.
    let req = CrewRequest::from_cli(Some("does-not-exist"), &[], &[])
        .unwrap()
        .unwrap();
    match fx.compile("base", Some(&req)) {
        Err(CompileError::Crew(CrewError::MissingCrewFile { path })) => {
            assert!(path.ends_with("crews/does-not-exist.json"));
        }
        other => panic!("expected MissingCrewFile, got {other:?}"),
    }

    // 5. Duplicate --seat CLI binding.
    match CrewRequest::from_cli(
        None,
        &[
            "implement=worker".to_string(),
            "implement=alt-worker".to_string(),
        ],
        &[],
    ) {
        Err(CrewError::DuplicateSeatFlag { seat }) => assert_eq!(seat, "implement"),
        other => panic!("expected DuplicateSeatFlag, got {other:?}"),
    }
}

#[test]
fn fail_closed_refusals_enforce_gate_and_site_shape_invariants() {
    let fx = Fixture::new();

    // 6. Non-judge model bound to a gate seat MUST be refused.
    let non_judge_req = CrewRequest::from_cli(
        None,
        &["review=models=sonnet,efforts=sonnet:high".to_string()],
        &[],
    )
    .unwrap()
    .unwrap();
    match fx.compile("base", Some(&non_judge_req)) {
        Err(CompileError::Invalid(msg)) => {
            assert!(
                msg.contains("judge") || msg.contains("gate"),
                "expected gate/judge refusal, got: {msg}"
            );
        }
        other => panic!("expected gate/judge refusal for non-judge model, got {other:?}"),
    }

    // 7. Provisional model bound to a gate seat MUST be refused.
    let prov_req = CrewRequest::from_cli(
        None,
        &["review=models=flash,efforts=flash:high".to_string()],
        &[],
    )
    .unwrap()
    .unwrap();
    assert!(matches!(
        fx.compile("base", Some(&prov_req)),
        Err(CompileError::Invalid(_) | CompileError::Provisional(_))
    ));

    // 8. Inline seat given models without agent -> InlineRequiresAgent.
    let inline_err = CrewRequest::from_cli(
        None,
        &["implement=models=sonnet,efforts=sonnet:high".to_string()],
        &[],
    )
    .unwrap()
    .unwrap();
    assert!(matches!(
        fx.compile("panel", Some(&inline_err)),
        Err(CompileError::Crew(CrewError::InlineRequiresAgent { site })) if site == "implement"
    ));

    // 9. Panel container seat given agent -> ContainerSite.
    let container_err = CrewRequest::from_cli(None, &["review=reviewer".to_string()], &[])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("panel", Some(&container_err)),
        Err(CompileError::Crew(CrewError::ContainerSite { site, shape: "panel" }))
            if site == "review"
    ));

    // 10. Panel member given limits -> MemberLimits.
    let member_limits_err =
        CrewRequest::from_cli(None, &["review:alpha=max_attempts=3".to_string()], &[])
            .unwrap()
            .unwrap();
    assert!(matches!(
        fx.compile("panel", Some(&member_limits_err)),
        Err(CompileError::Crew(CrewError::MemberLimits { site })) if site == "review:alpha"
    ));
}

#[test]
fn egress_agent_pins_leave_the_crew_base_recipe_unchanged() {
    let fx = Fixture::new();
    let crew = CrewRequest::from_cli(None, &["implement=max_attempts=3".to_string()], &[])
        .unwrap()
        .unwrap();
    let compile = |agent: &str, host: &str| {
        let path = fx.root.path().join(format!("agents/{agent}.json"));
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        doc["hands"] = json!({"kind":"workspace","egress":{"rules":[{"host":host}]}});
        std::fs::write(path, doc.to_string()).unwrap();
        fx.compile("base", Some(&crew)).unwrap()
    };
    let first = compile("worker", "api.example.test");
    let second = compile("reviewer", "docs.example.test");
    assert_ne!(
        first.manifest["files"]["./@egress/implement"],
        second.manifest["files"]["./@egress/review"]
    );
    assert!(first.manifest["crew"]["base_recipe_digest"].is_string());
    assert_eq!(
        first.manifest["crew"]["base_recipe_digest"],
        second.manifest["crew"]["base_recipe_digest"]
    );
}

#[test]
fn resume_accepts_matching_crew_and_refuses_crew_drift() {
    let fx = Fixture::new();
    let alpha_path = fx.write_crew(
        "alpha",
        json!({"name": "alpha", "seats": {"implement": {"models": ["sonnet"], "efforts": {"sonnet": "low"}}}}),
    );
    fx.write_crew(
        "beta",
        json!({"name": "beta", "seats": {"implement": {"models": ["opus"], "efforts": {"opus": "high"}}}}),
    );

    let alpha_req = CrewRequest::from_cli(Some("alpha"), &[], &[])
        .unwrap()
        .unwrap();
    let beta_req = CrewRequest::from_cli(Some("beta"), &[], &[])
        .unwrap()
        .unwrap();

    let bundle_alpha = fx.compile("base", Some(&alpha_req)).unwrap();
    let bundle_beta = fx.compile("base", Some(&beta_req)).unwrap();
    let bundle_unbound = fx.compile("base", None).unwrap();

    // Base recipe digest matches an independent structural digest of the unbound recipe
    // across alpha and beta, and differs for a distinct recipe, while bundle digests differ.
    let structural_digest = |manifest: &Value| {
        brokkr_core::canonical::sha256_hex(&json!({
            "engine": manifest["engine"],
            "event_schema": manifest["event_schema"],
            "database_schema": manifest["database_schema"],
            "driver_protocol": manifest["driver_protocol"],
            "bundle_name": manifest["bundle_name"],
            "files": manifest["files"],
        }))
    };
    let expected_base_digest = structural_digest(&bundle_unbound.manifest);
    for bundle in [&bundle_alpha, &bundle_beta] {
        assert_eq!(
            bundle.manifest["crew"]["base_recipe_digest"],
            expected_base_digest
        );
    }
    let derived_unbound = fx.compile("derived", None).unwrap();
    let derived_alpha = fx.compile("derived", Some(&alpha_req)).unwrap();
    let expected_derived_digest = structural_digest(&derived_unbound.manifest);
    assert_eq!(
        derived_alpha.manifest["crew"]["base_recipe_digest"],
        expected_derived_digest
    );
    assert_ne!(expected_derived_digest, expected_base_digest);
    assert_ne!(
        bundle_alpha.manifest_digest(),
        bundle_beta.manifest_digest()
    );
    assert_ne!(
        bundle_alpha.manifest_digest(),
        bundle_unbound.manifest_digest()
    );

    let db = fx.path().join("forge.db");
    let store = Store::open(&db).unwrap();
    let engine = Engine::start(store, bundle_alpha, "crew-resume-test", None).unwrap();
    let run_id = engine.run_id.clone();
    drop(engine);

    // 1. Resume with matching crew succeeds.
    let recompiled = fx.compile("base", Some(&alpha_req)).unwrap();
    let resumed = Engine::resume(Store::open(&db).unwrap(), recompiled, &run_id, None);
    assert!(resumed.is_ok(), "matching crew must resume cleanly");
    drop(resumed);

    // 2. Resume with different crew refuses with crew drift diagnostic.
    match Engine::resume(Store::open(&db).unwrap(), bundle_beta, &run_id, None) {
        Err(EngineError::ManifestMismatch { detail, .. }) => {
            assert!(
                detail.contains("crew differs")
                    && detail.contains("alpha")
                    && detail.contains("beta"),
                "expected crew drift detail, got: {detail}"
            );
        }
        Err(other) => panic!("expected ManifestMismatch, got {other:?}"),
        Ok(_) => panic!("different crew must not resume"),
    }

    // 3. Resume with no crew refuses with crew drift diagnostic.
    match Engine::resume(Store::open(&db).unwrap(), bundle_unbound, &run_id, None) {
        Err(EngineError::ManifestMismatch { detail, .. }) => {
            assert!(
                detail.contains("crew differs") && detail.contains("no crew"),
                "expected missing crew drift detail, got: {detail}"
            );
        }
        Err(other) => panic!("expected ManifestMismatch, got {other:?}"),
        Ok(_) => panic!("unbound bundle must not resume a crew-bound run"),
    }

    // 4. Editing crews/alpha.json on disk refuses resume even with same --crew alpha flag.
    std::fs::write(
        &alpha_path,
        serde_json::to_string_pretty(&json!({
            "name": "alpha",
            "seats": {"implement": {"models": ["sonnet"], "efforts": {"sonnet": "high"}}}
        }))
        .unwrap(),
    )
    .unwrap();
    let edited = fx.compile("base", Some(&alpha_req)).unwrap();
    match Engine::resume(Store::open(&db).unwrap(), edited, &run_id, None) {
        Err(EngineError::ManifestMismatch { detail, .. }) => {
            assert!(detail.contains("crew differs"), "got: {detail}");
        }
        Err(other) => panic!("expected ManifestMismatch, got {other:?}"),
        Ok(_) => panic!("edited crew file must not resume"),
    }
}

#[test]
fn queued_launch_preserves_crew_and_anchors_explicit_paths() {
    let fx = Fixture::new();
    fx.write_crew(
        "fast",
        json!({"name": "fast", "seats": {"implement": {"models": ["sonnet"], "efforts": {"sonnet": "low"}}}}),
    );
    let crew_req = CrewRequest::from_cli(
        Some("crews/fast.json"),
        &["review=models=opus,efforts=opus:high".to_string()],
        &[],
    )
    .unwrap()
    .unwrap();
    let req = LaunchRequest {
        workspace: fx.path().to_path_buf(),
        bundle: BundleSource::Dir(fx.path().join("recipes/base")),
        shelf: None,
        journal: fx.path().join("forge.db"),
        repo: None,
        secrets: None,
        host_path: OsString::from("/usr/bin"),
        crew: Some(crew_req),
    };
    let run = NewRun {
        feature: "queued-crew".to_string(),
        map: RunMap::Unmapped,
        ..NewRun::default()
    };
    let queued = QueuedLaunch::of(&req, &run).unwrap();
    assert!(matches!(
        queued.crew.as_ref().and_then(|c| c.crew.as_ref()),
        Some(CrewSource::Path(p)) if p.is_absolute()
    ));
    let encoded = queued.encode().unwrap();
    let decoded = QueuedLaunch::decode(&encoded).unwrap();
    assert_eq!(decoded, queued);
    let (rebuilt_req, rebuilt_run) = decoded
        .rebuild(fx.path().join("forge.db"), OsString::from("/usr/bin"))
        .unwrap();
    let dir = rebuilt_req.bundle.resolve().unwrap();
    let compiled = brokkr_runtime::launch::compile_on_with_crew(
        &rebuilt_req.workspace,
        (&dir, None),
        None,
        rebuilt_req
            .repo
            .as_deref()
            .unwrap_or(&rebuilt_req.workspace),
        rebuilt_req.crew.as_ref(),
    )
    .unwrap();
    assert_eq!(rebuilt_run.feature, "queued-crew");
    assert_eq!(single_candidates(&compiled, "implement")[0].model, "sonnet");
    assert_eq!(single_candidates(&compiled, "review")[0].model, "opus");

    // Unbound queued launch omits "crew" completely (queued-launch/v1 compatible).
    let unbound_req = LaunchRequest { crew: None, ..req };
    let unbound_encoded = QueuedLaunch::of(&unbound_req, &run)
        .unwrap()
        .encode()
        .unwrap();
    let parsed: Value = serde_json::from_str(&unbound_encoded).unwrap();
    assert!(parsed.get("crew").is_none());
}

#[test]
fn overlays_and_crew_file_edge_cases_cover_efforts_paths_and_empty_request() {
    let fx = Fixture::new();

    // Empty CrewRequest leaves manifest["crew"] absent, matching unbound compile.
    let empty_req = CrewRequest::default();
    let unbound = fx.compile("base", None).unwrap();
    let with_empty = fx.compile("base", Some(&empty_req)).unwrap();
    assert!(with_empty.manifest.get("crew").is_none());
    assert_eq!(with_empty.manifest_digest(), unbound.manifest_digest());

    // Models-only overlay clears efforts; efforts-only and uniform-effort overlays
    // keep the base agent's models chain; mismatched effort refuses fail-closed.
    let models_only = CrewRequest::from_cli(None, &["implement=models=sonnet".to_string()], &[])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("base", Some(&models_only)),
        Err(CompileError::Invalid(ref msg)) if msg.contains("pins none")
    ));

    let efforts_only =
        CrewRequest::from_cli(None, &["implement=efforts=opus:low".to_string()], &[])
            .unwrap()
            .unwrap();
    let b_efforts = fx.compile("base", Some(&efforts_only)).unwrap();
    assert_eq!(single_candidates(&b_efforts, "implement")[0].model, "opus");
    assert_eq!(
        single_candidates(&b_efforts, "implement")[0]
            .effort
            .as_deref(),
        Some("low")
    );

    let uniform_only = CrewRequest::from_cli(None, &["implement=effort=medium".to_string()], &[])
        .unwrap()
        .unwrap();
    let b_uniform = fx.compile("base", Some(&uniform_only)).unwrap();
    assert_eq!(
        single_candidates(&b_uniform, "implement")[0]
            .effort
            .as_deref(),
        Some("medium")
    );

    let mismatched =
        CrewRequest::from_cli(None, &["implement=efforts=sonnet:low".to_string()], &[])
            .unwrap()
            .unwrap();
    assert!(matches!(
        fx.compile("base", Some(&mismatched)),
        Err(CompileError::Crew(CrewError::UnmatchedEffortModel { ref site, ref model, .. }))
            if site == "implement" && model == "sonnet"
    ));

    // CrewError on an extends-composed recipe passes through unwrapped.
    let unknown_on_derived = CrewRequest::from_cli(None, &["ghost=worker".to_string()], &[])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("derived", Some(&unknown_on_derived)),
        Err(CompileError::Crew(CrewError::UnknownSeats { ref unknown, .. }))
            if unknown == &["ghost".to_string()]
    ));
}

#[test]
fn crew_file_loading_refuses_bad_utf8_directory_empty_and_invalid_names() {
    let fx = Fixture::new();

    // Crew file loading edge cases: non-UTF-8, directory read error, empty seats,
    // library name mismatch, invalid declared name, stem-derived name, invalid stem,
    // and relative explicit path.
    let bad_utf8 = fx.path().join("crews/bad-utf8.json");
    std::fs::write(&bad_utf8, [0xff, 0xfe]).unwrap();
    assert!(matches!(
        fx.compile(
            "base",
            CrewRequest::from_cli(Some("bad-utf8"), &[], &[])
                .unwrap()
                .as_ref()
        ),
        Err(CompileError::Crew(CrewError::StrictJson { .. }))
    ));

    let dir_req = CrewRequest::from_cli(Some("./crews"), &[], &[])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("base", Some(&dir_req)),
        Err(CompileError::Crew(CrewError::ReadCrewFile { ref source, .. }))
            if source.kind() == std::io::ErrorKind::IsADirectory
    ));

    fx.write_crew("empty-seats", json!({"name": "empty-seats", "seats": {}}));
    assert!(matches!(
        fx.compile(
            "base",
            CrewRequest::from_cli(Some("empty-seats"), &[], &[])
                .unwrap()
                .as_ref()
        ),
        Err(CompileError::Crew(CrewError::EmptySeats { .. }))
    ));

    fx.write_crew(
        "wrong-name",
        json!({"name": "other", "seats": {"implement": {"models": ["sonnet"]}}}),
    );
    assert!(matches!(
        fx.compile("base", CrewRequest::from_cli(Some("wrong-name"), &[], &[]).unwrap().as_ref()),
        Err(CompileError::Crew(CrewError::NameMismatch { ref declared, ref expected, .. }))
            if declared == "other" && expected == "wrong-name"
    ));

    let bad_decl = fx.path().join("bad-decl.json");
    std::fs::write(
        &bad_decl,
        serde_json::to_vec(
            &json!({"name": "Bad_Name", "seats": {"implement": {"models": ["sonnet"]}}}),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(
        fx.compile("base", CrewRequest::from_cli(Some(bad_decl.to_str().unwrap()), &[], &[]).unwrap().as_ref()),
        Err(CompileError::Crew(CrewError::ParseCrewFile { ref reason, .. }))
            if reason.contains("Bad_Name")
    ));
}

#[test]
fn crew_file_loading_refuses_non_regular_files_without_blocking() {
    let fx = Fixture::new();

    // Non-regular files (FIFO with no writer, symlink to FIFO, character devices)
    // must refuse immediately without blocking or exhausting memory.
    let fifo_path = fx.path().join("hang.json");
    let mkfifo_status = std::process::Command::new("mkfifo")
        .arg(&fifo_path)
        .status()
        .unwrap();
    assert!(mkfifo_status.success(), "mkfifo {}", fifo_path.display());
    let fifo_link = fx.path().join("hang-link.json");
    std::os::unix::fs::symlink(&fifo_path, &fifo_link).unwrap();
    for special in ["./hang.json", "./hang-link.json", "/dev/zero", "/dev/null"] {
        let req = CrewRequest::from_cli(Some(special), &[], &[])
            .unwrap()
            .unwrap();
        let root = fx.path().to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = Bundle::compile_with_crew(
                &root.join("recipes/base"),
                &root.join("agents"),
                &root.join("adapters"),
                Some(&req),
            );
            let _ = tx.send(result);
        });
        let err = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap_or_else(|e| {
                panic!("compile did not refuse non-regular crew file {special} within 5s: {e}")
            })
            .unwrap_err();
        worker.join().unwrap();
        assert!(
            matches!(
                &err,
                CompileError::Crew(CrewError::ReadCrewFile { source, .. })
                    if source.kind() == std::io::ErrorKind::Unsupported
            ),
            "expected Unsupported ReadCrewFile for {special}, got {err:?}"
        );
    }
}

#[test]
fn explicit_path_crew_file_accepts_printable_stems_and_refuses_unusable_stems() {
    let fx = Fixture::new();
    let minimal_crew = serde_json::to_vec(&json!({
        "seats": {"implement": {"models": ["sonnet"], "efforts": {"sonnet": "low"}}}
    }))
    .unwrap();

    // Unusable stems (whitespace-only or containing control characters) refuse cleanly.
    for bad_name in ["   .json", "bad\tstem.json"] {
        let bad_path = fx.path().join(bad_name);
        std::fs::write(&bad_path, &minimal_crew).unwrap();
        let req = CrewRequest::from_cli(Some(bad_path.to_str().unwrap()), &[], &[])
            .unwrap()
            .unwrap();
        let err = fx.compile("base", Some(&req)).unwrap_err();
        assert!(
            matches!(
                &err,
                CompileError::Crew(CrewError::ParseCrewFile { ref reason, .. })
                    if reason.contains("filename stem")
            ),
            "expected filename stem refusal for {bad_name:?}, got {err:?}"
        );
    }

    // Explicit path with no 'name' key accepts printable stems (including uppercase
    // and underscores like ./Night_Shift.json) consistently across launch, anchor,
    // and resume.
    let night_shift = fx.path().join("Night_Shift.json");
    std::fs::write(&night_shift, &minimal_crew).unwrap();
    let rel_req = CrewRequest::from_cli(Some("./Night_Shift.json"), &[], &[])
        .unwrap()
        .unwrap();
    let by_rel = fx.compile("base", Some(&rel_req)).unwrap();
    let pin: CrewManifestRecord = serde_json::from_value(by_rel.manifest["crew"].clone()).unwrap();
    assert_eq!(pin.name.as_deref(), Some("Night_Shift"));
    assert_eq!(pin.label(), "Night_Shift");
    let anchored = rel_req.anchor(fx.path());
    let by_anchored = fx.compile("base", Some(&anchored)).unwrap();
    assert_eq!(by_anchored.manifest["crew"]["name"], "Night_Shift");

    // Leading and trailing whitespace in a filename stem is trimmed in the pinned name and label.
    let padded = fx.path().join(" padded .json");
    std::fs::write(&padded, &minimal_crew).unwrap();
    let padded_req = CrewRequest::from_cli(Some("./ padded .json"), &[], &[])
        .unwrap()
        .unwrap();
    let by_padded = fx.compile("base", Some(&padded_req)).unwrap();
    let padded_pin: CrewManifestRecord =
        serde_json::from_value(by_padded.manifest["crew"].clone()).unwrap();
    assert_eq!(padded_pin.name.as_deref(), Some("padded"));
    assert_eq!(padded_pin.label(), "padded");

    let db = fx.path().join("night-shift-resume.db");
    let engine = Engine::start(Store::open(&db).unwrap(), by_rel, "night-shift", None).unwrap();
    let run_id = engine.run_id.clone();
    drop(engine);
    let resumed_bundle = fx.compile("base", Some(&rel_req)).unwrap();
    assert!(
        Engine::resume(Store::open(&db).unwrap(), resumed_bundle, &run_id, None).is_ok(),
        "resume with ./Night_Shift.json must match launch pin"
    );
}

fn write_complex_recipe(fx: &Fixture) {
    // Recipe with sequence, select, and inline panel member to exercise every
    // nested site shape (StepShape, CaseShape, MemberShape).
    let complex_dir = fx.path().join("recipes/complex");
    std::fs::create_dir_all(&complex_dir).unwrap();
    std::fs::write(complex_dir.join("work.md"), "# Inline work\n").unwrap();
    std::fs::copy(
        fx.path().join("recipes/base/policy.json"),
        complex_dir.join("policy.json"),
    )
    .unwrap();
    let inline_cmd = json!({"role": "work.md", "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}});
    let complex_bundle = json!({
        "name": "complex",
        "description": "Complex recipe with select, sequence, and inline panel member.",
        "policy": "policy.json",
        "seats": {
            "implement": {
                "results": ["complete", "broken"],
                "sequence": [
                    {"name": "one", "agent": "reviewer", "results": ["complete", "broken"]},
                    {"name": "two", "role": "work.md", "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}}
                ]
            },
            "review": {
                "results": ["clean", "residual", "security-hold"],
                "inputs": ["has_security_residual", "max_residual_severity"],
                "select": {
                    "on": "strategy",
                    "cases": {
                        "chore": {"agent": "reviewer"},
                        "feature": inline_cmd,
                        "design": {
                            "aggregate": "review-panel",
                            "panel": {
                                "m1": {"role": "work.md", "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}},
                                "m2": {"agent": "member-a"}
                            }
                        },
                        "engine": {
                            "sequence": [
                                {"name": "s1", "agent": "reviewer", "results": ["clean", "residual", "security-hold"]},
                                {"name": "s2", "role": "work.md", "results": ["clean", "residual", "security-hold"], "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}},
                                {
                                    "name": "subpanel",
                                    "aggregate": "review-panel",
                                    "panel": {
                                        "p1": {"class": "work", "agent": "member-a"},
                                        "p2": {"class": "work", "agent": "member-b"}
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        }
    });
    std::fs::write(
        complex_dir.join("bundle.json"),
        serde_json::to_string_pretty(&complex_bundle).unwrap(),
    )
    .unwrap();
}

#[test]
fn nested_site_shapes_support_limits_promotion_and_container_refusals() {
    let fx = Fixture::new();

    // Limits-only bindings succeed on both Inline and Panel top-level seats.
    let limits_req = CrewRequest::from_cli(
        None,
        &[
            "implement=max_attempts=5".to_string(),
            "review=timeout_seconds=777".to_string(),
        ],
        &[],
    )
    .unwrap()
    .unwrap();
    let b_limits = fx.compile("panel", Some(&limits_req)).unwrap();
    assert_eq!(b_limits.seats["implement"].limits.max_attempts, 5);
    assert_eq!(b_limits.seats["review"].limits.timeout_seconds, 777);

    write_complex_recipe(&fx);

    let assert_container_refusals = |cases: &[(&str, &str)]| {
        for &(flag, expected_shape) in cases {
            let req = CrewRequest::from_cli(None, &[flag.to_string()], &[])
                .unwrap()
                .unwrap();
            let err = fx.compile("complex", Some(&req)).unwrap_err();
            assert!(
                matches!(&err, CompileError::Crew(CrewError::ContainerSite { shape, .. }) if *shape == expected_shape),
                "flag {flag} returned {err:?}"
            );
        }
    };

    // Top-level Sequence and Select seats refuse execution bindings.
    assert_container_refusals(&[
        ("implement=worker", "sequence"),
        ("review=reviewer", "select"),
    ]);

    // Nested Select cases, Panel members, and Sequence steps: promote inline -> agent
    // and bind agent-backed nested sites cleanly.
    let ok_nested = CrewRequest::from_cli(
        None,
        &[
            "implement:one=models=sonnet,effort=low".to_string(),
            "implement:two=reviewer".to_string(),
            "review:chore=models=fable,effort=high".to_string(),
            "review:feature=reviewer".to_string(),
            "review:design:m1=member-a".to_string(),
            "review:engine:s2=reviewer".to_string(),
        ],
        &[],
    )
    .unwrap()
    .unwrap();
    let compiled = fx.compile("complex", Some(&ok_nested)).unwrap();
    assert_eq!(
        compiled.manifest["agents"]["implement:two"]["agent"],
        "reviewer"
    );
    assert_eq!(
        compiled.manifest["agents"]["review:feature"]["agent"],
        "reviewer"
    );
    assert_eq!(
        compiled.manifest["agents"]["review:design:m1"]["agent"],
        "member-a"
    );
    assert_eq!(
        compiled.manifest["agents"]["review:engine:s2"]["agent"],
        "reviewer"
    );

    // Nested inline site refuses models-only without agent; nested containers refuse
    // execution bindings.
    let inline_err =
        CrewRequest::from_cli(None, &["review:feature=models=sonnet".to_string()], &[])
            .unwrap()
            .unwrap();
    assert!(matches!(
        fx.compile("complex", Some(&inline_err)),
        Err(CompileError::Crew(CrewError::InlineRequiresAgent { ref site }))
            if site == "review:feature"
    ));

    assert_container_refusals(&[
        ("review:design=reviewer", "panel"),
        ("review:engine=reviewer", "sequence"),
        ("review:engine:subpanel=reviewer", "panel"),
    ]);
}

#[test]
fn resume_from_unbound_run_refuses_added_crew() {
    let fx = Fixture::new();
    let unbound = fx.compile("base", None).unwrap();
    fx.write_crew(
        "fast",
        json!({"name": "fast", "seats": {"implement": {"models": ["sonnet"], "efforts": {"sonnet": "low"}}}}),
    );
    let fast_req = CrewRequest::from_cli(Some("fast"), &[], &[]).unwrap();
    let bound = fx.compile("base", fast_req.as_ref()).unwrap();
    let db = fx.path().join("unbound-resume.db");
    let engine =
        Engine::start(Store::open(&db).unwrap(), unbound, "unbound feature", None).unwrap();
    let run_id = engine.run_id.clone();
    drop(engine);
    match Engine::resume(Store::open(&db).unwrap(), bound, &run_id, None) {
        Err(EngineError::ManifestMismatch { detail, .. }) => {
            assert!(
                detail.contains("pinned no crew") && detail.contains("fast"),
                "expected added crew drift detail, got: {detail}"
            );
        }
        Err(other) => panic!("expected ManifestMismatch, got {other:?}"),
        Ok(_) => panic!("crew-bound bundle must not resume an unbound run"),
    }
}

fn write_eval_recipe(fx: &Fixture, agent: &str, models: &[&str], efforts: Value) {
    std::fs::write(
        fx.path().join(format!("agents/{agent}.json")),
        serde_json::to_string_pretty(&json!({
            "description": "Multi-model eval implementer.",
            "charter": "charters/work.md",
            "models": models,
            "efforts": efforts
        }))
        .unwrap(),
    )
    .unwrap();
    let eval_dir = fx.path().join("recipes/eval-one");
    std::fs::create_dir_all(&eval_dir).unwrap();
    std::fs::copy(
        fx.path().join("recipes/base/policy.json"),
        eval_dir.join("policy.json"),
    )
    .unwrap();
    std::fs::write(
        eval_dir.join("bundle.json"),
        serde_json::to_string_pretty(&json!({
            "name": "eval-one",
            "description": "Single recipe for model matrix eval.",
            "policy": "policy.json",
            "seats": {
                "implement": {"agent": agent, "results": ["complete", "broken"]},
                "review": {"class": "gate", "agent": "reviewer", "results": ["clean", "residual"]}
            }
        }))
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn declared_model_override_pins_within_agent_models_inherits_effort_and_refuses_undeclared() {
    let fx = Fixture::new();
    write_eval_recipe(
        &fx,
        "multi-worker",
        &["fable", "opus", "sonnet"],
        json!({"fable": "xhigh", "opus": "high", "sonnet": "low"}),
    );
    let unbound = fx.compile("eval-one", None).unwrap();
    let expected_base = brokkr_core::crew::base_recipe_digest(&unbound.manifest, None);

    let mut bundles = Vec::new();
    for (model, effort) in [("fable", "xhigh"), ("opus", "high"), ("sonnet", "low")] {
        let req = CrewRequest::from_cli(None, &[], &[format!("implement={model}")])
            .unwrap()
            .unwrap();
        let bundle = fx.compile("eval-one", Some(&req)).unwrap();
        let candidates = single_candidates(&bundle, "implement");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].model, model);
        assert_eq!(candidates[0].effort.as_deref(), Some(effort));

        let pin: CrewManifestRecord =
            serde_json::from_value(bundle.manifest["crew"].clone()).unwrap();
        assert_eq!(pin.base_recipe_digest, expected_base);
        assert_eq!(pin.label(), format!("implement={model}"));
        let rec = &pin.bindings["implement"];
        assert_eq!(rec.origin, CrewBindingOrigin::ModelFlag);
        assert_eq!(rec.models.as_deref(), Some(&[model.to_string()][..]));
        assert_eq!(
            rec.efforts
                .as_ref()
                .and_then(|e| e.get(model))
                .map(String::as_str),
            Some(effort)
        );
        let id_bundle = RecipeIdentity::of_manifest(&bundle.manifest);
        assert!(id_bundle.same_recipe(&RecipeIdentity::of_manifest(&unbound.manifest)));
        bundles.push(bundle);
    }

    for i in 0..bundles.len() {
        for j in (i + 1)..bundles.len() {
            assert_ne!(bundles[i].manifest_digest(), bundles[j].manifest_digest());
            assert!(RecipeIdentity::of_manifest(&bundles[i].manifest)
                .same_recipe(&RecipeIdentity::of_manifest(&bundles[j].manifest)));
        }
    }
    let other = fx.compile("base", None).unwrap();
    assert!(!RecipeIdentity::of_manifest(&bundles[0].manifest)
        .same_recipe(&RecipeIdentity::of_manifest(&other.manifest)));

    let undeclared = CrewRequest::from_cli(None, &[], &["implement=haiku".to_string()])
        .unwrap()
        .unwrap();
    match fx.compile("eval-one", Some(&undeclared)) {
        Err(CompileError::Crew(CrewError::UndeclaredModelOverride {
            site,
            agent,
            model,
            declared,
        })) => {
            assert_eq!(site, "implement");
            assert_eq!(agent, "multi-worker");
            assert_eq!(model, "haiku");
            assert_eq!(declared, vec!["fable", "opus", "sonnet"]);
        }
        other => panic!("expected UndeclaredModelOverride, got {other:?}"),
    }
}

#[test]
fn declared_model_override_keeps_missing_effort_and_enforces_gate_and_site_shapes() {
    let fx = Fixture::new();
    write_eval_recipe(
        &fx,
        "no-effort-worker",
        &["opus", "sonnet"],
        json!({"opus": "high"}),
    );
    let missing_effort = CrewRequest::from_cli(None, &[], &["implement=sonnet".to_string()])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("eval-one", Some(&missing_effort)),
        Err(CompileError::Invalid(ref msg)) if msg.contains("pins none")
    ));

    std::fs::write(
        fx.path().join("agents/provisional-worker.json"),
        serde_json::to_string_pretty(&json!({
            "description": "Worker declaring opus and provisional flash.",
            "charter": "charters/work.md",
            "models": ["opus", "flash"],
            "efforts": {"opus": "high", "flash": "low"}
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        fx.path().join("agents/gate-multi.json"),
        serde_json::to_string_pretty(&json!({
            "description": "Gate declaring fable and sonnet.",
            "charter": "charters/review.md",
            "models": ["fable", "sonnet"],
            "efforts": {"fable": "xhigh", "sonnet": "high"}
        }))
        .unwrap(),
    )
    .unwrap();
    let checked_dir = fx.path().join("recipes/checked");
    std::fs::create_dir_all(&checked_dir).unwrap();
    std::fs::copy(
        fx.path().join("recipes/base/policy.json"),
        checked_dir.join("policy.json"),
    )
    .unwrap();
    std::fs::write(
        checked_dir.join("bundle.json"),
        serde_json::to_string_pretty(&json!({
            "name": "checked",
            "description": "Policy check recipe.",
            "policy": "policy.json",
            "seats": {
                "implement": {"agent": "provisional-worker", "results": ["complete", "broken"]},
                "review": {"class": "gate", "agent": "gate-multi", "results": ["clean", "residual"]}
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let prov = CrewRequest::from_cli(None, &[], &["implement=flash".to_string()])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("checked", Some(&prov)),
        Err(CompileError::Provisional(ref err)) if err.to_string().contains("flash")
    ));

    let non_judge = CrewRequest::from_cli(
        None,
        &[],
        &["implement=opus".to_string(), "review=sonnet".to_string()],
    )
    .unwrap()
    .unwrap();
    assert!(matches!(
        fx.compile("checked", Some(&non_judge)),
        Err(CompileError::Invalid(ref msg)) if msg.contains("judge") || msg.contains("gate")
    ));

    let inline_req = CrewRequest::from_cli(None, &[], &["implement=opus".to_string()])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("panel", Some(&inline_req)),
        Err(CompileError::Crew(CrewError::InlineRequiresAgent { ref site })) if site == "implement"
    ));
    let container_req = CrewRequest::from_cli(None, &[], &["review=fable".to_string()])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("panel", Some(&container_req)),
        Err(CompileError::Crew(CrewError::ContainerSite { ref site, shape: "panel" })) if site == "review"
    ));
    let unknown_req = CrewRequest::from_cli(None, &[], &["ghost=opus".to_string()])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("base", Some(&unknown_req)),
        Err(CompileError::Crew(CrewError::UnknownSeats { ref unknown, .. }))
            if unknown == &["ghost".to_string()]
    ));
}

#[test]
fn declared_model_override_refuses_crew_conflict_and_allows_disjoint_crew() {
    let fx = Fixture::new();
    // Combining --model with a --crew that already binds that seat (e.g. swapping its agent
    // or pinning limits) refuses fail-closed instead of silently dropping the crew binding.
    fx.write_crew(
        "swap",
        json!({"name": "swap", "seats": {
            "implement": {
                "agent": "worker",
                "models": ["sonnet"],
                "efforts": {"sonnet": "low"},
                "limits": {"max_attempts": 2}
            },
            "review": {"models": ["fable"], "efforts": {"fable": "high"}}
        }}),
    );
    let conflicting = CrewRequest::from_cli(Some("swap"), &[], &["implement=opus".to_string()])
        .unwrap()
        .unwrap();
    assert!(matches!(
        fx.compile("base", Some(&conflicting)),
        Err(CompileError::Crew(CrewError::ConflictingModelAndCrew { ref seat }))
            if seat == "implement"
    ));

    // Combining --model with a --crew on disjoint seats keeps both cleanly.
    fx.write_crew(
        "review-only",
        json!({"name": "review-only", "seats": {
            "review": {"models": ["fable"], "efforts": {"fable": "high"}}
        }}),
    );
    let combo = CrewRequest::from_cli(Some("review-only"), &[], &["implement=opus".to_string()])
        .unwrap()
        .unwrap();
    let combo_bundle = fx.compile("base", Some(&combo)).unwrap();
    let pin: CrewManifestRecord =
        serde_json::from_value(combo_bundle.manifest["crew"].clone()).unwrap();
    assert_eq!(pin.label(), "review-only (+implement)");
    assert_eq!(
        pin.bindings["implement"].origin,
        CrewBindingOrigin::ModelFlag
    );
    assert_eq!(pin.bindings["review"].origin, CrewBindingOrigin::CrewFile);
}

#[test]
fn declared_model_override_resume_drift_and_queue_round_trip() {
    let fx = Fixture::new();
    let model_req = CrewRequest::from_cli(None, &[], &["implement=opus".to_string()])
        .unwrap()
        .unwrap();
    let started_bundle = fx.compile("base", Some(&model_req)).unwrap();
    let db = fx.path().join("model-resume.db");
    let engine = Engine::start(
        Store::open(&db).unwrap(),
        started_bundle,
        "model-resume-feature",
        None,
    )
    .unwrap();
    let run_id = engine.run_id.clone();
    drop(engine);

    let same = fx.compile("base", Some(&model_req)).unwrap();
    assert!(Engine::resume(Store::open(&db).unwrap(), same, &run_id, None).is_ok());

    let unbound = fx.compile("base", None).unwrap();
    match Engine::resume(Store::open(&db).unwrap(), unbound, &run_id, None) {
        Err(EngineError::ManifestMismatch { detail, .. }) => {
            assert!(
                detail.contains("--crew/--seat/--model") && detail.contains("implement=opus"),
                "expected model drift detail, got: {detail}"
            );
        }
        Err(other) => panic!("expected ManifestMismatch, got {other:?}"),
        Ok(_) => panic!("unbound bundle must not resume a model-overridden run"),
    }

    let seat_instead =
        CrewRequest::from_cli(None, &["implement=model=opus,effort=high".to_string()], &[])
            .unwrap()
            .unwrap();
    let seat_bundle = fx.compile("base", Some(&seat_instead)).unwrap();
    assert!(matches!(
        Engine::resume(Store::open(&db).unwrap(), seat_bundle, &run_id, None),
        Err(EngineError::ManifestMismatch { .. })
    ));

    let launch_req = LaunchRequest {
        workspace: fx.path().to_path_buf(),
        bundle: BundleSource::Recipe {
            name: "base".to_string(),
            recipes_dir: fx.path().join("recipes"),
        },
        shelf: None,
        journal: fx.path().join("forge.db"),
        repo: None,
        secrets: None,
        host_path: OsString::from("/usr/bin"),
        crew: Some(model_req.clone()),
    };
    let new_run = NewRun {
        feature: "queued-model-override".to_string(),
        map: RunMap::Unmapped,
        ..NewRun::default()
    };
    let queued = QueuedLaunch::of(&launch_req, &new_run).unwrap();
    let encoded = queued.encode().unwrap();
    let decoded = QueuedLaunch::decode(&encoded).unwrap();
    assert_eq!(decoded.crew, Some(model_req));
}

#[test]
fn pin_container_profile_refreshes_crew_base_recipe_digest_for_standalone_and_chain() {
    use brokkr_hands::hands::ContainerProfile;

    let fx = Fixture::new();
    write_eval_recipe(
        &fx,
        "multi-worker",
        &["opus", "sonnet"],
        json!({"opus": "high", "sonnet": "low"}),
    );
    let profile_a = ContainerProfile {
        network_isolated: Some(true),
        ..Default::default()
    };
    let profile_b = ContainerProfile {
        network_isolated: Some(true),
        workspace_scratch: Some(true),
        ..Default::default()
    };

    let req_opus = CrewRequest::from_cli(None, &[], &["implement=opus".to_string()])
        .unwrap()
        .unwrap();
    let req_sonnet = CrewRequest::from_cli(None, &[], &["implement=sonnet".to_string()])
        .unwrap()
        .unwrap();

    let mut unbound_a = fx.compile("eval-one", None).unwrap();
    let mut unbound_b = fx.compile("eval-one", None).unwrap();
    let mut opus_a = fx.compile("eval-one", Some(&req_opus)).unwrap();
    let mut sonnet_a = fx.compile("eval-one", Some(&req_sonnet)).unwrap();
    let mut sonnet_b = fx.compile("eval-one", Some(&req_sonnet)).unwrap();
    let pre_pin_digest = opus_a
        .crew_record
        .as_ref()
        .expect("bound crew_record")
        .base_recipe_digest
        .clone();

    unbound_a.pin_container_profile(profile_a.clone());
    unbound_b.pin_container_profile(profile_b.clone());
    opus_a.pin_container_profile(profile_a.clone());
    sonnet_a.pin_container_profile(profile_a.clone());
    sonnet_b.pin_container_profile(profile_a.clone());
    sonnet_b.pin_container_profile(profile_b.clone());

    let expected_a = brokkr_core::crew::base_recipe_digest(&unbound_a.manifest, None);
    assert_ne!(expected_a, pre_pin_digest);
    assert_eq!(
        opus_a.crew_record.as_ref().unwrap().base_recipe_digest,
        expected_a
    );
    assert_eq!(opus_a.manifest["crew"]["base_recipe_digest"], expected_a);

    let id_unbound_a = RecipeIdentity::of_manifest(&unbound_a.manifest);
    let id_unbound_b = RecipeIdentity::of_manifest(&unbound_b.manifest);
    let id_opus_a = RecipeIdentity::of_manifest(&opus_a.manifest);
    let id_sonnet_a = RecipeIdentity::of_manifest(&sonnet_a.manifest);
    let id_sonnet_b = RecipeIdentity::of_manifest(&sonnet_b.manifest);

    assert!(id_opus_a.same_recipe(&id_unbound_a));
    assert!(id_opus_a.same_recipe(&id_sonnet_a));
    assert!(!id_opus_a.same_recipe(&id_sonnet_b));
    assert!(!id_opus_a.same_recipe(&id_unbound_b));

    // Chain bundle refreshes crew.base_recipe_digest including `chain_state.record`.
    let chain_dir = fx.path().join("recipes/chain-container");
    std::fs::create_dir_all(&chain_dir).unwrap();
    std::fs::write(
        chain_dir.join("bundle.json"),
        serde_json::to_string_pretty(&json!({
            "name": "chain-container",
            "stages": [
                {"id": "first", "recipe": "base"},
                {"id": "second", "recipe": "base"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let chain_req = CrewRequest::from_cli(None, &[], &["first__implement=opus".to_string()])
        .unwrap()
        .unwrap();
    let mut chain_unbound_a = fx.compile("chain-container", None).unwrap();
    let mut chain_bound_a = fx.compile("chain-container", Some(&chain_req)).unwrap();
    let mut chain_bound_b = fx.compile("chain-container", Some(&chain_req)).unwrap();
    chain_unbound_a.pin_container_profile(profile_a.clone());
    chain_bound_a.pin_container_profile(profile_a);
    chain_bound_b.pin_container_profile(profile_b);

    let id_chain_unbound_a = RecipeIdentity::of_manifest(&chain_unbound_a.manifest);
    let id_chain_bound_a = RecipeIdentity::of_manifest(&chain_bound_a.manifest);
    let id_chain_bound_b = RecipeIdentity::of_manifest(&chain_bound_b.manifest);
    assert!(id_chain_bound_a.same_recipe(&id_chain_unbound_a));
    assert!(!id_chain_bound_a.same_recipe(&id_chain_bound_b));
}
