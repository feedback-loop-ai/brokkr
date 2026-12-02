use super::resume_shape_covers;

#[test]
fn resume_shape_covers_requires_class_boundary_and_hands() {
    assert!(resume_shape_covers(
        &["work"],
        &["namespace"],
        Some("boxed"),
        "work",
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
