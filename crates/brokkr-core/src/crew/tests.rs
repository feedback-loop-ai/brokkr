use super::*;
use crate::EventType;

fn binding(
    origin: CrewBindingOrigin,
    agent: Option<&str>,
    models: Option<&[&str]>,
) -> CrewBindingRecord {
    CrewBindingRecord {
        origin,
        agent: agent.map(str::to_string),
        models: models.map(|m| m.iter().map(|s| s.to_string()).collect()),
        efforts: None,
        limits: None,
    }
}

fn single_flash_bindings() -> BTreeMap<String, CrewBindingRecord> {
    BTreeMap::from([(
        "implement".to_string(),
        binding(CrewBindingOrigin::CrewFile, None, Some(&["flash"])),
    )])
}

#[test]
fn named_crew_label_shows_name_and_cli_overrides() {
    let record = CrewManifestRecord {
        base_recipe_digest: "a".repeat(64),
        name: Some("gpt-flash".to_string()),
        source: Some(CrewFileOrigin {
            kind: CrewFileKind::Library,
            reference: "gpt-flash".to_string(),
            sha256: "b".repeat(64),
        }),
        bindings: single_flash_bindings(),
    };
    assert_eq!(record.label(), "gpt-flash");

    let mut with_one = record.clone();
    with_one.bindings.insert(
        "review".to_string(),
        binding(CrewBindingOrigin::CliFlag, Some("brokkr-reviewer"), None),
    );
    assert_eq!(with_one.label(), "gpt-flash (+review)");

    let mut with_two = with_one;
    with_two.bindings.insert(
        "triage".to_string(),
        binding(CrewBindingOrigin::CliFlag, Some("triage"), None),
    );
    assert_eq!(with_two.label(), "gpt-flash (+2 seats)");
}

#[test]
fn cli_only_label_formats_each_seat_binding() {
    let mut bindings = BTreeMap::new();
    bindings.insert(
        "implement".to_string(),
        binding(CrewBindingOrigin::CliFlag, Some("fast-implementer"), None),
    );
    bindings.insert(
        "review".to_string(),
        binding(CrewBindingOrigin::CliFlag, None, Some(&["fable", "sol"])),
    );
    let record = CrewManifestRecord {
        base_recipe_digest: "a".repeat(64),
        name: None,
        source: None,
        bindings,
    };
    assert_eq!(
        record.label(),
        "implement=fast-implementer, review=fable+sol"
    );

    let mut more = BTreeMap::new();
    more.insert(
        "build".to_string(),
        binding(
            CrewBindingOrigin::CliFlag,
            Some("alt"),
            Some(&["sonnet", "opus"]),
        ),
    );
    more.insert(
        "judge".to_string(),
        CrewBindingRecord {
            origin: CrewBindingOrigin::CliFlag,
            agent: None,
            models: None,
            efforts: Some(BTreeMap::from([
                ("fable".to_string(), "xhigh".to_string()),
                ("sol".to_string(), "high".to_string()),
            ])),
            limits: None,
        },
    );
    more.insert(
        "limit-empty-efforts".to_string(),
        CrewBindingRecord {
            origin: CrewBindingOrigin::CliFlag,
            agent: None,
            models: None,
            efforts: Some(BTreeMap::new()),
            limits: Some(CrewLimits {
                max_attempts: Some(4),
                timeout_seconds: None,
            }),
        },
    );
    more.insert(
        "limit-only".to_string(),
        CrewBindingRecord {
            origin: CrewBindingOrigin::CliFlag,
            agent: None,
            models: None,
            efforts: None,
            limits: Some(CrewLimits {
                max_attempts: Some(3),
                timeout_seconds: Some(600),
            }),
        },
    );
    let extended = CrewManifestRecord {
        base_recipe_digest: "a".repeat(64),
        name: None,
        source: None,
        bindings: more,
    };
    assert_eq!(
        extended.label(),
        "build=alt(sonnet+opus), judge=fable:xhigh+sol:high, limit-empty-efforts=limits, limit-only=limits"
    );
}

