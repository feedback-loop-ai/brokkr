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
