use std::collections::BTreeMap;

use brokkr_core::chain::{
    ChainManifestRecord, ChainStageInstanceRecord, ChainStageRecord, JunctionTarget, RecipeOutline,
    StageJunctionRecord,
};
use serde_json::json;

use super::*;
use crate::bundle::chain::diff::manifest_diff;

fn stage(id: &str, continue_on: Option<&str>, junction: Option<StageJunctionSpec>) -> StageSpec {
    StageSpec {
        id: id.into(),
        recipe: format!("{id}-recipe"),
        crew: None,
        continue_on: continue_on.map(str::to_string),
        junction,
    }
}

fn arm_stage(target: &str, crew: Option<&str>) -> JunctionArmSpec {
    JunctionArmSpec {
        stage: Some(target.into()),
        end: None,
        crew: crew.map(str::to_string),
    }
}

fn arm_end(terminal: &str, crew: Option<&str>) -> JunctionArmSpec {
    JunctionArmSpec {
        stage: None,
        end: Some(terminal.into()),
        crew: crew.map(str::to_string),
    }
}

fn jspec(arms: impl IntoIterator<Item = (&'static str, JunctionArmSpec)>) -> StageJunctionSpec {
    StageJunctionSpec {
        on_ending: arms.into_iter().map(|(k, v)| (k.into(), v)).collect(),
    }
}

#[test]
fn parse_chain_junctions_refuses_every_schema_and_target_violation() {
    // Both continue_on and junction refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage(
                "a",
                Some("done"),
                Some(jspec([("done", arm_stage("b", None))])),
            ),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(err, ChainError::ContinueOnWithJunction { ref stage, .. } if stage == "a"));

    // Implicit fallthrough in junction chain refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage(
                "a",
                None,
                Some(jspec([
                    ("fast", arm_stage("b", None)),
                    ("deep", arm_stage("d", None)),
                ])),
            ),
            stage("b", None, None),
            stage("d", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ChainError::ImplicitFallthroughInJunctionChain { ref stage, ref next_stage, .. }
            if stage == "b" && next_stage == "d"
    ));

    // Empty junction refused.
    let err = parse_chain_junctions(
        "c",
        &[stage("a", None, Some(jspec([]))), stage("b", None, None)],
    )
    .unwrap_err();
    assert!(matches!(err, ChainError::EmptyJunction { ref stage, .. } if stage == "a"));

    // Routing on "stop" refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage("a", None, Some(jspec([("stop", arm_stage("b", None))]))),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(err, ChainError::JunctionOnStop { ref stage, .. } if stage == "a"));

    // Ambiguous target (both stage and end) refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage(
                "a",
                None,
                Some(jspec([(
                    "done",
                    JunctionArmSpec {
                        stage: Some("b".into()),
                        end: Some("done".into()),
                        crew: None,
                    },
                )])),
            ),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(err, ChainError::JunctionArmAmbiguous { ref ending, .. } if ending == "done"));

    // Missing target (neither stage nor end) refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage(
                "a",
                None,
                Some(jspec([(
                    "done",
                    JunctionArmSpec {
                        stage: None,
                        end: None,
                        crew: None,
                    },
                )])),
            ),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(
        matches!(err, ChainError::JunctionArmMissingTarget { ref ending, .. } if ending == "done")
    );
}

#[test]
fn parse_chain_junctions_refuses_target_self_loop_and_end_arm_violations() {
    // Self-loop refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage("a", None, Some(jspec([("done", arm_stage("a", None))]))),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(err, ChainError::JunctionSelfLoop { ref stage, .. } if stage == "a"));

    // Unknown target stage refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage("a", None, Some(jspec([("done", arm_stage("ghost", None))]))),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(
        matches!(err, ChainError::UnknownJunctionTarget { ref target, .. } if target == "ghost")
    );

    // End arm with crew refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage(
                "a",
                None,
                Some(jspec([("done", arm_end("done", Some("fast")))])),
            ),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(err, ChainError::JunctionEndWithCrew { ref ending, .. } if ending == "done"));

    // End arm targeting "stop" refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage("a", None, Some(jspec([("done", arm_end("stop", None))]))),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(err, ChainError::JunctionEndStop { ref ending, .. } if ending == "done"));

    // Invalid terminal grammar refused.
    let err = parse_chain_junctions(
        "c",
        &[
            stage(
                "a",
                None,
                Some(jspec([("done", arm_end("bad__term", None))])),
            ),
            stage("b", None, None),
        ],
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ChainError::InvalidJunctionTerminal { ref terminal, .. } if terminal == "bad__term"
    ));
}

