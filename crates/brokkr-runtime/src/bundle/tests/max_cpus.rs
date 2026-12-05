//! Compiled manifests with per-seat `hands.max_cpus` stay strictly valid under
//! frozen `contracts/run-manifest.v14.schema.json` while keeping the parsed
//! `max_cpus` cap on `bundle.hands` and `bundle.sites` (#1572).

use serde_json::{json, Value};

use super::{workspace_root, Fixture};

#[test]
fn compiled_manifest_with_hands_max_cpus_validates_against_run_manifest_v14() {
    let fixture = Fixture::new();
    let mut config = Fixture::config();
    config["seats"]["work"]["hands"] = json!({
        "kind": "workspace",
        "network": false,
        "binds": [],
        "max_cpus": 2,
    });
    let compiled = fixture.compile(&config, &Fixture::policy()).unwrap();

    // Runtime hands spec retains the seat's max_cpus cap.
    assert_eq!(compiled.hands["work"].max_cpus, Some(2));
    assert_eq!(
        compiled.sites["work"].hands_spec().unwrap().max_cpus,
        Some(2)
    );
    // Frozen run-manifest.v14 hands.<site> omits max_cpus (additionalProperties: false).
    assert!(compiled.manifest["hands"]["work"].get("max_cpus").is_none());

    let schema: Value = serde_json::from_slice(
        &std::fs::read(workspace_root().join("contracts/run-manifest.v14.schema.json")).unwrap(),
    )
    .unwrap();
    let validator = jsonschema::draft7::new(&schema).unwrap();
    assert!(
        validator.is_valid(&compiled.manifest),
        "compiled manifest with hands.max_cpus failed run-manifest.v14 schema: {}",
        validator
            .iter_errors(&compiled.manifest)
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );

    // Changing max_cpus in the recipe still moves the bundle's manifest digest
    // via `files`.
    config["seats"]["work"]["hands"]["max_cpus"] = json!(4);
    let updated = fixture.compile(&config, &Fixture::policy()).unwrap();
    assert_eq!(updated.hands["work"].max_cpus, Some(4));
    assert_ne!(compiled.manifest_digest(), updated.manifest_digest());
    assert!(validator.is_valid(&updated.manifest));
}
