//! The protected walk, moved from the broker (#1091 ar14, W1): a link at
//! any component, a group-writable shared directory and another user's
//! directory each refuse, typed, and the private names stand at 0700
//! whatever the umask.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;

/// The private names one run state's root takes below [`STATE`].
const PRIVATE: [&str; 2] = ["run-states", "k"];

/// A HOME of a test's own, in a temporary directory whose every ancestor
/// the walk admits; `None` where the host offers none, said as the
/// boundary proofs say a skip.
pub(crate) fn home() -> Option<(tempfile::TempDir, PathBuf)> {
    let candidates = [
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        "/var/tmp".into(),
    ];
    let found = candidates.iter().find_map(|at| {
        let at = std::fs::canonicalize(at).ok()?;
        let dir = tempfile::tempdir_in(&at).ok()?;
        let home = std::fs::canonicalize(dir.path()).ok()?.join("home");
        std::fs::create_dir(&home).ok()?;
        let below = Below {
            shared: &[],
            private: &[],
            made: false,
        };
        walk_with(&home, below, &|_| Ok(()))
            .ok()
            .map(|_| (dir, home))
    });
    if found.is_none() {
        let required = crate::hands::boundary_evidence_required();
        crate::hands::skip_boundary_proof(required, "no protected location for a HOME");
    }
    found
}

/// The walk to the private names under `home`, made.
fn walked(home: &Path) -> Result<OwnedFd, Unprotected> {
    let below = Below {
        shared: &STATE,
        private: &PRIVATE,
        made: true,
    };
    run_state_with(home, below, &|_| Ok(()))
}

/// `home` and the names below it a walk takes, each as a path.
fn chain(home: &Path) -> Vec<PathBuf> {
    let names = STATE.iter().chain(&PRIVATE);
    let mut at = home.to_path_buf();
    names
        .map(|name| {
            at.push(name);
            at.clone()
        })
        .collect()
}

