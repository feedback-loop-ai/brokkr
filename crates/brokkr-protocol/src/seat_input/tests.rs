//! A seat input writes each fact only where it stands, and a driver reads
//! the text fields of a site's input or refuses it.

use std::collections::BTreeMap;

use serde_json::error::Category;
use serde_json::json;

use super::{SeatBody, SeatContext, SeatInput, SecretBinding, SiteBody, SiteInput};

/// A triage seat's input on one driver, every optional fact as given.
fn single(optional: Option<&str>) -> SeatInput {
    let text = optional.map(str::to_string);
    SeatInput {
        feature: "f".into(),
        phase: "triage".into(),
        seat: "triage".into(),
        workdir: "/w".into(),
        body: SeatBody::Site(SiteBody::Single {
            role_path: "role.md".into(),
            result_path: "/r.json".into(),
        }),
        allowed_results: vec!["resolved".into()],
        context: SeatContext {
            run_id: "run".into(),
            arrival: None,
            results: BTreeMap::new(),
        },
        boundary: None,
        hands: None,
        scratch_dir: text.clone(),
        secrets: text.clone().map(|file| SecretBinding {
            secrets: Vec::new(),
            secrets_file: file,
        }),
        house_rules: text.clone(),
        spec_dialect: text,
        gate_read: None,
    }
}

#[test]
fn an_absent_fact_is_skipped_and_the_hands_marks_are_always_written() {
    let bare = json!({
        "feature": "f", "phase": "triage", "seat": "triage", "workdir": "/w",
        "role_path": "role.md", "result_path": "/r.json",
        "allowed_results": ["resolved"], "context": {"run_id": "run"},
        "boundary": null, "hands": null,
    });
    assert_eq!(serde_json::to_value(single(None)).unwrap(), bare);
    let mut full = bare;
    for key in ["scratch_dir", "secrets_file", "house_rules", "spec_dialect"] {
        full[key] = json!("x");
    }
    full["secrets"] = json!([]);
    assert_eq!(serde_json::to_value(single(Some("x"))).unwrap(), full);
}

#[test]
fn a_driver_reads_a_sites_text_fields_and_refuses_another_type() {
    let read: SiteInput = serde_json::from_value(json!({
        "workdir": "/w", "result_path": "/r.json", "scratch_dir": null, "role_path": "kept",
    }))
    .unwrap();
    assert_eq!(
        read,
        SiteInput {
            workdir: Some("/w".into()),
            result_path: Some("/r.json".into()),
            scratch_dir: None,
        }
    );
    assert_eq!(
        serde_json::from_value::<SiteInput>(json!({})).unwrap(),
        SiteInput::default()
    );
    for refused in [json!({"result_path": 7}), json!("input")] {
        let error = serde_json::from_value::<SiteInput>(refused.clone()).unwrap_err();
        assert_eq!(error.classify(), Category::Data, "{refused}");
    }
}
