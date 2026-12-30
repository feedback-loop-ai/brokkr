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

pub(crate) struct ToolchainBindCase {
    pub(crate) raw_bind: PathBuf,
    pub(crate) resolved_bind: PathBuf,
    pub(crate) scratch: PathBuf,
    pub(crate) expected_root: PathBuf,
    pub(crate) expected_bind: PathBuf,
}

fn absent_probe_leaf(dir: &Path) -> Option<PathBuf> {
    std::iter::once("brokkr-stage-probe".to_string())
        .chain((1..=64).map(|index| format!("brokkr-stage-probe-{index}")))
        .map(|leaf| dir.join(leaf))
        .find(|candidate| {
            matches!(
                candidate.symlink_metadata(),
                Err(err) if err.kind() == io::ErrorKind::NotFound
            )
        })
}

fn select_toolchain_bind_case(mounts: &[&Path]) -> Option<ToolchainBindCase> {
    let resolved_mounts: Vec<PathBuf> = mounts
        .iter()
        .copied()
        .filter(|entry| !entry.as_os_str().is_empty())
        .map(resolve_candidate)
        .collect();
    let mut preferred = mounts
        .iter()
        .copied()
        .find(|path| *path == Path::new("/usr/local"))
        .into_iter()
        .chain(mounts.iter().copied());
    preferred.find_map(|path| {
        let resolved_bind = path.canonicalize().ok()?;
        if !resolved_bind.is_dir() {
            return None;
        }
        let scratch = absent_probe_leaf(path)?;
        let expected_root = resolve_candidate(&scratch);
        let expected_bind = resolved_mounts
            .iter()
            .find(|mounted| expected_root.starts_with(mounted))?
            .clone();
        Some(ToolchainBindCase {
            raw_bind: path.to_path_buf(),
            resolved_bind,
            scratch,
            expected_root,
            expected_bind,
        })
    })
}

/// Select a workspace host mount that exists as a directory on this host
/// (preferring `/usr/local` when present) and build its expected refusal paths
/// through `resolve_candidate`, matching `check_stage_root`.
pub(crate) fn present_toolchain_bind_case() -> Option<ToolchainBindCase> {
    let empty = Sealed::default();
    let mounts = workspace_host_mounts(&empty);
    select_toolchain_bind_case(&mounts)
}

#[test]
fn select_toolchain_bind_case_avoids_symlinked_probe_leaf_and_reselects() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let mount_a = dir.path().join("mount-a");
    let mount_b = dir.path().join("mount-b");
    let unmounted = dir.path().join("unmounted");
    let absent = dir.path().join("absent");
    for path in [&workdir, &mount_a, &mount_b, &unmounted] {
        std::fs::create_dir(path).unwrap();
    }
    symlink(&unmounted, mount_a.join("brokkr-stage-probe")).unwrap();

    // A symlinked default probe leaf pointing outside mounts must not panic;
    // the fixture selects an absent probe leaf under the mount instead.
    let case = select_toolchain_bind_case(&[mount_a.as_path()])
        .expect("mount with symlinked default probe leaf must still yield a case");
    let mount_a_canon = mount_a.canonicalize().unwrap();
    assert_eq!(case.raw_bind, mount_a);
    assert_eq!(case.resolved_bind, mount_a_canon);
    assert_eq!(case.scratch, mount_a.join("brokkr-stage-probe-1"));
    assert_eq!(
        case.expected_root,
        mount_a_canon.join("brokkr-stage-probe-1")
    );
    assert_eq!(case.expected_bind, mount_a_canon);
    let mut input = sealed_with_bind(dir.path(), &workdir, &case.raw_bind);
    input["scratch_dir"] = json!(case.scratch);
    let err = create_ultra_stage_dir(workdir.to_str().unwrap(), &input, "brokkr-pi-")
        .err()
        .expect("selected absent probe leaf under mount must refuse");
    assert!(matches!(
        err,
        StageRootError::InsideMount { ref root, ref bind }
            if root == &case.expected_root && bind == &case.expected_bind
    ));

    // When every probe leaf under the first mount is occupied, selection moves
    // on to the next present mount without panicking.
    for index in 1..=64 {
        symlink(
            &unmounted,
            mount_a.join(format!("brokkr-stage-probe-{index}")),
        )
        .unwrap();
    }
    let fallback = select_toolchain_bind_case(&[mount_a.as_path(), mount_b.as_path()])
        .expect("exhausted mount must reselect the next present mount");
    let mount_b_canon = mount_b.canonicalize().unwrap();
    assert_eq!(fallback.raw_bind, mount_b);
    assert_eq!(fallback.scratch, mount_b.join("brokkr-stage-probe"));
    assert_eq!(
        fallback.expected_root,
        mount_b_canon.join("brokkr-stage-probe")
    );
    assert_eq!(fallback.expected_bind, mount_b_canon);

    assert!(select_toolchain_bind_case(&[absent.as_path()]).is_none());
}

