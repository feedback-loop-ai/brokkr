use super::*;

#[test]
fn passed_run_refuses_primary_commondir_before_spawning() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let workdir = dir.path().join("work");
    let artifacts = dir.path().join("artifacts");
    let session_dir = dir.path().join("session");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(workdir.join(".git")).unwrap();
    std::fs::write(workdir.join(".git/commondir"), "..\n").unwrap();
    std::fs::create_dir_all(&artifacts).unwrap();
    std::fs::create_dir_all(&session_dir).unwrap();
    let spec = HandsSpec::default();
    let facts = crate::hands::GitFacts {
        git_dir: None,
        common_dir: None,
        identity: Vec::new(),
    };
    let sealed = crate::hands::seal(&spec, &home, &workdir, &facts, None);
    let session = Anchor::open(&session_dir).unwrap();
    let passed = Passed {
        spec: &spec,
        workdir: &workdir,
        artifacts: &artifacts,
        sealed: &sealed,
        session: &session,
        identity: Some(&[]),
        bundle_root: None,
        masks: Masks::Placed(None),
    };
    let err = passed
        .run(Path::new("/nonexistent-bwrap"), &["true".into()])
        .unwrap_err();
    assert!(err.starts_with("namespace: "), "unexpected error: {err}");
}
