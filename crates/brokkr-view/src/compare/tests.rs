use crate::tests::envelope_builder;
use serde_json::{json, Value};

#[path = "../../../../tests/support/seat_journal.rs"]
pub(crate) mod seat_journal;

/// The divergence as `brokkr runs compare` prints it.
fn first_divergence(a: &[String], b: &[String]) -> Value {
    serde_json::to_value(super::first_divergence(a, b)).unwrap()
}

#[test]
fn divergence_handles_equal_prefix_and_mismatch_trails() {
    let a = vec!["one".to_string(), "two".to_string()];
    assert_eq!(first_divergence(&a, &a), Value::Null);
    assert_eq!(
        first_divergence(&a, &["one".to_string()]),
        json!({"index": 1, "a": "two", "b": "end"})
    );
    assert_eq!(
        first_divergence(&a, &["other".to_string(), "two".to_string()]),
        json!({"index": 0, "a": "one", "b": "other"})
    );
}

#[test]
fn crew_of_manifest_and_same_recipe_reexport_match_manifest_overrides() {
    let unbound = json!({
        "engine": "0.20.0",
        "event_schema": 1,
        "database_schema": 1,
        "driver_protocol": 1,
        "bundle_name": "demo",
        "files": {"bundle.json": "a".repeat(64)}
    });
    assert!(crate::crew_of_manifest(&unbound).is_none());

    let base = brokkr_core::crew::base_recipe_digest(&unbound, None);
    let mut bound = unbound.clone();
    bound["crew"] = json!({
        "base_recipe_digest": base,
        "bindings": {
            "implement": {"origin": "model", "models": ["sonnet"], "efforts": {"sonnet": "low"}}
        }
    });
    let view = crate::crew_of_manifest(&bound).expect("crew view");
    assert_eq!(view.label, "implement=sonnet");
    assert_eq!(view.record.base_recipe_digest, base);
    let id_bound = super::RecipeIdentity::of_manifest(&bound);
    let id_unbound = super::RecipeIdentity::of_manifest(&unbound);
    assert!(id_bound.same_recipe(&id_unbound));

    let mut malformed = unbound.clone();
    malformed["crew"] = json!("not-an-object");
    assert!(crate::crew_of_manifest(&malformed).is_none());
    assert!(!id_bound.same_recipe(&super::RecipeIdentity::of_manifest(&malformed)));

    let mut stale = bound.clone();
    stale["files"]["@container/profile"] = json!("b".repeat(64));
    assert!(!id_bound.same_recipe(&super::RecipeIdentity::of_manifest(&stale)));
}