#[test]
fn ultra_stage_dir_refuses_box_system_and_declared_binds_without_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let bind = dir.path().join("bind");
    let under_bind = bind.join("sub");
    let bind_link = dir.path().join("bind-link");
    for path in [&workdir, &under_bind] {
        std::fs::create_dir_all(path).unwrap();
    }
    symlink(&bind, &bind_link).unwrap();
    let cwd = workdir.to_str().unwrap();

    // System/toolchain read-only bind must refuse naming resolved root and bind.
    if let Some(case) = present_toolchain_bind_case() {
        let err = create_ultra_stage_dir(cwd, &json!({"scratch_dir": case.scratch}), "brokkr-pi-")
            .err()
            .expect("toolchain bind child must refuse");
        let text = err.to_string();
        assert!(
            matches!(
                err,
                StageRootError::InsideMount { ref root, ref bind }
                    if root == &case.expected_root && bind == &case.expected_bind
            ),
            "expected InsideMount({}, {}), got: {err:?}",
            case.expected_root.display(),
            case.expected_bind.display()
        );
        assert!(
            text.contains(&case.expected_root.display().to_string()),
            "must name root: {text}"
        );
        assert!(
            text.contains(&case.expected_bind.display().to_string()),
            "must name bind: {text}"
        );

        assert_eq!(
            outside_seat_paths(&case.raw_bind, cwd, &json!({})).unwrap(),
            case.resolved_bind
        );
    } else {
        eprintln!(
            "skipping host toolchain bind stage refusal: no workspace_host_mounts entry exists as a directory on this host"
        );
    }

    // Declared sealed bind (direct and via symlinked bind with absent child) must refuse.
    let expected_bind = resolve_candidate(&bind);
    for (sealed_bind, scratch) in [
        (bind.as_path(), under_bind.clone()),
        (bind_link.as_path(), bind_link.join("absent-child")),
    ] {
        let expected_root = resolve_candidate(&scratch);
        let mut bound_input = sealed_with_bind(dir.path(), &workdir, sealed_bind);
        bound_input["scratch_dir"] = json!(scratch);
        let err = create_ultra_stage_dir(cwd, &bound_input, "brokkr-pi-")
            .err()
            .expect("declared bind must refuse");
        let text = err.to_string();
        assert!(
            matches!(
                err,
                StageRootError::InsideMount { ref root, ref bind }
                    if root == &expected_root && bind == &expected_bind
            ),
            "expected InsideMount for sealed bind, got: {err:?}"
        );
        assert!(
            text.contains(&expected_root.display().to_string()),
            "must name root: {text}"
        );
        assert!(
            text.contains(&expected_bind.display().to_string()),
            "must name bind: {text}"
        );
    }

    let temp = Path::new(HOST_TEMP).canonicalize().unwrap();
    let err = create_ultra_stage_dir(HOST_TEMP, &json!({}), "brokkr-pi-")
        .err()
        .expect("HOST_TEMP as workdir must refuse");
    assert!(matches!(
        err,
        StageRootError::InsideMount { root, bind } if root == temp && bind == temp
    ));
}

