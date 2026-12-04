use super::{resume_shape_covers, REJOIN_SEAT_CLASS};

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
