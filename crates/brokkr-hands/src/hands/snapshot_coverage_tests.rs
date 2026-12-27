use super::*;

#[test]
fn walk_workspace_honors_skip_dir_and_non_descending_visit() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("skipped/nested")).unwrap();
    fs::create_dir_all(dir.path().join("pruned/nested")).unwrap();
    fs::write(dir.path().join("skipped/nested/a.txt"), "a").unwrap();
    fs::write(dir.path().join("pruned/nested/b.txt"), "b").unwrap();
    let mut visited = Vec::new();
    walk_workspace(
        dir.path(),
        Path::new(""),
        &[],
        &mut |_, rel| rel == Path::new("skipped"),
        &mut |_, rel, _| {
            visited.push(rel.to_path_buf());
            Ok(rel != Path::new("pruned"))
        },
    )
    .unwrap();
    assert_eq!(visited, vec![PathBuf::from("pruned")]);
}
