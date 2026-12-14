use super::*;
use serde_json::json;
use std::os::unix::fs::{symlink, PermissionsExt};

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
fn ultra_stage_dir_uses_external_scratch_creates_absent_leaf_and_falls_back_for_workdir() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let external = dir.path().join("external-scratch");
    let absent_leaf = dir.path().join("absent-scratch");
    let in_work = workdir.join(".brokkr/work/scratch");
    let link_to_work = dir.path().join("link-to-work");
    let file = dir.path().join("not-a-dir");
    for path in [&workdir, &external, &in_work] {
        std::fs::create_dir_all(path).unwrap();
    }
    symlink(&in_work, &link_to_work).unwrap();
    std::fs::write(&file, b"").unwrap();
    let cwd = workdir.to_str().unwrap();

    let staged =
        create_ultra_stage_dir(cwd, &json!({"scratch_dir": external}), "brokkr-pi-").unwrap();
    let staged_path = staged.path().to_path_buf();
    assert!(staged_path.starts_with(external.canonicalize().unwrap()));
    assert_eq!(
        staged_path.symlink_metadata().unwrap().permissions().mode() & 0o777,
        0o700
    );
    drop(staged);
    assert!(!staged_path.exists());

    // An absent external scratch root is created mode 0700 without following links.
    let staged_absent =
        create_ultra_stage_dir(cwd, &json!({"scratch_dir": absent_leaf}), "brokkr-pi-").unwrap();
    assert!(staged_absent
        .path()
        .starts_with(absent_leaf.canonicalize().unwrap()));
    assert_eq!(
        absent_leaf.symlink_metadata().unwrap().permissions().mode() & 0o777,
        0o700
    );
    drop(staged_absent);

    // Absent/empty/in-workdir scratch_dir falls back to the host root.
    let fallback = host_config_root(cwd, &json!({})).unwrap();
    for input in [
        json!({}),
        json!({"scratch_dir": ""}),
        json!({"scratch_dir": in_work}),
        json!({"scratch_dir": link_to_work}),
        json!({"scratch_dir": workdir.join("absent-in-work")}),
    ] {
        let staged = create_ultra_stage_dir(cwd, &input, "brokkr-pi-").unwrap();
        assert!(staged.path().starts_with(&fallback), "{input}");
    }

    // A non-directory external scratch_dir refuses naming the path.
    let err = create_ultra_stage_dir(cwd, &json!({"scratch_dir": file}), "brokkr-pi-")
        .err()
        .expect("file scratch_dir must refuse");
    let canonical_file = file.canonicalize().unwrap();
    assert!(matches!(
        err,
        StageRootError::ScratchRoot { ref path, .. } if path == &canonical_file
    ));
    assert!(err
        .to_string()
        .contains(&canonical_file.display().to_string()));
}

#[test]
fn ultra_stage_dir_refuses_box_system_and_declared_binds_without_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let bind = dir.path().join("bind");
    let under_bind = bind.join("sub");
    for path in [&workdir, &under_bind] {
        std::fs::create_dir_all(path).unwrap();
    }
    let cwd = workdir.to_str().unwrap();

    // System/toolchain read-only bind (/usr/local) must refuse naming root and bind.
    let err = create_ultra_stage_dir(cwd, &json!({"scratch_dir": "/usr/local/var"}), "brokkr-pi-")
        .err()
        .expect("/usr/local/var must refuse");
    let text = err.to_string();
    assert!(
        matches!(err, StageRootError::InsideMount { .. }),
        "expected InsideMount refusal, got: {err:?}"
    );
    assert!(text.contains("/usr/local/var"), "must name root: {text}");
    assert!(text.contains("/usr/local"), "must name bind: {text}");

    assert_eq!(
        outside_seat_paths(Path::new("/usr/local"), cwd, &json!({})).unwrap(),
        Path::new("/usr/local").canonicalize().unwrap()
    );

    // Declared sealed bind must refuse without falling back to host_config_root.
    let mut bound_input = sealed_with_bind(dir.path(), &workdir, &bind);
    bound_input["scratch_dir"] = json!(under_bind);
    let err = create_ultra_stage_dir(cwd, &bound_input, "brokkr-pi-")
        .err()
        .expect("declared bind must refuse");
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

    let temp = Path::new(HOST_TEMP).canonicalize().unwrap();
    let err = create_ultra_stage_dir(HOST_TEMP, &json!({}), "brokkr-pi-")
        .err()
        .expect("HOST_TEMP as workdir must refuse");
    assert!(matches!(
        err,
        StageRootError::InsideMount { root, bind } if root == temp && bind == temp
    ));
}