#[test]
fn verify_stage_graph_enforces_strict_dag_and_reachability() {
    // 2-stage cycle: a -> b -> a
    let stages_cycle = vec![
        stage("a", None, Some(jspec([("done", arm_stage("b", None))]))),
        stage("b", None, Some(jspec([("done", arm_stage("a", None))]))),
    ];
    let parsed = parse_chain_junctions("c", &stages_cycle).unwrap();
    let err = verify_stage_graph("c", &stages_cycle, &parsed).unwrap_err();
    assert!(matches!(err, ChainError::StageGraphCycle { ref cycle, .. } if cycle == "a -> b -> a"));

    // 3-stage cycle with linear prefix: a --continue_on--> b -> c -> b
    let stages_cycle3 = vec![
        stage("a", Some("done"), None),
        stage("b", None, Some(jspec([("done", arm_stage("c", None))]))),
        stage("c", None, Some(jspec([("done", arm_stage("b", None))]))),
    ];
    let parsed = parse_chain_junctions("c", &stages_cycle3).unwrap();
    let err = verify_stage_graph("c", &stages_cycle3, &parsed).unwrap_err();
    assert!(matches!(err, ChainError::StageGraphCycle { ref cycle, .. } if cycle == "b -> c -> b"));

    // Unreachable dead stage: a -> end:done, b unreachable
    let stages_dead = vec![
        stage("a", None, Some(jspec([("done", arm_end("done", None))]))),
        stage("b", None, None),
    ];
    let parsed = parse_chain_junctions("c", &stages_dead).unwrap();
    let err = verify_stage_graph("c", &stages_dead, &parsed).unwrap_err();
    assert!(matches!(err, ChainError::UnreachableStage { ref stage, .. } if stage == "b"));

    // Valid diamond DAG with duplicate edges to same target deduplicated in adjacency:
    // a --(x, y)--> b, a --(z)--> c, b --(done)--> c
    let stages_diamond = vec![
        stage(
            "a",
            None,
            Some(jspec([
                ("x", arm_stage("b", Some("fast"))),
                ("y", arm_stage("b", Some("frontier"))),
                ("z", arm_stage("c", None)),
            ])),
        ),
        stage("b", None, Some(jspec([("done", arm_stage("c", None))]))),
        stage("c", None, None),
    ];
    let parsed = parse_chain_junctions("c", &stages_diamond).unwrap();
    let topo = verify_stage_graph("c", &stages_diamond, &parsed).unwrap();
    assert_eq!(topo, vec!["a", "b", "c"]);
}

fn stage_manifest(
    junction: Option<StageJunctionRecord>,
    instances: Vec<ChainStageInstanceRecord>,
) -> serde_json::Value {
    let stage = ChainStageRecord {
        id: "a".into(),
        recipe: "a-r".into(),
        base_recipe_digest: "a".repeat(64),
        stage_digest: "b".repeat(64),
        continue_on: None,
        junction,
        crew_name: None,
        crew_digest: None,
        phases: vec!["a__work".into()],
        protected_phases: vec!["a__work".into()],
        stages: Vec::new(),
        instances,
    };
    json!({ "chain": ChainManifestRecord {
        stages: vec![stage],
        outline: RecipeOutline::default(),
    } })
}

fn done_junction(target: JunctionTarget) -> StageJunctionRecord {
    StageJunctionRecord {
        on_ending: BTreeMap::from([("done".into(), target)]),
    }
}

fn build_target(crew: &str, crew_digest: &str, stage_digest: &str) -> JunctionTarget {
    JunctionTarget::Stage {
        stage: "build".into(),
        instance: None,
        crew_name: Some(crew.into()),
        crew_digest: Some(crew_digest.repeat(64)),
        stage_digest: Some(stage_digest.repeat(64)),
    }
}

#[test]
fn manifest_diff_diagnoses_every_junction_and_instance_drift() {
    let arm_a = done_junction(build_target("fast", "1", "2"));

    // Added / removed junction table.
    let no_j = stage_manifest(None, vec![]);
    let with_j = stage_manifest(Some(arm_a.clone()), vec![]);
    assert!(manifest_diff(&no_j, &with_j)
        .unwrap()
        .contains("added a junction table"));
    assert!(manifest_diff(&with_j, &no_j)
        .unwrap()
        .contains("removed its junction table"));

    // Endings set changed.
    let arm_extra = StageJunctionRecord {
        on_ending: BTreeMap::from([
            (
                "blocked".into(),
                JunctionTarget::End {
                    terminal: "blocked".into(),
                },
            ),
            ("done".into(), arm_a.on_ending["done"].clone()),
        ]),
    };
    assert!(
        manifest_diff(&with_j, &stage_manifest(Some(arm_extra), vec![]))
            .unwrap()
            .contains("junction endings changed")
    );

    // Target changed (stage -> end or different stage).
    let arm_end_j = done_junction(JunctionTarget::End {
        terminal: "done".into(),
    });
    assert!(
        manifest_diff(&with_j, &stage_manifest(Some(arm_end_j), vec![]))
            .unwrap()
            .contains("target changed")
    );
}

