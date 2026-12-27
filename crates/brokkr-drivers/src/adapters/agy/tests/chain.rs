//! Workspace ancestor-chain protection for `brokkr driver agy` (#1217):
//! refusing any directory from the filesystem root to the working directory,
//! or any existing `.agents` entry in one, that another user could write or
//! redirect between the launch check and agy's start.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

use super::*;
use crate::adapters::tests::binding;
use crate::drivers::tests::helpers::{invoke_kind, launch_ctx, strings};
use crate::drivers::{DriverError, LaunchContext, SeatArgv};

/// A temporary directory whose canonical ancestor chain passes
/// [`home::unconfigured`] (owned by this user or root, writable by nobody
/// else, and carrying no `.agents` configuration), so tests pass both on
/// hosts whose `/tmp` is `01777` (such as Linux CI) and inside a hands box
/// (#1217).
pub(crate) fn workspace_tempdir() -> tempfile::TempDir {
    let mut candidates = vec![std::env::temp_dir()];
    if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR") {
        candidates.push(std::path::PathBuf::from(xdg));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.to_path_buf());
        }
    }
    let base = candidates
        .into_iter()
        .filter_map(|dir| std::fs::canonicalize(dir).ok())
        .find(|dir| dir.to_str().is_some_and(|s| home::unconfigured(s).is_ok()))
        .expect("no directory with an operator-protected, unconfigured ancestor chain exists");
    let dir = tempfile::tempdir_in(base).unwrap();
    chmod(dir.path(), 0o700);
    dir
}

/// Set directory permissions cleanly (used before assertions and to restore
/// mode `0o700` so tempdir cleanup always succeeds).
fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Pure predicate truth table: every `(is_dir, uid, mode, euid)` branch binds
/// directly, including root ownership, foreign ownership, group/other write
/// bits, sticky shared directories (`0o1777`), and non-directory entries.
#[test]
fn trusted_dir_parts_binds_every_type_owner_and_write_bit_combination() {
    let euid = 1000;
    assert!(home::trusted_dir_parts(true, euid, 0o700, euid));
    assert!(home::trusted_dir_parts(true, euid, 0o755, euid));
    assert!(home::trusted_dir_parts(true, euid, 0o000, euid));
    assert!(home::trusted_dir_parts(true, 0, 0o755, euid));
    assert!(!home::trusted_dir_parts(true, euid + 1, 0o700, euid));
    assert!(!home::trusted_dir_parts(true, euid + 1, 0o755, euid));
    assert!(!home::trusted_dir_parts(true, euid, 0o775, euid));
    assert!(!home::trusted_dir_parts(true, euid, 0o757, euid));
    assert!(!home::trusted_dir_parts(true, euid, 0o1777, euid));
    assert!(!home::trusted_dir_parts(true, 0, 0o1777, euid));
    assert!(!home::trusted_dir_parts(false, euid, 0o755, euid));
    assert!(!home::trusted_dir_parts(false, 0, 0o755, euid));
}

/// Group-writable (`0o775`), world-writable (`0o757`), and sticky
/// world-writable (`0o1777`, like `/tmp`) directories refuse both when they
/// sit above the working directory and when they are the working directory
/// itself, naming the offending directory. Tightening back to `0o700` admits.
#[test]
fn a_writable_or_sticky_shared_ancestor_or_workdir_is_refused_naming_it() {
    let root = workspace_tempdir();
    let base = root.path().canonicalize().unwrap();
    let above = base.join("shared");
    let workdir = above.join("a/b/c");
    std::fs::create_dir_all(&workdir).unwrap();
    for dir in [&above, &above.join("a"), &above.join("a/b"), &workdir] {
        chmod(dir, 0o700);
    }
    let resolved = home::resolved(workdir.to_str().unwrap()).unwrap();
    assert!(home::unconfigured(&resolved).is_ok());

    for mode in [0o775, 0o757, 0o1777] {
        chmod(&above, mode);
        let err = home::unconfigured(&resolved);
        chmod(&above, 0o700);
        assert!(
            matches!(&err, Err(LaunchError::Unprotected(path)) if *path == above),
            "ancestor mode {mode:#o}: {err:?}"
        );

        chmod(&workdir, mode);
        let err = home::unconfigured(&resolved);
        chmod(&workdir, 0o700);
        assert!(
            matches!(&err, Err(LaunchError::Unprotected(path)) if *path == workdir),
            "workdir mode {mode:#o}: {err:?}"
        );
    }
    assert!(home::unconfigured(&resolved).is_ok());
}