fn run_stage_hooks(
    workdir: &Path,
    input: &Value,
    before_create: &mut dyn FnMut(&Path),
    after_stage_mkdir: &mut dyn FnMut(&OwnedFd, &OsStr),
    fd_path: &dyn Fn(&OwnedFd) -> io::Result<PathBuf>,
) -> Result<UltraStageDir, StageRootError> {
    create_ultra_stage_dir_with(
        workdir.to_str().unwrap(),
        input,
        "brokkr-pi-",
        None,
        StageHooks {
            before_create,
            after_stage_mkdir,
            fd_path,
        },
    )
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
    let staged = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": scratch}),
        &mut |checked| {
            assert_eq!(checked, candidate);
            std::fs::remove_file(&scratch).unwrap();
            symlink(&workdir, &scratch).unwrap();
        },
        &mut |_, _| {},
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

    let err = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": absent_leaf}),
        &mut |candidate| {
            assert_eq!(candidate, expected_candidate);
            symlink(&workdir, candidate).unwrap();
        },
        &mut |_, _| {},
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
fn ultra_stage_dir_refuses_intermediate_symlink_swap_for_absent_and_existing_scratch_root() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let mid = dir.path().join("mid");
    for path in [&workdir, &mid] {
        std::fs::create_dir(path).unwrap();
    }
    let absent_leaf = mid.join("absent-leaf");
    let expected_candidate = mid.canonicalize().unwrap().join("absent-leaf");

    // Swapping an intermediate ancestor to a symlink after resolve_candidate must refuse.
    let err = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": absent_leaf}),
        &mut |candidate| {
            assert_eq!(candidate, expected_candidate);
            std::fs::remove_dir(&mid).unwrap();
            symlink(&workdir, &mid).unwrap();
        },
        &mut |_, _| {},
        &resolve_fd_path,
    )
    .err()
    .expect("intermediate symlink swap before absent scratch creation must refuse");
    let assert_refused = |err: StageRootError, expected: &Path| {
        assert!(
            matches!(err, StageRootError::ScratchRoot { ref path, .. } if path == expected),
            "expected ScratchRoot naming {}, got: {err:?}",
            expected.display()
        );
        assert!(err.to_string().contains(&expected.display().to_string()));
        assert_eq!(std::fs::read_dir(&workdir).unwrap().count(), 0);
    };
    assert_refused(err, &expected_candidate);

    // Swapping an intermediate ancestor of an existing scratch root also refuses.
    let mid_existing = dir.path().join("mid-existing");
    let existing_leaf = mid_existing.join("scratch");
    std::fs::create_dir_all(&existing_leaf).unwrap();
    let expected_existing = existing_leaf.canonicalize().unwrap();
    let err = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": existing_leaf}),
        &mut |candidate| {
            assert_eq!(candidate, expected_existing);
            std::fs::remove_dir_all(&mid_existing).unwrap();
            symlink(&workdir, &mid_existing).unwrap();
        },
        &mut |_, _| {},
        &resolve_fd_path,
    )
    .err()
    .expect("intermediate symlink swap before existing scratch open must refuse");
    assert_refused(err, &expected_existing);

    // An absent scratch root with no leaf component (ending in `..`) refuses cleanly.
    let dotdot = dir.path().join("missing-parent/..");
    let err = create_ultra_stage_dir(
        workdir.to_str().unwrap(),
        &json!({"scratch_dir": dotdot}),
        "brokkr-pi-",
    )
    .err()
    .expect("absent scratch path ending in .. must refuse");
    assert!(
        matches!(
            err,
            StageRootError::ScratchRoot {
                kind: io::ErrorKind::InvalidInput,
                ..
            }
        ),
        "expected InvalidInput ScratchRoot, got: {err:?}"
    );

    assert!(
        matches!(
            create_scratch_root(Path::new("/")),
            Err(StageRootError::ScratchRoot {
                kind: io::ErrorKind::InvalidInput,
                ..
            })
        ),
        "root path with no parent must refuse"
    );

    // Direct open_dir_nofollow accepts root and rejects relative or non-normal components
    // before traversing any symlinked prefix (such as `/tmp` -> `/private/tmp` on macOS).
    let link_prefix = dir.path().canonicalize().unwrap().join("link-prefix");
    symlink(&workdir, &link_prefix).unwrap();
    let resolved_temp = Path::new(HOST_TEMP).canonicalize().unwrap();
    assert!(open_dir_nofollow(Path::new("/")).is_ok());
    for bad in [
        PathBuf::from("relative/path"),
        resolved_temp.join("..").join("tmp"),
        PathBuf::from("/tmp/../tmp"),
        link_prefix.join("..").join("work"),
    ] {
        assert_eq!(
            open_dir_nofollow(&bad).unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
            "path with non-normal component must fail InvalidInput: {}",
            bad.display()
        );
    }
    assert_ne!(
        open_dir_nofollow(&link_prefix).unwrap_err().kind(),
        io::ErrorKind::InvalidInput,
        "bare symlink without non-normal components must fail on openat nofollow"
    );
}