/// A link at any component, HOME's own included, refuses as that
/// component, and nothing is made through it: its target stays empty.
#[test]
fn a_link_at_any_component_refuses_as_that_component() {
    let Some((dir, home)) = home() else {
        return;
    };
    let planted = chain(&home);
    for (index, at) in planted.iter().enumerate() {
        let target = dir.path().join(format!("target-{index}"));
        std::fs::create_dir(&target).unwrap();
        for made in &planted[..index] {
            std::fs::create_dir_all(made).unwrap();
            std::fs::set_permissions(made, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        std::os::unix::fs::symlink(&target, at).unwrap();
        assert_eq!(walked(&home).err(), Some(Unprotected::Linked(at.clone())));
        assert_eq!(
            std::fs::read_dir(&target).unwrap().count(),
            0,
            "nothing made there"
        );
        std::fs::remove_file(at).unwrap();
    }
    let linked = home.with_file_name("linked-home");
    std::os::unix::fs::symlink(&home, &linked).unwrap();
    assert_eq!(walked(&linked).err(), Some(Unprotected::Linked(linked)));
}

/// A shared directory group or other may write refuses, as observed: a
/// group-writable `.local/state`.
#[test]
fn a_group_writable_shared_directory_refuses() {
    let Some((_dir, home)) = home() else {
        return;
    };
    let state = home.join(".local/state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o770)).unwrap();
    let refused = walked(&home).err();
    let owner = crate::hands::ids().0;
    let exposed = Unprotected::Exposed {
        at: state,
        owner,
        mode: 0o770,
    };
    assert_eq!(refused, Some(exposed));
    assert!(
        !home.join(".local/state/brokkr").exists(),
        "nothing made below it"
    );
}

/// Another user's directory refuses, shared or private: the walk's seam
/// reports `brokkr` as another uid's, which a test cannot chown.
#[test]
fn another_users_directory_refuses() {
    let Some((_dir, home)) = home() else {
        return;
    };
    FOREIGN.set(Some("brokkr".into()));
    let refused = walked(&home).err();
    FOREIGN.set(None);
    let Some(Unprotected::Exposed { at, owner, .. }) = refused else {
        panic!("another user's directory refuses: {refused:?}");
    };
    assert_eq!(at, home.join(".local/state/brokkr"));
    assert_eq!(owner, crate::hands::ids().0.wrapping_add(1));
    assert!(!home.join(".local/state/brokkr/run-states").exists());
}

/// Both existing private names must be exactly 0700. The walk judges
/// their actual modes, including special bits, and repairs neither.
#[test]
fn both_run_state_components_require_exactly_0700() {
    let Some((_dir, home)) = home() else {
        return;
    };
    walked(&home).unwrap();
    let owner = crate::hands::ids().0;
    for at in &chain(&home)[STATE.len()..] {
        for mode in [0o500, 0o2700, 0o750, 0o700] {
            std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap();
            let refused = walked(&home).err();
            let expected = (mode != 0o700).then_some(Unprotected::Exposed {
                at: at.clone(),
                owner,
                mode,
            });
            assert_eq!(refused, expected);
            assert_eq!(
                std::fs::metadata(at).unwrap().permissions().mode() & 0o7777,
                mode
            );
        }
    }
}

/// The environment key the umask role reads its umask from.
const UMASK_ROLE: &str = "BROKKR_TEST_PROTECTED_UMASK";

/// Under umask 002, Ubuntu's default, the private names are made 0700,
/// and the shared ones carry no group or other write; made in a child
/// this test executes, so no other test's makes run under its umask.
#[test]
fn the_run_state_walk_makes_0700_under_any_umask() {
    for mask in ["002", "777"] {
        umask_child(mask);
    }
}

#[test]
fn the_broker_keeps_mkdir_modes_under_a_restrictive_umask() {
    umask_child("200");
}

fn umask_child(mask: &str) {
    let exact = "protected::tests::umask_role";
    let seen = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", exact, "--ignored", "--nocapture"])
        .env(UMASK_ROLE, mask)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&seen.stdout);
    let err = String::from_utf8_lossy(&seen.stderr);
    assert!(seen.status.success(), "{out}{err}");
    assert!(out.contains("1 passed"), "the role ran: {out}");
}

/// The subprocess role. Only this child changes its process umask.
#[test]
#[ignore = "played only when a test re-executes this binary"]
fn umask_role() {
    let role = std::env::var(UMASK_ROLE).ok();
    let umask = role.and_then(|octal| rustix::fs::RawMode::from_str_radix(&octal, 8).ok());
    let (Some(umask), Some((_dir, home))) = (umask, home()) else {
        return;
    };
    if umask == 0o200 {
        assert_broker_umask(&home);
        return;
    }
    let before = rustix::process::umask(Mode::from_bits_truncate(umask));
    let made = walked(&home);
    rustix::process::umask(before);
    let held = made.unwrap();
    let modes: Vec<u32> = (chain(&home).iter())
        .map(|at| std::fs::metadata(at).unwrap().permissions().mode() & 0o7777)
        .collect();
    assert_eq!(modes, [0o700; 5], "every name made at 0700 under {umask:o}");
    assert_eq!(mode(&fstat(&held).unwrap()), 0o700);
}

/// As the broker's walk did before ar14, mkdir under this umask leaves
/// a shared component at 0500, then cannot make the name below it.
/// An owner-only final component at 0500 is still admitted.
fn assert_broker_umask(home: &Path) {
    let child = home.join(".local");
    let private = home.join("capabilities");
    let sync = |_: &OwnedFd| Ok(());
    let shared_walk = Below {
        shared: &STATE,
        private: &[],
        made: true,
    };
    let private_walk = Below {
        shared: &[],
        private: &["capabilities"],
        made: true,
    };
    let before = rustix::process::umask(Mode::from_bits_truncate(0o200));
    let shared_result = walk_with(home, shared_walk, &sync);
    let private_result = walk_with(home, private_walk, &sync);
    rustix::process::umask(before);

    assert_eq!(
        shared_result.err(),
        Some(Unprotected::Absent(child.join("state")))
    );
    assert_eq!(mode(&fstat(private_result.unwrap()).unwrap()), 0o500);
    for dir in [child, private] {
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o500);
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// #1091 M2: relative HOME refuses as `Unprotected::Home`; `step` with
/// `private = false` walks a shared directory; a mode-000 parent refuses with
/// `Unprotected::Unopened(EACCES)`; and a non-directory parent descriptor
/// refuses in `unentered` with `Unprotected::Unopened(ENOTDIR)`.
#[test]
fn protected_walk_and_step_refuse_relative_unreadable_and_file_parents() {
    let sync = |_: &OwnedFd| Ok(());
    let relative = Below {
        shared: &STATE,
        private: &[],
        made: false,
    };
    assert_eq!(
        walk_with(Path::new("relative/home"), relative, &sync).unwrap_err(),
        Unprotected::Home(PathBuf::from("relative/home"))
    );

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let parent = rustix::fs::openat(
        rustix::fs::CWD,
        &root,
        directory(),
        rustix::fs::Mode::empty(),
    )
    .unwrap();
    let shared_at = root.join("shared");
    let held = step(
        &parent,
        OsStr::new("shared"),
        &shared_at,
        (true, false),
        &sync,
    )
    .unwrap();
    drop(held);
    assert!(shared_at.is_dir());

    // Mode 000 parent -> openat returns EACCES -> Unprotected::Unopened.
    let shut = root.join("shut");
    std::fs::create_dir(&shut).unwrap();
    let shut_fd = rustix::fs::openat(
        rustix::fs::CWD,
        &shut,
        directory(),
        rustix::fs::Mode::empty(),
    )
    .unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let denied = step(
        &shut_fd,
        OsStr::new("child"),
        &shut.join("child"),
        (false, true),
        &sync,
    );
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        denied.unwrap_err(),
        Unprotected::Unopened(shut.join("child"), rustix::io::Errno::ACCESS)
    );

    // Regular-file parent descriptor -> openat returns ENOTDIR, and unentered's
    // statat also returns ENOTDIR -> Unprotected::Unopened(ENOTDIR).
    let file_path = root.join("not-a-dir");
    std::fs::write(&file_path, b"x").unwrap();
    let file_fd: OwnedFd = std::fs::File::open(&file_path).unwrap().into();
    let err = step(
        &file_fd,
        OsStr::new("child"),
        &file_path.join("child"),
        (false, true),
        &sync,
    )
    .unwrap_err();
    assert_eq!(
        err,
        Unprotected::Unopened(file_path.join("child"), rustix::io::Errno::NOTDIR)
    );
}

const EXHAUST_ROLE_ENV: &str = "BROKKR_PROTECTED_EXHAUST_ROLE";

#[test]
#[ignore = "played by protected_walk_reports_unopened_root_when_fds_exhausted"]
fn protected_walk_exhaust_root_role() {
    let sync = |_: &OwnedFd| Ok(());
    if std::env::var_os(EXHAUST_ROLE_ENV).is_none() {
        return;
    }
    let mut held = Vec::new();
    loop {
        match rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        ) {
            Ok(fd) => held.push(fd),
            Err(rustix::io::Errno::MFILE) => break,
            Err(other) => panic!("unexpected errno while exhausting fds: {other:?}"),
        }
    }
    let below = Below {
        shared: &[],
        private: &[],
        made: false,
    };
    let result = walk_with(Path::new("/tmp"), below, &sync);
    drop(held);
    assert_eq!(
        result.unwrap_err(),
        Unprotected::Unopened(PathBuf::from("/"), rustix::io::Errno::MFILE)
    );
}

#[test]
fn protected_walk_reports_unopened_root_when_fds_exhausted() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "protected::tests::protected_walk_exhaust_root_role",
            "--ignored",
        ])
        .env(EXHAUST_ROLE_ENV, "1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("1 passed"), "{stdout}");
}
