use super::*;

pub(in crate::engine) fn install_test_adapters(engine: &mut Engine, folder: &Path) {
    let path = folder.join("kept-adapters");
    std::fs::create_dir(&path).unwrap();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/adapters");
    for name in ["opencode.json", "pi.json"] {
        std::fs::copy(examples.join(name), path.join(name)).unwrap();
    }
    engine.bundle.declared_kinds =
        crate::agents::DeclaredKinds::of(Some(&crate::agents::Adapters::load(&path).unwrap()));
}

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

#[test]
fn kept_session_owners_ignore_starts_in_a_repaired_tail() {
    use crate::engine::tests::{event, state};
    use brokkr_core::fold::{Cursor, LateTail};

    let mut run = state(Some("work"), Cursor::RequestEffect);
    let mut late = event(
        EventType::EffectStarted,
        json!({
            "effect_id": "late",
            "attempt_id": "late-attempt",
            KEPT_SITES: ["work:late"],
        }),
    );
    late.seq = 4;
    run.late_tail = Some(LateTail {
        repaired_at: 5,
        terminal_seq: 3,
        first_seq: 4,
        last_seq: 4,
        event_types: vec![EventType::EffectStarted],
        operator: "repairer".into(),
    });
    let applied = event(
        EventType::EffectStarted,
        json!({
            "effect_id": "applied",
            "attempt_id": "applied-attempt",
            KEPT_SITES: ["work"],
        }),
    );
    let events = [applied, late];
    let homes = owners(&events, &run).unwrap();
    assert_eq!(homes.keys().copied().collect::<Vec<_>>(), ["work"]);
    assert_eq!(homes["work"].attempt, "applied-attempt");
}

#[test]
fn kept_session_preparation_refuses_a_home_supplied_in_input() {
    use crate::engine::tests::single_body;

    let (_dir, mut engine) = crate::engine::effect_replay::tests::worktree_engine(
        single_body(vec!["driver".into()]),
        &["work"],
    );
    let seat = single_body(vec!["driver".into()]);
    let (body, case) = seat.selected(None).unwrap();
    let at = Dispatch {
        effect_id: "effect",
        attempt_id: "attempt",
        seat_name: "work",
        case,
        site_name: "work",
        body,
        gate: false,
        events: &[],
    };
    let input = json!({KEPT_SESSION_HOME: "/engine-kept"});
    assert!(matches!(
        prepare(&mut engine, &at, &Selection::new(), &input),
        Err(PreparationError::Supplied)
    ));
}