#[test]
fn manifest_record_round_trips_and_denies_unknown_fields() {
    let record = CrewManifestRecord {
        base_recipe_digest: "a".repeat(64),
        name: Some("fast".to_string()),
        source: None,
        bindings: single_flash_bindings(),
    };
    let encoded = serde_json::to_string(&record).unwrap();
    let decoded: CrewManifestRecord = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, record);

    let bad = r#"{"base_recipe_digest":"a","bindings":{},"extra":1}"#;
    let err = serde_json::from_str::<CrewManifestRecord>(bad).unwrap_err();
    assert!(err.to_string().contains("unknown field `extra`"));
}

#[test]
fn crew_label_is_boxed_to_one_pointer_and_serializes_transparently() {
    assert_eq!(
        std::mem::size_of::<Option<Box<CrewLabel>>>(),
        std::mem::size_of::<usize>()
    );
    let label = CrewLabel::boxed("fast-crew".to_string());
    assert_eq!(label.as_str(), "fast-crew");
    assert_eq!(label.clone(), label);
    assert!(format!("{label:?}").contains("fast-crew"));
    assert_eq!(
        serde_json::to_string(&Some(&label)).unwrap(),
        r#""fast-crew""#
    );
    assert_eq!(
        serde_json::to_string(&Option::<Box<CrewLabel>>::None).unwrap(),
        "null"
    );
}

#[test]
fn crew_label_boxed_and_of_events_bound_to_exact_utf8_character_boundary() {
    let even_name = "é".repeat(CREW_BYTES);
    let even_expected = "é".repeat(CREW_BYTES / 2);
    assert_eq!(even_expected.len(), CREW_BYTES);
    assert_eq!(CrewLabel::boxed(even_name).as_str(), even_expected);

    let odd_name = format!("a{}", "é".repeat(CREW_BYTES));
    let odd_expected = format!("a{}", "é".repeat((CREW_BYTES - 1) / 2));
    assert_eq!(odd_expected.len(), CREW_BYTES - 1);
    assert_eq!(CrewLabel::boxed(odd_name.clone()).as_str(), odd_expected);

    let started = crate::envelope_builder::EnvelopeBuilder::new(
        EventType::RunStarted,
        serde_json::json!({
            "feature": "f",
            "manifest": {
                "crew": {
                    "base_recipe_digest": "a".repeat(64),
                    "name": odd_name,
                    "bindings": {
                        "implement": {"origin": "crew", "models": ["flash"]}
                    }
                }
            }
        }),
    )
    .seq(1)
    .sealed();
    let label = CrewLabel::of_events(std::slice::from_ref(&started)).expect("crew label");
    assert_eq!(label.as_str(), odd_expected);
    assert_eq!(CrewLabel::of_events(&[]), None);

    let non_start = crate::envelope_builder::EnvelopeBuilder::new(
        EventType::PhaseEntered,
        serde_json::json!({"phase": "implement"}),
    )
    .seq(1)
    .sealed();
    assert_eq!(CrewLabel::of_events(std::slice::from_ref(&non_start)), None);
}

