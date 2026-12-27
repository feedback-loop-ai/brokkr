use super::*;

#[test]
fn is_bare_shape_and_expected_checkout_edge_cases() {
    let dir = tempfile::tempdir().unwrap();
    let no_head = dir.path().join("no-head");
    std::fs::create_dir(&no_head).unwrap();
    assert!(!is_bare_shape(&no_head));

    let head_and_objects = dir.path().join("head-objects");
    std::fs::create_dir_all(head_and_objects.join("objects")).unwrap();
    std::fs::write(head_and_objects.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    assert!(!is_bare_shape(&head_and_objects));

    let head_and_commondir = dir.path().join("head-commondir");
    std::fs::create_dir(&head_and_commondir).unwrap();
    std::fs::write(head_and_commondir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(head_and_commondir.join("commondir"), "..\n").unwrap();
    assert!(is_bare_shape(&head_and_commondir));

    assert_eq!(
        expected_checkout(&dir.path().join("does-not-exist")),
        Ok(CheckoutDiscovery::NoRepository)
    );
    let regular = dir.path().join("regular");
    std::fs::write(&regular, "x").unwrap();
    assert!(matches!(
        expected_checkout(&regular.join("child")),
        Err(GitPinError::Io { .. })
    ));
}