#[test]
fn ultra_stage_dir_refuses_real_directory_or_symlink_substituted_between_mkdir_and_open() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let external = dir.path().join("external");
    let decoy = dir.path().join("decoy");
    for path in [&workdir, &external, &decoy] {
        std::fs::create_dir(path).unwrap();
    }
    let external_canon = external.canonicalize().unwrap();
    let mut swapped_leaf = PathBuf::new();

    // Substituting a different real directory at the fresh leaf must fail the dev/ino identity check.
    let err = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": external}),
        &mut |_| {},
        &mut |parent_fd, leaf| {
            swapped_leaf = PathBuf::from(leaf);
            unlinkat(parent_fd, leaf, AtFlags::REMOVEDIR).unwrap();
            let leaf_path = external_canon.join(leaf);
            std::fs::rename(&decoy, &leaf_path).unwrap();
        },
        &resolve_fd_path,
    )
    .err()
    .expect("real directory substituted between mkdirat and openat must refuse");
    assert!(
        matches!(err, StageRootError::StageDirReplaced { ref path } if path == &swapped_leaf),
        "expected StageDirReplaced naming leaf, got: {err:?}"
    );
    assert!(err
        .to_string()
        .contains(&swapped_leaf.display().to_string()));
    let replacement = external_canon.join(&swapped_leaf);
    assert!(
        replacement.is_dir(),
        "replaced directory must be left untouched rather than unlinked"
    );
    assert_eq!(std::fs::read_dir(&replacement).unwrap().count(), 0);
    std::fs::remove_dir(&replacement).unwrap();

    // Substituting a symlink between mkdirat and openat refuses with I/O ELOOP.
    let err = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": external}),
        &mut |_| {},
        &mut |parent_fd, leaf| {
            unlinkat(parent_fd, leaf, AtFlags::REMOVEDIR).unwrap();
            symlink(&workdir, external_canon.join(leaf)).unwrap();
        },
        &resolve_fd_path,
    )
    .err()
    .expect("symlink substituted between mkdirat and openat must refuse");
    assert!(
        matches!(err, StageRootError::Io(_)),
        "expected Io refusal on ELOOP, got: {err:?}"
    );
    assert_eq!(std::fs::read_dir(&workdir).unwrap().count(), 0);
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
    let err = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": external}),
        &mut |_| {},
        &mut |_, _| {},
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

    let io_err = run_stage_hooks(
        &workdir,
        &json!({"scratch_dir": external}),
        &mut |_| {},
        &mut |_, _| {},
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
    assert_eq!(
        io_err.to_string(),
        "could not stage the private engine directory and launch configuration: permission denied"
    );
    assert_eq!(std::fs::read_dir(&external).unwrap().count(), 0);
}

#[test]
fn bound_stage_refuses_a_mounted_parent_or_an_escaped_directory_without_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let workdir = tempfile::tempdir_in(&root).unwrap();
    let work = workdir.path();
    let cwd = work.to_str().unwrap();
    assert!(matches!(
        create_stage_dir(cwd, &json!({}), "bound-", Some(work)),
        Err(StageRootError::InsideMount { root, bind }) if root == work && bind == work
    ));

    let escaped = root.parent().unwrap().join("elsewhere");
    let result = create_ultra_stage_dir_with(
        cwd,
        &json!({}),
        "bound-",
        Some(&root),
        StageHooks {
            before_create: &mut |_| {},
            after_stage_mkdir: &mut |_, _| {},
            fd_path: &|_| Ok(escaped.clone()),
        },
    );
    assert!(matches!(result, Err(StageRootError::StageDirReplaced { path }) if path == escaped));
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
}
