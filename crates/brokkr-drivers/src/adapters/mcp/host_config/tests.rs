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

#[test]
fn host_staging_refuses_roots_reachable_through_sealed_binds() {
    use crate::hands::SEALED_REACH;
    use brokkr_protocol::hands_data::{Sealed, Source};

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let bind = dir.path().join("bind");
    let alias = dir.path().join("alias");
    for path in [&workdir, &bind] {
        std::fs::create_dir(path).unwrap();
    }
    symlink(&bind, &alias).unwrap();
    let reach = Sealed::new(
        dir.path().to_path_buf(),
        Source::new(workdir.clone(), None),
        None,
        vec![Source::new(alias, None)],
        None,
    );
    let error = outside_seat_paths(
        &bind,
        workdir.to_str().unwrap(),
        &json!({SEALED_REACH: reach}),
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