#[test]
fn model_flag_origin_round_trips_and_formats_labels() {
    let model_binding = CrewBindingRecord {
        origin: CrewBindingOrigin::ModelFlag,
        agent: None,
        models: Some(vec!["sonnet".to_string()]),
        efforts: Some(BTreeMap::from([("sonnet".to_string(), "high".to_string())])),
        limits: None,
    };
    let encoded = serde_json::to_value(&model_binding).unwrap();
    assert_eq!(encoded["origin"], "model");
    let decoded: CrewBindingRecord = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, model_binding);

    let solo = CrewManifestRecord {
        base_recipe_digest: "a".repeat(64),
        name: None,
        source: None,
        bindings: BTreeMap::from([("implement".to_string(), model_binding.clone())]),
    };
    assert_eq!(solo.label(), "implement=sonnet");

    let mut with_named = CrewManifestRecord {
        base_recipe_digest: "a".repeat(64),
        name: Some("fast-crew".to_string()),
        source: None,
        bindings: single_flash_bindings(),
    };
    with_named
        .bindings
        .insert("review".to_string(), model_binding);
    assert_eq!(with_named.label(), "fast-crew (+review)");
    with_named.bindings.insert(
        "triage".to_string(),
        binding(CrewBindingOrigin::CliFlag, Some("triage"), None),
    );
    assert_eq!(with_named.label(), "fast-crew (+2 seats)");
}

fn sample_manifest(bundle_name: &str, file_hash: &str) -> serde_json::Value {
    serde_json::json!({
        "engine": "0.20.0",
        "event_schema": 1,
        "database_schema": 1,
        "driver_protocol": 1,
        "bundle_name": bundle_name,
        "files": {
            "bundle.json": file_hash,
            "policy.json": "1".repeat(64)
        }
    })
}

#[test]
fn base_recipe_digest_and_recipe_identity_align_bound_and_unbound() {
    let unbound = sample_manifest("demo", &"a".repeat(64));
    let expected = base_recipe_digest(&unbound, None);
    let id_unbound = RecipeIdentity::of_manifest(&unbound);
    assert_eq!(
        id_unbound.0,
        RecipeIdentityKind::Unbound {
            manifest_sha256: sha256_hex(&unbound),
            base_recipe_digest: Some(expected.clone()),
        }
    );
    assert_eq!(CrewManifestRecord::of_manifest(&unbound).unwrap(), None);

    let mut bound_a = unbound.clone();
    bound_a["crew"] = serde_json::json!({
        "base_recipe_digest": expected,
        "bindings": {
            "implement": {"origin": "model", "models": ["opus"], "efforts": {"opus": "high"}}
        }
    });
    let mut bound_b = unbound.clone();
    bound_b["crew"] = serde_json::json!({
        "base_recipe_digest": expected,
        "bindings": {
            "implement": {"origin": "model", "models": ["sonnet"], "efforts": {"sonnet": "low"}}
        }
    });
    assert_eq!(
        CrewManifestRecord::of_manifest(&bound_a)
            .unwrap()
            .expect("crew record")
            .base_recipe_digest,
        expected
    );
    let id_a = RecipeIdentity::of_manifest(&bound_a);
    let id_b = RecipeIdentity::of_manifest(&bound_b);
    assert_eq!(
        id_a.0,
        RecipeIdentityKind::Bound {
            base_recipe_digest: expected.clone(),
        }
    );

    // Bound vs bound and bound vs unbound of the same recipe compare as one recipe.
    assert!(id_a.same_recipe(&id_b));
    assert!(id_a.same_recipe(&id_unbound));
    assert!(id_unbound.same_recipe(&id_b));

    // A different base recipe differs across bound/bound and bound/unbound pairs.
    let other_unbound = sample_manifest("demo", &"b".repeat(64));
    let other_base = base_recipe_digest(&other_unbound, None);
    assert_ne!(other_base, expected);
    let mut other_bound = other_unbound.clone();
    other_bound["crew"] = serde_json::json!({
        "base_recipe_digest": other_base,
        "bindings": {
            "implement": {"origin": "model", "models": ["opus"]}
        }
    });
    let id_other_unbound = RecipeIdentity::of_manifest(&other_unbound);
    let id_other_bound = RecipeIdentity::of_manifest(&other_bound);
    assert!(!id_a.same_recipe(&id_other_bound));
    assert!(!id_a.same_recipe(&id_other_unbound));

    // Unbound vs unbound keeps exact full-manifest comparison (catches non-files changes).
    let mut unbound_extra = unbound.clone();
    unbound_extra["agents"] = serde_json::json!({"implement": {"model": "opus"}});
    let id_unbound_extra = RecipeIdentity::of_manifest(&unbound_extra);
    assert!(id_unbound.same_recipe(&id_unbound));
    assert!(!id_unbound.same_recipe(&id_unbound_extra));

    // Minimal manifest without `files` has no base recipe digest and never matches a bound run.
    let minimal = serde_json::json!({"bundle_name": "demo"});
    let id_minimal = RecipeIdentity::of_manifest(&minimal);
    assert_eq!(
        id_minimal.0,
        RecipeIdentityKind::Unbound {
            manifest_sha256: sha256_hex(&minimal),
            base_recipe_digest: None,
        }
    );
    assert!(id_minimal.same_recipe(&id_minimal));
    assert!(!id_a.same_recipe(&id_minimal));
    assert!(!id_minimal.same_recipe(&id_a));
}