#[test]
fn manifest_diff_diagnoses_junction_crew_digest_and_instance_drift() {
    let with_j = stage_manifest(Some(done_junction(build_target("fast", "1", "2"))), vec![]);

    // Bound crew changed on same target stage.
    let arm_crew_diff = done_junction(build_target("frontier", "9", "2"));
    assert!(
        manifest_diff(&with_j, &stage_manifest(Some(arm_crew_diff), vec![]))
            .unwrap()
            .contains("bound crew changed")
    );

    // Same target stage & crew, stage digest changed.
    let arm_digest_diff = done_junction(build_target("fast", "1", "8"));
    assert!(
        manifest_diff(&with_j, &stage_manifest(Some(arm_digest_diff), vec![]))
            .unwrap()
            .contains("digest changed")
    );

    // Specialized instances changed.
    let inst1 = ChainStageInstanceRecord {
        instance: "a_arm1".into(),
        stage_digest: "1".repeat(64),
        crew_name: Some("fast".into()),
        crew_digest: Some("2".repeat(64)),
        phases: vec!["a_arm1__work".into()],
        protected_phases: vec!["a_arm1__work".into()],
        stages: Vec::new(),
    };
    let inst2 = ChainStageInstanceRecord {
        stage_digest: "9".repeat(64),
        ..inst1.clone()
    };
    assert!(manifest_diff(
        &stage_manifest(None, vec![inst1]),
        &stage_manifest(None, vec![inst2]),
    )
    .unwrap()
    .contains("crew-specialized arm instances changed"));
}

#[test]
fn merge_all_instances_propagates_missing_stage_files_error() {
    let (_lib, mut no_files) = super::super::tests::compiled_plain_bundle();
    no_files.manifest.as_object_mut().unwrap().remove("files");
    let mut merged =
        crate::bundle::chain::flatten::MergedState::new(Path::new("/tmp"), Origin::Library, 1);
    let err = flatten::merge_all_instances(
        "demo",
        vec![CompiledInstance {
            stage_id: "a".into(),
            instance_id: "a".into(),
            bundle: no_files,
            top_level_sites: BTreeSet::new(),
        }],
        &mut merged,
    )
    .err()
    .expect("missing files map must refuse");
    assert!(matches!(
        err,
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::MissingStageFiles { chain, stage } if chain == "demo" && stage == "a")
    ));
}

#[test]
fn junction_errors_and_diff_messages_have_no_double_spaces() {
    let errors: Vec<ChainError> = vec![
        ChainError::ContinueOnWithJunction {
            chain: "c".into(),
            stage: "s".into(),
        },
        ChainError::EmptyJunction {
            chain: "c".into(),
            stage: "s".into(),
        },
        ChainError::JunctionOnStop {
            chain: "c".into(),
            stage: "s".into(),
        },
        ChainError::JunctionEndStop {
            chain: "c".into(),
            stage: "s".into(),
            ending: "e".into(),
        },
        ChainError::JunctionEndWithCrew {
            chain: "c".into(),
            stage: "s".into(),
            ending: "e".into(),
        },
        ChainError::InvalidJunctionTerminal {
            chain: "c".into(),
            stage: "s".into(),
            ending: "e".into(),
            terminal: "bad__end".into(),
        },
        ChainError::JunctionArmAmbiguous {
            chain: "c".into(),
            stage: "s".into(),
            ending: "e".into(),
        },
        ChainError::JunctionArmMissingTarget {
            chain: "c".into(),
            stage: "s".into(),
            ending: "e".into(),
        },
        ChainError::UnknownJunctionTarget {
            chain: "c".into(),
            stage: "s".into(),
            ending: "e".into(),
            target: "t".into(),
        },
        ChainError::JunctionSelfLoop {
            chain: "c".into(),
            stage: "s".into(),
            ending: "e".into(),
        },
        ChainError::ImplicitFallthroughInJunctionChain {
            chain: "c".into(),
            stage: "s".into(),
            next_stage: "n".into(),
        },
        ChainError::StageGraphCycle {
            chain: "c".into(),
            cycle: "a -> b -> a".into(),
        },
        ChainError::UnreachableStage {
            chain: "c".into(),
            stage: "s".into(),
        },
        ChainError::UnknownJunctionEnding {
            chain: "c".into(),
            stage: "s".into(),
            recipe: "r".into(),
            ending: "e".into(),
            available: vec!["done".into()],
        },
        ChainError::MissingJunctionEnding {
            chain: "c".into(),
            stage: "s".into(),
            recipe: "r".into(),
            ending: "e".into(),
        },
    ];
    for err in &errors {
        let msg = err.to_string();
        assert!(
            !msg.contains("  "),
            "double space in ChainError Display: {msg:?}"
        );
    }
}

