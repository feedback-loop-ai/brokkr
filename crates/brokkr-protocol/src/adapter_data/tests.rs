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
        ]
    );
    let keys: BTreeSet<(&str, &str)> = CLAUDE_REJOIN_STANDINGS
        .iter()
        .map(|(standing, _)| *standing)
        .collect();
    assert_eq!(keys.len(), CLAUDE_REJOIN_STANDINGS.len());
    let boxed_boundaries: &[&str] = &["namespace", "seatbelt", "container"];
    let work_site_boundaries: &[&str] = &["not applicable"];
    for ((boundary, hands), shape) in CLAUDE_REJOIN_STANDINGS {
        let (own_boundaries, own_hands, other_boundaries, other_hands) = match shape {
            "boxed-workspace" => (boxed_boundaries, "boxed", work_site_boundaries, "none"),
            "work-site" => (work_site_boundaries, "none", boxed_boundaries, "boxed"),
            other => panic!("unexpected Claude resume shape: {other}"),
        };
        assert!(resume_shape_covers(
            &[REJOIN_SEAT_CLASS],
            own_boundaries,
            Some(own_hands),
            REJOIN_SEAT_CLASS,
            boundary,
            hands,
        ));
        assert!(!resume_shape_covers(
            &[REJOIN_SEAT_CLASS],
            other_boundaries,
            Some(other_hands),
            REJOIN_SEAT_CLASS,
            boundary,
            hands,
        ));
    }
}