/// A foreign-owned ancestor (tested via `unconfigured_for`), a symlink
/// standing where a directory component was resolved, a missing directory,
/// and an unreadable ancestor (`0o000`) all fail closed with exact variants.
fn workdir_fixture() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
    let root = workspace_tempdir();
    let base = root.path().canonicalize().unwrap();
    let workdir = base.join("work");
    std::fs::create_dir(&workdir).unwrap();
    chmod(&workdir, 0o700);
    let resolved = home::resolved(workdir.to_str().unwrap()).unwrap();
    (root, base, workdir, resolved)
}

#[test]
fn a_foreign_owned_ancestor_symlink_component_or_unreadable_dir_refuses() {
    let (_root, base, workdir, resolved) = workdir_fixture();

    // Foreign-owned ancestor: the first directory from `/` down owned by the
    // real euid is rejected when judged for a different non-root effective uid.
    let real_euid = rustix::process::geteuid().as_raw();
    let mut chain: Vec<PathBuf> = Path::new(&resolved)
        .ancestors()
        .map(Path::to_path_buf)
        .collect();
    chain.reverse();
    let expected_foreign = chain
        .iter()
        .find(|dir| std::fs::symlink_metadata(dir).unwrap().uid() != 0)
        .expect("workdir under workspace_tempdir has a non-root directory")
        .clone();
    let foreign_euid = real_euid.wrapping_add(1).max(1);
    let foreign = home::unconfigured_for(&resolved, foreign_euid);
    assert!(
        matches!(&foreign, Err(LaunchError::Unprotected(path)) if *path == expected_foreign),
        "foreign euid {foreign_euid}: {foreign:?}"
    );

    // Symlink component standing at a path handed to unconfigured (simulating
    // a component swapped after canonicalize): refused without following.
    let link = base.join("swapped");
    std::os::unix::fs::symlink(&workdir, &link).unwrap();
    let symlinked = home::unconfigured(link.to_str().unwrap());
    assert!(
        matches!(&symlinked, Err(LaunchError::Unprotected(path)) if *path == link),
        "{symlinked:?}"
    );

    // Missing directory in chain: refused as Unread naming the missing path.
    let gone = base.join("gone");
    let missing = home::unconfigured(gone.to_str().unwrap());
    assert!(
        matches!(&missing, Err(LaunchError::Unread(path, _)) if *path == gone),
        "{missing:?}"
    );

    // Unreadable ancestor (`0o000`, owned by operator): `dir` metadata is
    // readable via parent search permission, then `dir/.agents` refuses Unread.
    let locked = base.join("locked");
    std::fs::create_dir(&locked).unwrap();
    chmod(&locked, 0o000);
    let unread = home::unconfigured(locked.to_str().unwrap());
    chmod(&locked, 0o700);
    assert!(
        matches!(&unread, Err(LaunchError::Unread(path, _)) if *path == locked.join(".agents")),
        "{unread:?}"
    );
}