#[test]
fn ultra_stage_dir_uses_the_guarded_candidate_after_scratch_symlink_swap() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let external = dir.path().join("external");
    let scratch = dir.path().join("scratch");
    for path in [&workdir, &external] {
        std::fs::create_dir(path).unwrap();
    }
    symlink(&external, &scratch).unwrap();
    let candidate = external.canonicalize().unwrap();
    let staged = create_ultra_stage_dir_with(
        workdir.to_str().unwrap(),
        &json!({"scratch_dir": scratch}),
        "brokkr-pi-",
        &mut |checked| {
            assert_eq!(checked, candidate);
            std::fs::remove_file(&scratch).unwrap();
            symlink(&workdir, &scratch).unwrap();
        },
        &resolve_fd_path,
    )
    .unwrap();
    assert!(staged.path().starts_with(&candidate));
    assert_eq!(
        scratch.canonicalize().unwrap(),
        workdir.canonicalize().unwrap()
    );
    assert_eq!(std::fs::read_dir(&workdir).unwrap().count(), 0);
}

#[test]
fn ultra_stage_dir_refuses_symlink_planted_at_absent_scratch_leaf() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    std::fs::create_dir(&workdir).unwrap();
    let absent_leaf = dir.path().join("absent-leaf");
    let expected_candidate = dir.path().canonicalize().unwrap().join("absent-leaf");

    let err = create_ultra_stage_dir_with(
        workdir.to_str().unwrap(),
        &json!({"scratch_dir": absent_leaf}),
        "brokkr-pi-",
        &mut |candidate| {
            assert_eq!(candidate, expected_candidate);
            symlink(&workdir, candidate).unwrap();
        },
        &resolve_fd_path,
    )
    .err()
    .expect("planted symlink at absent scratch leaf must refuse");
    assert!(
        matches!(
            err,
            StageRootError::ScratchRoot { ref path, kind: io::ErrorKind::AlreadyExists }
                if path == &expected_candidate
        ),
        "expected ScratchRoot AlreadyExists, got: {err:?}"
    );
    assert!(err
        .to_string()
        .contains(&expected_candidate.display().to_string()));
    assert_eq!(
        std::fs::read_dir(&workdir).unwrap().count(),
        0,
        "nothing may be created or written through the planted symlink"
    );
}

#[test]
fn ultra_stage_dir_runs_mount_guard_on_the_open_descriptor_path() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let external = dir.path().join("external");
    for path in [&workdir, &external] {
        std::fs::create_dir(path).unwrap();
    }
    let mounted_fd_path = workdir.canonicalize().unwrap().join("brokkr-pi-escaped");
    let err = create_ultra_stage_dir_with(
        workdir.to_str().unwrap(),
        &json!({"scratch_dir": external}),
        "brokkr-pi-",
        &mut |_| {},
        &|_| Ok(mounted_fd_path.clone()),
    )
    .err()
    .expect("mounted path returned by descriptor resolution must refuse");
    assert!(
        matches!(
            err,
            StageRootError::InsideMount { ref root, ref bind }
                if root == &mounted_fd_path && bind == &workdir.canonicalize().unwrap()
        ),
        "expected InsideMount from descriptor path, got: {err:?}"
    );
    assert_eq!(
        std::fs::read_dir(&external).unwrap().count(),
        0,
        "failed descriptor guard must remove the newly created empty stage directory"
    );

    let io_err = create_ultra_stage_dir_with(
        workdir.to_str().unwrap(),
        &json!({"scratch_dir": external}),
        "brokkr-pi-",
        &mut |_| {},
        &|_| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "fd lookup denied",
            ))
        },
    )
    .err()
    .expect("descriptor resolution I/O error must refuse");
    assert!(matches!(
        io_err,
        StageRootError::Io(ref inner) if inner.kind() == io::ErrorKind::PermissionDenied
    ));
    assert!(io_err.to_string().contains("permission denied"));
    assert_eq!(std::fs::read_dir(&external).unwrap().count(), 0);
}
