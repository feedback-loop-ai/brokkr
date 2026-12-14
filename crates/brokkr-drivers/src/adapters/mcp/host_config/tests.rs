use super::*;
use serde_json::json;
use std::os::unix::fs::symlink;

#[test]
fn host_staging_refuses_roots_reachable_through_seat_paths_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let scratch = dir.path().join("scratch");
    let results = dir.path().join("results");
    let alias = dir.path().join("alias");
    for path in [&workdir, &scratch, &results] {
        std::fs::create_dir(path).unwrap();
    }
    symlink(&scratch, &alias).unwrap();
    let input = json!({"scratch_dir": alias, "result_path": results.join("result.json")});
    let cwd = workdir.to_str().unwrap();
    for reachable in [&workdir, &scratch, &results] {
        let error = outside_seat_paths(reachable, cwd, &input).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the host temporary directory is inside the seat's paths"
        );
    }
    assert_eq!(
        outside_seat_paths(&dir.path().join("missing"), cwd, &input)
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
}

fn sealed_with_bind(root: &Path, workdir: &Path, bind: &Path) -> Value {
    use crate::hands::SEALED_REACH;
    use brokkr_protocol::hands_data::{Sealed, Source};

    let reach = Sealed::new(
        root.to_path_buf(),
        Source::new(workdir.to_path_buf(), None),
        None,
        vec![Source::new(bind.to_path_buf(), None)],
        None,
    );
    json!({SEALED_REACH: reach})
}

#[test]
fn host_staging_refuses_roots_reachable_through_sealed_binds() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let bind = dir.path().join("bind");
    let alias = dir.path().join("alias");
    for path in [&workdir, &bind] {
        std::fs::create_dir(path).unwrap();
    }
    symlink(&bind, &alias).unwrap();
    let error = outside_seat_paths(
        &bind,
        workdir.to_str().unwrap(),
        &sealed_with_bind(dir.path(), &workdir, &alias),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(
        error.to_string(),
        "the host temporary directory is inside the seat's paths"
    );
}

#[test]
fn host_stage_root_uses_external_scratch_dir_and_falls_back_for_seat_paths() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let external = dir.path().join("external-scratch");
    let in_work = workdir.join(".brokkr/work/scratch");
    let link_to_work = dir.path().join("link-to-work");
    let file = dir.path().join("not-a-dir");
    for path in [&workdir, &external, &in_work] {
        std::fs::create_dir_all(path).unwrap();
    }
    symlink(&in_work, &link_to_work).unwrap();
    std::fs::write(&file, b"").unwrap();
    let cwd = workdir.to_str().unwrap();

    assert_eq!(
        host_stage_root(cwd, &json!({"scratch_dir": external})).unwrap(),
        external.canonicalize().unwrap()
    );
    let fallback = host_config_root(cwd, &json!({})).unwrap();
    for input in [
        json!({}),
        json!({"scratch_dir": ""}),
        json!({"scratch_dir": in_work}),
        json!({"scratch_dir": link_to_work}),
        json!({"scratch_dir": file}),
        json!({"scratch_dir": dir.path().join("missing")}),
    ] {
        assert_eq!(host_stage_root(cwd, &input).unwrap(), fallback, "{input}");
    }
}

#[test]
fn host_stage_root_refuses_box_system_and_declared_binds_without_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let bind = dir.path().join("bind");
    let under_bind = bind.join("sub");
    for path in [&workdir, &under_bind] {
        std::fs::create_dir_all(path).unwrap();
    }
    let cwd = workdir.to_str().unwrap();

    // System/toolchain read-only bind (/usr/local) must refuse naming root and bind.
    let err = host_stage_root(cwd, &json!({"scratch_dir": "/usr/local/var"})).unwrap_err();
    let text = err.to_string();
    assert!(
        matches!(err, StageRootError::InsideMount { .. }),
        "expected InsideMount refusal, got: {err:?}"
    );
    assert!(text.contains("/usr/local/var"), "must name root: {text}");
    assert!(text.contains("/usr/local"), "must name bind: {text}");

    // Also verified via outside_seat_paths on an existing toolchain path.
    let err = outside_seat_paths(Path::new("/usr/local"), cwd, &json!({})).unwrap_err();
    assert_eq!(
        err.to_string(),
        "the host temporary directory is inside the seat's paths"
    );

    // Declared sealed bind must refuse without falling back to host_config_root.
    let mut bound_input = sealed_with_bind(dir.path(), &workdir, &bind);
    bound_input["scratch_dir"] = json!(under_bind);
    let err = host_stage_root(cwd, &bound_input).unwrap_err();
    let text = err.to_string();
    assert!(
        matches!(err, StageRootError::InsideMount { .. }),
        "expected InsideMount refusal for sealed bind, got: {err:?}"
    );
    assert!(
        text.contains(&under_bind.canonicalize().unwrap().display().to_string()),
        "must name root: {text}"
    );
    assert!(
        text.contains(&bind.canonicalize().unwrap().display().to_string()),
        "must name bind: {text}"
    );

    // host_config_root failure surfaces as StageRootError::Io.
    let err = host_stage_root("/tmp", &json!({})).unwrap_err();
    assert!(
        matches!(err, StageRootError::Io(_)),
        "expected StageRootError::Io when /tmp is workdir, got: {err:?}"
    );
    assert!(err.to_string().contains("could not stage pi's private"));
}