/// An existing `.agents` entry inside a protected directory is refused when it
/// is a writable directory or a symlink (so another user cannot plant
/// `hooks.json` inside or through it), while a private `.agents` directory
/// without agy's configuration files is admitted.
#[test]
fn an_existing_agents_entry_that_is_writable_or_symlink_refuses_while_private_clean_admits() {
    let (_root, base, workdir, resolved) = workdir_fixture();
    let agents = workdir.join(".agents");

    // Clean private `.agents` directory with an unrelated file is admitted.
    std::fs::create_dir(&agents).unwrap();
    chmod(&agents, 0o700);
    std::fs::write(agents.join("README.md"), "notes").unwrap();
    assert!(home::unconfigured(&resolved).is_ok());

    // Writable `.agents` directories refuse naming `.agents` even when empty
    // of agy's three configuration files.
    for mode in [0o775, 0o757, 0o1777] {
        chmod(&agents, mode);
        let err = home::unconfigured(&resolved);
        chmod(&agents, 0o700);
        assert!(
            matches!(&err, Err(LaunchError::Unprotected(path)) if *path == agents),
            ".agents mode {mode:#o}: {err:?}"
        );
    }
    std::fs::remove_dir_all(&agents).unwrap();

    // Symlink `.agents` (both dangling and pointing to a clean private dir)
    // refuses naming `.agents`.
    std::os::unix::fs::symlink(base.join("nowhere"), &agents).unwrap();
    let dangling = home::unconfigured(&resolved);
    assert!(
        matches!(&dangling, Err(LaunchError::Unprotected(path)) if *path == agents),
        "{dangling:?}"
    );
    std::fs::remove_file(&agents).unwrap();

    let elsewhere = base.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    chmod(&elsewhere, 0o700);
    std::os::unix::fs::symlink(&elsewhere, &agents).unwrap();
    let pointed = home::unconfigured(&resolved);
    assert!(
        matches!(&pointed, Err(LaunchError::Unprotected(path)) if *path == agents),
        "{pointed:?}"
    );
}

/// Through both `World::run` and `AgyDriver` (with sealed versions so the
/// `--version` probe would otherwise run), a working directory beneath a
/// sticky world-writable ancestor (`0o1777`) refuses with
/// `LaunchError::Unprotected`, never starts `agy` (not even `--version`),
/// leaves no engine HOME behind, and masks any bound secret in the path.
#[test]
fn a_seat_under_a_sticky_world_writable_ancestor_never_starts_agy_and_masks_secrets() {
    let mut world = World::new();
    let shared = world.path("shared-agy-chain-secret-42");
    let seat = shared.join("seat");
    std::fs::create_dir_all(&seat).unwrap();
    let bin = fake_agy(&seat, TOOL_LESS, "", true, 0);
    chmod(&shared, 0o1777);

    let mut input = world.input(None);
    input["workdir"] = json!(&seat);
    input["result_path"] = json!(seat.join("result.json"));
    let messages = world.run(&bin, &["--model", FLASH], input.clone(), None);
    let error = ended(&messages).and_then(|(_, error, _)| error);
    assert_eq!(
        error,
        Some(LaunchError::Unprotected(shared.clone()).to_string())
    );
    assert!(!seat.join("argv").exists(), "agy must never start");
    assert!(world.homes_gone());

    // Through `AgyDriver::pre_spawn_check`, bound secrets standing in the
    // offending ancestor path are masked and no `--version` probe runs.
    let secret = [binding("CHAIN_SECRET", "agy-chain-secret-42")];
    let driver_seat = SeatArgv::parse_for(AdapterKind::Agy, &strings(&["--model", FLASH]));
    let workdir = seat.to_str().unwrap();
    let ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(secret.into()),
        ..launch_ctx(bin.to_str().unwrap(), &driver_seat, workdir, &input)
    };
    let err = invoke_kind(AdapterKind::Agy, &ctx, false)
        .err()
        .expect("sticky world-writable ancestor must refuse before spawn");
    chmod(&shared, 0o700);
    assert!(
        matches!(
            err,
            DriverError::MaskedAgy(ref msg)
                if msg.contains("[secret:CHAIN_SECRET]")
                    && !msg.contains("agy-chain-secret-42")
                    && msg.contains("#1217")
        ),
        "{err:?}"
    );
    assert!(
        !seat.join("argv").exists(),
        "pre_spawn_check must prevent even --version from spawning"
    );
}
