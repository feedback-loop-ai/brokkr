use super::*;

fn models(input: u64) -> Models {
    BTreeMap::from([(
        "opus".to_string(),
        ModelUsage {
            input_tokens: Some(input),
            ..ModelUsage::default()
        },
    )])
}

#[test]
fn model_fold_equality_compares_materialized_totals() {
    let total = ModelFold::from_kept(models(5));
    let mut folded = ModelFold::default();
    folded.set((0, (None, false)), models(2));
    assert_ne!(folded, total);
    folded.set((1, (None, false)), models(3));
    assert_eq!(folded, total);
}

#[test]
fn model_usage_fallback_requires_the_same_opening_and_member() {
    let mut later = ModelFold::default();
    later.set((1, (Some("a".into()), false)), models(2));
    assert!(!later.has_usage_for(0, Some("a")));
    assert!(later.has_usage_for(1, Some("a")));

    let mut other_member = ModelFold::default();
    other_member.set((0, (Some("b".into()), false)), models(3));
    assert!(!other_member.has_usage_for(0, Some("a")));
    assert!(other_member.has_usage_for(0, None));
}
