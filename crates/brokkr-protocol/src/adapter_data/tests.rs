use std::collections::BTreeSet;

use super::{resume_shape_covers, CLAUDE_REJOIN_STANDINGS, REJOIN_SEAT_CLASS};

#[test]
fn resume_shape_covers_requires_class_boundary_and_hands() {
    assert_eq!(REJOIN_SEAT_CLASS, "work");
    assert!(resume_shape_covers(
        &[REJOIN_SEAT_CLASS],
        &["namespace"],
        Some("boxed"),
        REJOIN_SEAT_CLASS,
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["gate"],
        &["namespace"],
        Some("boxed"),
        "work",
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["work"],
        &["not applicable"],
        Some("boxed"),
        "work",
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["work"],
        &["namespace"],
        Some("none"),
        "work",
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["work"],
        &["namespace"],
        None,
        "work",
        "namespace",
        "boxed",
    ));
}

#[test]
fn claude_rejoin_standings_pairs_boxed_and_unboxed_work_shapes() {
    assert_eq!(
        CLAUDE_REJOIN_STANDINGS,
        [
            (("namespace", "boxed"), "boxed-workspace"),
            (("seatbelt", "boxed"), "boxed-workspace"),
            (("container", "boxed"), "boxed-workspace"),
            (("not applicable", "none"), "work-site"),
            (("container", "none"), "work-site"),
        ]
    );
    let keys: BTreeSet<(&str, &str)> = CLAUDE_REJOIN_STANDINGS
        .iter()
        .map(|(standing, _)| *standing)
        .collect();
    assert_eq!(keys.len(), CLAUDE_REJOIN_STANDINGS.len());
    for ((boundary, hands), shape) in CLAUDE_REJOIN_STANDINGS {
        let (boundaries, expected_hands) = match shape {
            "boxed-workspace" => (&["namespace", "seatbelt", "container"][..], "boxed"),
            "work-site" => (&["not applicable", "container"][..], "none"),
            other => panic!("unexpected claude resume shape: {other}"),
        };
        assert!(resume_shape_covers(
            &[REJOIN_SEAT_CLASS],
            boundaries,
            Some(expected_hands),
            REJOIN_SEAT_CLASS,
            boundary,
            hands,
        ));
    }
}