#[test]
fn junction_diff_messages_have_no_double_spaces() {
    let mk = |target: JunctionTarget| {
        json!({
            "chain": ChainManifestRecord {
                stages: vec![ChainStageRecord {
                    id: "a".into(),
                    recipe: "r".into(),
                    base_recipe_digest: "0".repeat(64),
                    stage_digest: "0".repeat(64),
                    continue_on: None,
                    junction: Some(StageJunctionRecord {
                        on_ending: BTreeMap::from([("done".into(), target)]),
                    }),
                    crew_name: None,
                    crew_digest: None,
                    phases: vec!["a__work".into()],
                    protected_phases: vec!["a__work".into()],
                    stages: Vec::new(),
                    instances: Vec::new(),
                }],
                outline: RecipeOutline::default(),
            }
        })
    };
    let crew_a = mk(JunctionTarget::Stage {
        stage: "b".into(),
        instance: None,
        crew_name: Some("c1".into()),
        crew_digest: Some("1".repeat(64)),
        stage_digest: Some("2".repeat(64)),
    });
    let crew_b = mk(JunctionTarget::Stage {
        stage: "b".into(),
        instance: None,
        crew_name: Some("c2".into()),
        crew_digest: Some("3".repeat(64)),
        stage_digest: Some("2".repeat(64)),
    });
    let digest_b = mk(JunctionTarget::Stage {
        stage: "b".into(),
        instance: None,
        crew_name: Some("c1".into()),
        crew_digest: Some("1".repeat(64)),
        stage_digest: Some("9".repeat(64)),
    });
    let end_a = mk(JunctionTarget::End {
        terminal: "done".into(),
    });
    for diff in [
        manifest_diff(&crew_a, &crew_b).unwrap(),
        manifest_diff(&crew_a, &digest_b).unwrap(),
        manifest_diff(&crew_a, &end_a).unwrap(),
    ] {
        assert!(
            !diff.contains("  "),
            "double space in chain manifest_diff: {diff:?}"
        );
    }
}

#[test]
fn derive_junction_chain_outline_returns_typed_error_for_unmapped_terminal() {
    let (_lib, bundle_a) = super::super::tests::compiled_plain_bundle();
    let (_lib2, bundle_b) = super::super::tests::compiled_plain_bundle();
    let stages = vec![
        StageSpec {
            id: "a".into(),
            recipe: "plain".into(),
            crew: None,
            continue_on: Some("done".into()),
            junction: None,
        },
        StageSpec {
            id: "b".into(),
            recipe: "plain".into(),
            crew: None,
            continue_on: None,
            junction: None,
        },
    ];
    let mut flat_machine = bundle_b.machine.clone();
    flat_machine.terminal.push("ghost".into());
    let compiled = vec![
        CompiledInstance {
            stage_id: "a".into(),
            instance_id: "a".into(),
            bundle: bundle_a,
            top_level_sites: BTreeSet::new(),
        },
        CompiledInstance {
            stage_id: "b".into(),
            instance_id: "b".into(),
            bundle: bundle_b,
            top_level_sites: BTreeSet::new(),
        },
    ];
    let err = outline::derive_junction_chain_outline(
        "demo",
        &stages,
        &BTreeMap::new(),
        &["a".into(), "b".into()],
        &compiled,
        &flat_machine,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ChainError::MissingOutlineEnding { recipe, terminal }
            if recipe == "demo" && terminal == "ghost"
    ));
    let validated_err = outline::resolve_junction_chain_outline(
        "demo",
        None,
        &stages,
        &BTreeMap::new(),
        &["a".into(), "b".into()],
        &compiled,
        &flat_machine,
    )
    .unwrap_err();
    assert!(matches!(
        validated_err,
        ChainError::MissingOutlineEnding { recipe, terminal }
            if recipe == "demo" && terminal == "ghost"
    ));
}

