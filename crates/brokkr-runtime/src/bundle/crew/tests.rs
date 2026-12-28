use std::collections::BTreeMap;
use std::path::PathBuf;

use brokkr_core::crew::CrewLimits;
use serde_json::json;

use super::{manifest_diff, CrewError, CrewRequest, CrewSeatSpec, CrewSource};

#[test]
fn crew_source_parse_classifies_names_paths_and_refusals() {
    assert!(matches!(
        CrewSource::parse("   "),
        Err(CrewError::EmptyCrewName)
    ));
    assert!(matches!(
        CrewSource::parse("Bad_Name"),
        Err(CrewError::InvalidCrewName { name }) if name == "Bad_Name"
    ));
    assert_eq!(
        CrewSource::parse("fast-crew").unwrap(),
        CrewSource::Name("fast-crew".to_string())
    );
    for raw in ["dir/crew", r"dir\crew", ".crew", "crew.json"] {
        assert_eq!(
            CrewSource::parse(raw).unwrap(),
            CrewSource::Path(PathBuf::from(raw)),
            "expected Path for {raw}"
        );
    }
}

#[test]
fn seat_flag_parser_covers_json_kv_limits_and_syntax_refusals() {
    let json_req = CrewRequest::from_cli(
        None,
        &[r#"implement={"models":["sonnet"],"efforts":{"sonnet":"high"},"limits":{"max_attempts":4,"timeout_seconds":900}}"#.to_string()],
     &[])
    .unwrap()
    .unwrap();
    let spec = &json_req.seats["implement"];
    assert_eq!(spec.models.as_deref(), Some(&["sonnet".to_string()][..]));
    assert_eq!(spec.limits.unwrap().timeout_seconds, Some(900));

    let kv_req = CrewRequest::from_cli(
        None,
        &["implement=effort=sonnet:low,timeout_seconds=120,max_attempts=3".to_string()],
        &[],
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        kv_req.seats["implement"].efforts,
        Some(BTreeMap::from([("sonnet".to_string(), "low".to_string())]))
    );
    assert_eq!(
        kv_req.seats["implement"].limits.unwrap().timeout_seconds,
        Some(120)
    );

    let bad_flags = [
        ("implement", "expected '<SEAT>=<SPEC>'"),
        ("implement=   ", "must not be empty"),
        ("=worker", "invalid seat address"),
        (":member=worker", "invalid seat address"),
        ("implement:=worker", "invalid seat address"),
        ("bad seat=worker", "invalid seat address"),
        ("bad\tseat=worker", "invalid seat address"),
        ("implement=Bad_Agent", "not a valid agent name"),
        (r#"implement={"a":1,"a":2}"#, "invalid JSON spec"),
        (r#"implement={"unknown":1}"#, "invalid JSON spec"),
        ("implement=models=sonnet,bare", "malformed clause"),
        ("implement=bogus=1", "unknown key"),
        ("implement=model=opus,models=sonnet", "duplicate key"),
        ("implement=effort=high,efforts=opus:low", "duplicate key"),
        ("implement=max_attempts=abc", "must be a positive integer"),
        (
            "implement=timeout_seconds=abc",
            "must be a positive integer",
        ),
        ("implement=efforts=sonnet", "malformed effort entry"),
        (
            "implement=efforts=sonnet:low+sonnet:high",
            "duplicate effort entry",
        ),
    ];
    for (flag, expected) in bad_flags {
        let err = CrewRequest::from_cli(None, &[flag.to_string()], &[]).unwrap_err();
        assert!(
            matches!(&err, CrewError::InvalidSeatFlag { reason, .. } if reason.contains(expected)),
            "flag {flag:?} produced unexpected error: {err:?}"
        );
    }

    let empty_json = CrewRequest::from_cli(None, &["implement={}".to_string()], &[]).unwrap_err();
    assert!(matches!(
        empty_json,
        CrewError::EmptyBinding { ref site, .. } if site == "implement"
    ));
}

fn spec_with(f: impl FnOnce(&mut CrewSeatSpec)) -> CrewSeatSpec {
    let mut spec = CrewSeatSpec::default();
    f(&mut spec);
    spec
}

#[test]
fn seat_spec_validation_refuses_every_invalid_field_shape() {
    let invalid_cases = [
        (
            spec_with(|s| s.agent = Some("Bad_Agent".into())),
            "agent 'Bad_Agent'",
        ),
        (
            spec_with(|s| s.models = Some(vec![])),
            "'models' must not be empty",
        ),
        (
            spec_with(|s| s.models = Some(vec!["Bad_Model".into()])),
            "model 'Bad_Model'",
        ),
        (
            spec_with(|s| {
                s.efforts = Some(BTreeMap::from([("opus".into(), "high".into())]));
                s.uniform_effort = Some("low".into());
            }),
            "cannot combine",
        ),
        (
            spec_with(|s| s.uniform_effort = Some("   ".into())),
            "'effort' must not be empty",
        ),
        (
            spec_with(|s| s.efforts = Some(BTreeMap::from([("Bad_Model".into(), "high".into())]))),
            "effort model 'Bad_Model'",
        ),
        (
            spec_with(|s| s.efforts = Some(BTreeMap::from([("opus".into(), "  ".into())]))),
            "effort level for 'opus'",
        ),
        (
            spec_with(|s| s.limits = Some(CrewLimits::default())),
            "'limits' must specify",
        ),
        (
            spec_with(|s| {
                s.limits = Some(CrewLimits {
                    max_attempts: Some(0),
                    timeout_seconds: None,
                })
            }),
            "'limits.max_attempts' must be >= 1",
        ),
        (
            spec_with(|s| {
                s.limits = Some(CrewLimits {
                    max_attempts: None,
                    timeout_seconds: Some(0),
                })
            }),
            "'limits.timeout_seconds' must be >= 1",
        ),
    ];
    for (spec, expected) in invalid_cases {
        let err = spec.validate("implement", "unit test").unwrap_err();
        assert!(
            matches!(&err, CrewError::InvalidField { reason, .. } if reason.contains(expected)),
            "spec {spec:?} produced unexpected error: {err:?}"
        );
    }

    let unmatched = spec_with(|s| {
        s.models = Some(vec!["sonnet".into()]);
        s.efforts = Some(BTreeMap::from([("opus".into(), "high".into())]));
    })
    .validate("implement", "unit test")
    .unwrap_err();
    assert!(matches!(
        unmatched,
        CrewError::UnmatchedEffortModel { ref site, ref model, .. }
            if site == "implement" && model == "opus"
    ));
}

#[test]
fn manifest_diff_handles_equal_added_removed_changed_and_malformed_values() {
    let empty = json!({});
    let legacy = json!({"crew": "legacy-opaque"});
    assert_eq!(manifest_diff(&empty, &empty), None);
    assert_eq!(manifest_diff(&legacy, &legacy), None);

    let added = manifest_diff(&empty, &legacy).expect("diff");
    assert!(added.contains("pinned no crew") && added.contains("legacy-opaque"));

    let removed = manifest_diff(&legacy, &empty).expect("diff");
    assert!(removed.contains("pinned crew") && removed.contains("legacy-opaque"));

    let other = json!({"crew": "other-opaque"});
    let changed = manifest_diff(&legacy, &other).expect("diff");
    assert!(changed.contains("legacy-opaque") && changed.contains("other-opaque"));
}

#[test]
fn model_flag_parser_covers_valid_duplicates_conflicts_and_syntax_refusals() {
    let req = CrewRequest::from_cli(
        None,
        &[],
        &[
            "implement=sonnet".to_string(),
            "review:security=fable".to_string(),
        ],
    )
    .unwrap()
    .unwrap();
    assert!(!req.is_empty());
    assert_eq!(req.models["implement"], "sonnet");
    assert_eq!(req.models["review:security"], "fable");
    assert_eq!(req.anchor(std::path::Path::new("/tmp")).models, req.models);

    let dup = CrewRequest::from_cli(
        None,
        &[],
        &["implement=sonnet".to_string(), "implement=opus".to_string()],
    )
    .unwrap_err();
    assert!(matches!(dup, CrewError::DuplicateModelFlag { ref seat } if seat == "implement"));

    let conflict = CrewRequest::from_cli(
        None,
        &["implement=worker".to_string()],
        &["implement=sonnet".to_string()],
    )
    .unwrap_err();
    assert!(
        matches!(conflict, CrewError::ConflictingModelAndSeatFlag { ref seat } if seat == "implement")
    );

    let bad_flags = [
        ("implement", "expected '<SEAT>=<MODEL>'"),
        ("=sonnet", "invalid seat address"),
        (":member=sonnet", "invalid seat address"),
        ("implement:=sonnet", "invalid seat address"),
        ("bad seat=sonnet", "invalid seat address"),
        ("implement=", "does not match"),
        ("implement=Bad_Model", "does not match"),
        ("implement=sonnet+opus", "does not match"),
    ];
    for (flag, expected) in bad_flags {
        let err = CrewRequest::from_cli(None, &[], &[flag.to_string()]).unwrap_err();
        assert!(
            matches!(&err, CrewError::InvalidModelFlag { reason, .. } if reason.contains(expected)),
            "flag {flag:?} produced unexpected error: {err:?}"
        );
    }

    // Programmatic CrewRequest conflict and invalid fields also refuse fail-closed in ResolvedCrew::load.
    let prog_conflict = CrewRequest {
        crew: None,
        seats: BTreeMap::from([(
            "implement".to_string(),
            spec_with(|s| s.agent = Some("worker".into())),
        )]),
        models: BTreeMap::from([("implement".to_string(), "sonnet".to_string())]),
    };
    let err = super::ResolvedCrew::load(
        &prog_conflict,
        std::path::Path::new("."),
        std::path::Path::new("."),
    )
    .unwrap_err();
    assert!(
        matches!(err, CrewError::ConflictingModelAndSeatFlag { ref seat } if seat == "implement")
    );

    let prog_bad_site = CrewRequest {
        models: BTreeMap::from([("bad seat".to_string(), "sonnet".to_string())]),
        ..CrewRequest::default()
    };
    assert!(matches!(
        super::ResolvedCrew::load(
            &prog_bad_site,
            std::path::Path::new("."),
            std::path::Path::new(".")
        ),
        Err(CrewError::InvalidModelFlag { .. })
    ));

    let prog_bad_model = CrewRequest {
        models: BTreeMap::from([("implement".to_string(), "Bad_Model".to_string())]),
        ..CrewRequest::default()
    };
    assert!(matches!(
        super::ResolvedCrew::load(
            &prog_bad_model,
            std::path::Path::new("."),
            std::path::Path::new(".")
        ),
        Err(CrewError::InvalidModelFlag { .. })
    ));
}
