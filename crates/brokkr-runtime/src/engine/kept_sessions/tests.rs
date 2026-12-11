use super::*;

#[test]
fn kept_session_preparation_refuses_a_link_and_records_the_tree() {
    let (dir, mut engine) = crate::engine::effect_replay::tests::worktree_engine(
        crate::engine::tests::single_body(vec!["driver".into()]),
        &["work"],
    );
    let anchor = engine.keyed().unwrap().anchor().unwrap();
    let root = anchor.path().join(SEAT_SCRATCH);
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &root).unwrap();
    let attempt = Uuid::from_u128(1).to_string();
    let owner = Owner {
        effect: "effect",
        attempt: &attempt,
    };
    assert!(matches!(
        place(&mut engine, owner, "site"),
        Err(PreparationError::Tree(Unready::Unmade { .. }))
    ));
    assert_eq!(std::fs::read_dir(elsewhere).unwrap().count(), 0);
    let rows = engine.store.seat_trees(&engine.run_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].root, root);
    assert_eq!(rows[0].attempt_id, attempt);
}