#[test]
fn stage_and_arm_specs_reject_explicit_json_null_fields_while_preserving_stage_crew_null() {
    let linear_null_crew: StageSpec =
        serde_json::from_value(json!({"id": "a", "recipe": "r", "crew": null}))
            .expect("Slice 2 stage.crew: null remains unbound");
    assert!(linear_null_crew.crew.is_none());

    for raw in [
        json!({"id": "a", "recipe": "r", "junction": null}),
        json!({"id": "a", "recipe": "r", "continue_on": null}),
        json!({"id": "a", "recipe": "r", "junction": {"on_ending": {"done": {"stage": null}}}}),
        json!({"id": "a", "recipe": "r", "junction": {"on_ending": {"done": {"end": null}}}}),
        json!({"id": "a", "recipe": "r", "junction": {"on_ending": {"done": {"stage": "b", "crew": null}}}}),
    ] {
        let err = serde_json::from_value::<StageSpec>(raw)
            .expect_err("explicit JSON null must fail deserialization");
        assert!(
            err.to_string().contains("invalid type: null"),
            "expected null type error, got: {err}"
        );
    }

    let path = std::path::Path::new("bundle.json");
    assert!(validate_raw_junction_objects(&json!({"stages": "bad"}), path).is_ok());
    assert!(
        validate_raw_junction_objects(&json!({"stages": [{"id": "a", "junction": {}}]}), path)
            .is_ok()
    );
    for (label, raw) in [
        ("positional-stage", json!({"stages": [["a", "fast-r"]]})),
        (
            "positional-junction",
            json!({"stages": [{"id": "a", "junction": [{"done": ["b"]}]}]}),
        ),
        (
            "null-junction",
            json!({"stages": [{"id": "a", "junction": null}]}),
        ),
        (
            "array-on-ending",
            json!({"stages": [{"id": "a", "junction": {"on_ending": []}}]}),
        ),
        (
            "positional-arm",
            json!({"stages": [{"id": "a", "junction": {"on_ending": {"done": ["b"]}}}]}),
        ),
    ] {
        let err = validate_raw_junction_objects(&raw, path)
            .expect_err(&format!("{label} must refuse non-object junction schema"));
        assert!(
            matches!(err, ChainError::ParseChainDoc { .. }),
            "expected ParseChainDoc for {label}, got {err:?}"
        );
    }
}

#[test]
fn junction_diff_and_expand_stage_sites_cover_unchanged_junction_target_change_and_linear_stages() {
    use brokkr_core::chain::{
        ChainManifestRecord, ChainStageRecord, JunctionTarget, StageJunctionRecord,
    };

    let make_stage = |target: &str, digest: &str| ChainStageRecord {
        id: "a".into(),
        recipe: "r".into(),
        continue_on: None,
        junction: Some(StageJunctionRecord {
            on_ending: BTreeMap::from([(
                "done".into(),
                JunctionTarget::Stage {
                    stage: target.into(),
                    instance: None,
                    crew_name: None,
                    crew_digest: None,
                    stage_digest: None,
                },
            )]),
        }),
        base_recipe_digest: "base".into(),
        crew_name: None,
        crew_digest: None,
        stage_digest: digest.into(),
        phases: Vec::new(),
        protected_phases: Vec::new(),
        stages: Vec::new(),
        instances: Vec::new(),
    };
    let manifest_of = |stage: ChainStageRecord| {
        json!({
            "chain": ChainManifestRecord {
                stages: vec![stage],
                outline: RecipeOutline::default(),
            }
        })
    };

    // Unchanged junction arms fall through to stage_digest diff.
    let same_j_diff = super::super::manifest_diff(
        &manifest_of(make_stage("b", "d1")),
        &manifest_of(make_stage("b", "d2")),
    )
    .expect("stage digest change must report diff");
    assert!(
        same_j_diff.contains("compiled stage digest changed"),
        "{same_j_diff}"
    );

    // Same arm changing between two Stage targets reports target change.
    let target_diff = super::super::manifest_diff(
        &manifest_of(make_stage("b", "d1")),
        &manifest_of(make_stage("c", "d1")),
    )
    .expect("junction arm target change must report diff");
    assert!(
        target_diff.contains("target changed from 'b' to 'c'"),
        "{target_diff}"
    );

    // Non-specialized stage expands prefixed site without instance fan-out.
    assert_eq!(
        super::super::flatten::expand_stage_sites(&[make_stage("b", "d1")], "a__work"),
        vec!["a__work".to_string()]
    );
}