#[test]
fn of_manifest_and_recipe_identity_fail_closed_on_unparseable_or_stale_digests() {
    let unbound = sample_manifest("demo", &"a".repeat(64));
    let expected = base_recipe_digest(&unbound, None);
    let mut bound_a = unbound.clone();
    bound_a["crew"] = serde_json::json!({
        "base_recipe_digest": expected,
        "bindings": {
            "implement": {"origin": "model", "models": ["opus"]}
        }
    });
    let id_a = RecipeIdentity::of_manifest(&bound_a);
    let id_unbound = RecipeIdentity::of_manifest(&unbound);
    let assert_fails_closed = |bad: &serde_json::Value| {
        let id_bad = RecipeIdentity::of_manifest(bad);
        assert_eq!(id_bad.0, RecipeIdentityKind::Invalid);
        assert!(!id_a.same_recipe(&id_bad));
        assert!(!id_bad.same_recipe(&id_a));
        assert!(!id_unbound.same_recipe(&id_bad));
        assert!(!id_bad.same_recipe(&id_unbound));
        assert!(!id_bad.same_recipe(&id_bad));
    };

    // Malformed or future-schema `crew` WITH `files` present fails closed (never falls through).
    let mut future_crew = bound_a.clone();
    future_crew["crew"]["future_field"] = serde_json::json!(true);
    let mut null_crew = unbound.clone();
    null_crew["crew"] = serde_json::Value::Null;
    let mut bad_crew_with_files = unbound.clone();
    bad_crew_with_files["crew"] = serde_json::json!("not-an-object");
    for bad in [&bad_crew_with_files, &null_crew, &future_crew] {
        assert!(CrewManifestRecord::of_manifest(bad).is_err());
        assert_fails_closed(bad);
    }

    // Malformed or future-schema `chain` WITH `files` present fails closed (never falls through).
    let mut bad_chain = unbound.clone();
    bad_chain["chain"] = serde_json::json!("not-an-object");
    let mut null_chain = unbound.clone();
    null_chain["chain"] = serde_json::Value::Null;
    let mut future_chain = unbound.clone();
    future_chain["chain"] = serde_json::json!({"stages": [], "outline": {}, "future_field": 1});
    let mut bound_bad_chain = bound_a.clone();
    bound_bad_chain["chain"] = serde_json::json!("not-an-object");
    for bad in [&bad_chain, &null_chain, &future_chain, &bound_bad_chain] {
        assert!(ChainManifestRecord::of_manifest(bad).is_err());
        assert_fails_closed(bad);
    }

    // Non-object manifest fails closed on both readers.
    let non_object = serde_json::json!("not-an-object");
    assert!(CrewManifestRecord::of_manifest(&non_object).is_err());
    assert!(ChainManifestRecord::of_manifest(&non_object).is_err());
    assert_fails_closed(&non_object);

    // Empty, stale, or mismatched `crew.base_recipe_digest` (and bound manifests
    // missing a `files` object) fail closed and never match — even when two
    // manifests with differing `files` share an identical stale/empty digest.
    let mut empty_pinned_1 = bound_a.clone();
    empty_pinned_1["crew"]["base_recipe_digest"] = serde_json::json!("");
    let mut empty_pinned_2 = sample_manifest("demo", &"b".repeat(64));
    empty_pinned_2["crew"] = empty_pinned_1["crew"].clone();
    let mut stale_profile_1 = bound_a.clone();
    stale_profile_1["files"]["@container/profile"] = serde_json::json!("2".repeat(64));
    let mut stale_profile_2 = bound_a.clone();
    stale_profile_2["files"]["@container/profile"] = serde_json::json!("3".repeat(64));
    let bound_without_files = serde_json::json!({
        "bundle_name": "demo",
        "crew": bound_a["crew"].clone(),
    });
    let mut bound_null_files = bound_a.clone();
    bound_null_files["files"] = serde_json::Value::Null;
    for bad in [
        &empty_pinned_1,
        &empty_pinned_2,
        &stale_profile_1,
        &stale_profile_2,
        &bound_without_files,
        &bound_null_files,
    ] {
        assert_fails_closed(bad);
    }
    assert!(!RecipeIdentity::of_manifest(&empty_pinned_1)
        .same_recipe(&RecipeIdentity::of_manifest(&empty_pinned_2)));
    assert!(!RecipeIdentity::of_manifest(&stale_profile_1)
        .same_recipe(&RecipeIdentity::of_manifest(&stale_profile_2)));
}

