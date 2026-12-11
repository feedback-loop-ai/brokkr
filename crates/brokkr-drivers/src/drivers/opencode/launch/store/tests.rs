use std::os::unix::fs::symlink;

use super::super::tests::durable_attempt;
use super::*;

#[test]
fn opencode_kept_store_reopen_refuses_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let attempt = durable_attempt(&root);
    let durable = DurableHome::open(&attempt).unwrap();
    let store = Store::cold(Some(&durable), &root).unwrap();
    let home = store.home.clone();
    drop(store);
    drop(durable.reopen(&home).unwrap());

    // Each link leads to the very directory the reopen would otherwise
    // accept. The refusal must come from the component walk.
    let moved = root.join("moved");
    for component in [
        attempt.parent().unwrap().parent().unwrap(),
        attempt.parent().unwrap(),
        attempt.as_path(),
        &home,
    ] {
        fs::rename(component, &moved).unwrap();
        symlink(&moved, component).unwrap();
        assert!(
            matches!(
                durable.reopen(&home),
                Err(LaunchError::KeptStore(error))
                    if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP))
            ),
            "{} was followed",
            component.display()
        );
        fs::remove_file(component).unwrap();
        fs::rename(&moved, component).unwrap();
    }
}