#[test]
fn base_recipe_digest_and_same_recipe_handle_chain_and_junction_manifests() {
    use crate::chain::{ChainStageRecord, RecipeOutline};

    let chain = ChainManifestRecord {
        stages: vec![
            ChainStageRecord {
                id: "build".to_string(),
                recipe: "demo".to_string(),
                base_recipe_digest: "c".repeat(64),
                stage_digest: "d".repeat(64),
                crew_name: None,
                crew_digest: None,
                continue_on: Some("done".to_string()),
                junction: Some(StageJunctionRecord {
                    on_ending: BTreeMap::from([
                        (
                            "done".to_string(),
                            JunctionTarget::Stage {
                                stage: "ship".to_string(),
                                instance: None,
                                crew_name: Some("fast".to_string()),
                                crew_digest: None,
                                stage_digest: None,
                            },
                        ),
                        (
                            "stop".to_string(),
                            JunctionTarget::End {
                                terminal: "stop".to_string(),
                            },
                        ),
                    ]),
                }),
                phases: vec!["build__implement".to_string()],
                protected_phases: vec![],
                stages: vec![],
                instances: vec![],
            },
            ChainStageRecord {
                id: "ship".to_string(),
                recipe: "ship".to_string(),
                base_recipe_digest: "e".repeat(64),
                stage_digest: "f".repeat(64),
                crew_name: None,
                crew_digest: None,
                continue_on: None,
                junction: None,
                phases: vec!["ship__publish".to_string()],
                protected_phases: vec![],
                stages: vec![],
                instances: vec![],
            },
        ],
        outline: RecipeOutline::default(),
    };

    let mut unbound_chain = sample_manifest("pipeline", &"a".repeat(64));
    unbound_chain["chain"] = serde_json::to_value(&chain).unwrap();
    let chain_base = base_recipe_digest(&unbound_chain, Some(&chain));
    let id_unbound_chain = RecipeIdentity::of_manifest(&unbound_chain);
    assert_eq!(
        id_unbound_chain.0,
        RecipeIdentityKind::Unbound {
            manifest_sha256: sha256_hex(&unbound_chain),
            base_recipe_digest: Some(chain_base.clone()),
        }
    );

    let mut bound_chain = unbound_chain.clone();
    bound_chain["crew"] = serde_json::json!({
        "base_recipe_digest": chain_base,
        "bindings": {
            "build__implement": {"origin": "model", "models": ["sonnet"]}
        }
    });
    let id_bound_chain = RecipeIdentity::of_manifest(&bound_chain);
    assert!(id_bound_chain.same_recipe(&id_unbound_chain));

    // Changing a stage's base_recipe_digest moves the chain base digest and
    // invalidates a bound manifest whose pinned crew digest was not refreshed.
    let mut edited_chain = chain.clone();
    edited_chain.stages[0].base_recipe_digest = "9".repeat(64);
    assert_ne!(
        base_recipe_digest(&unbound_chain, Some(&edited_chain)),
        chain_base
    );
    let mut stale_chain = bound_chain.clone();
    stale_chain["chain"] = serde_json::to_value(&edited_chain).unwrap();
    assert_eq!(
        RecipeIdentity::of_manifest(&stale_chain).0,
        RecipeIdentityKind::Invalid
    );
    assert!(!RecipeIdentity::of_manifest(&stale_chain).same_recipe(&id_bound_chain));
}

#[test]
fn base_recipe_digest_reflects_junction_base_structure_and_targets() {
    use crate::chain::{ChainStageRecord, JunctionTarget, RecipeOutline, StageJunctionRecord};

    let manifest = sample_manifest("pipeline", &"a".repeat(64));
    let make_chain = |target: JunctionTarget| ChainManifestRecord {
        stages: vec![ChainStageRecord {
            id: "build".to_string(),
            recipe: "build".to_string(),
            base_recipe_digest: "c".repeat(64),
            stage_digest: "d".repeat(64),
            crew_name: None,
            crew_digest: None,
            continue_on: None,
            junction: Some(StageJunctionRecord {
                on_ending: BTreeMap::from([("shipped".to_string(), target)]),
            }),
            phases: vec!["build__implement".to_string()],
            protected_phases: vec![],
            stages: vec![],
            instances: vec![],
        }],
        outline: RecipeOutline::default(),
    };

    let stage_a = make_chain(JunctionTarget::Stage {
        stage: "ship".to_string(),
        instance: None,
        crew_name: None,
        crew_digest: None,
        stage_digest: None,
    });
    let stage_b = make_chain(JunctionTarget::Stage {
        stage: "verify".to_string(),
        instance: None,
        crew_name: None,
        crew_digest: None,
        stage_digest: None,
    });
    let end_done = make_chain(JunctionTarget::End {
        terminal: "done".to_string(),
    });
    let end_stop = make_chain(JunctionTarget::End {
        terminal: "stop".to_string(),
    });

    let d_stage_a = base_recipe_digest(&manifest, Some(&stage_a));
    let d_stage_b = base_recipe_digest(&manifest, Some(&stage_b));
    let d_end_done = base_recipe_digest(&manifest, Some(&end_done));
    let d_end_stop = base_recipe_digest(&manifest, Some(&end_stop));

    assert_ne!(d_stage_a, d_stage_b);
    assert_ne!(d_stage_a, d_end_done);
    assert_ne!(d_end_done, d_end_stop);
}

#[test]
fn base_recipe_digest_ignores_virtual_egress_pins_and_keeps_real_files() {
    let base_manifest = sample_manifest("base", &"a".repeat(64));
    let expected = base_recipe_digest(&base_manifest, None);

    let mut with_virtual = base_manifest.clone();
    with_virtual["files"]["./@egress/implement"] = serde_json::json!("1".repeat(64));
    assert_eq!(base_recipe_digest(&with_virtual, None), expected);

    let mut with_real_egress_dir = base_manifest.clone();
    with_real_egress_dir["files"]["@egress/work"] = serde_json::json!("2".repeat(64));
    assert_ne!(base_recipe_digest(&with_real_egress_dir, None), expected);

    let mut non_object_files = base_manifest;
    non_object_files["files"] = serde_json::Value::Null;
    assert_ne!(base_recipe_digest(&non_object_files, None), expected);
}
