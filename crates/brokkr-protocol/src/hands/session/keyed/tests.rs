//! A run state's root under the engine's protected per-user root (#1091
//! ar14, W2): its key is a name read from the run state's spelling, never
//! a place; the root is reached by the protected walk; and what a box's
//! seat does to the worktree after a placement moves no session.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;
use crate::hands::tests::{fixture, git, homed};
use crate::hands::{list_reapable_keyed, reap_keyed, Placement, Session, SEAT_SCRATCH};

/// An asker a placement outside the worktree never asks.
fn unasked(_: &Path, _: &str) -> Result<bool, std::convert::Infallible> {
    unreachable!("a run state's root outside the worktree asks Git nothing")
}

/// A key is the sha256 of the run state's spelling from its repository's
/// root as that root resolves, so a link a seat puts at `.brokkr` changes
/// no key, and nothing of the worktree below the root is made or entered:
/// an adopter's and a library's run state each key to their root's
/// canonical spelling and the layout's names.
#[test]
fn a_key_is_the_spelling_from_the_repositorys_root_never_a_place() {
    let (_dir, root, work) = fixture();
    let adopter = work.join(".brokkr/state");
    let spelled = |text: &Path| {
        use std::os::unix::ffi::OsStrExt;
        brokkr_core::canonical::sha256_bytes(text.as_os_str().as_bytes())
    };
    assert_eq!(StateKey::of(&adopter).as_str(), spelled(&adopter));
    std::fs::create_dir(root.join("zzz")).unwrap();
    std::os::unix::fs::symlink(root.join("zzz"), work.join(".brokkr")).unwrap();
    assert_eq!(
        StateKey::of(&adopter).as_str(),
        spelled(&adopter),
        "the link moves no key"
    );
    assert_eq!(
        std::fs::read_dir(root.join("zzz")).unwrap().count(),
        0,
        "nothing made"
    );
    let linked = root.join("linked-work");
    std::os::unix::fs::symlink(&work, &linked).unwrap();
    let library = StateKey::of(&linked.join(".forge"));
    assert_eq!(
        library.as_str(),
        spelled(&work.join(".forge")),
        "the root resolves"
    );
}

/// A key read from the wire is 64 lowercase hex digits, or refused, typed,
/// its words pinned once.
#[test]
fn a_key_read_from_the_wire_is_64_lowercase_hex_digits() {
    let good = "a".repeat(64);
    assert_eq!(StateKey::try_from(good.clone()).map(String::from), Ok(good));
    for bad in [
        "A".repeat(64),
        "a".repeat(63),
        "../x".to_string(),
        String::new(),
    ] {
        assert_eq!(StateKey::try_from(bad.clone()), Err(Unkeyed(bad)));
    }
    assert_eq!(
        Unkeyed("x".into()).to_string(),
        "'x' is not a run state's key: 64 lowercase hex digits"
    );
}

/// The journal's seat scratch root reads back into its HOME and key by
/// its names alone, and any other path reads as none.
#[test]
fn a_recorded_scratch_root_reads_back_into_its_home_and_key() {
    let keyed = Keyed::of(Path::new("/home/u"), Path::new("/w/.forge"));
    let scratch = keyed.path().join(SEAT_SCRATCH);
    assert_eq!(Keyed::of_scratch(&scratch), Some(keyed.clone()));
    let names = format!(
        "/home/u/.local/state/brokkr/run-states/{}",
        keyed.key().as_str()
    );
    assert_eq!(keyed.path(), PathBuf::from(names));
    for other in [
        PathBuf::from("/w/.forge/scratch"),
        keyed.path().join("hands"),
        PathBuf::from("/home/u/.local/state/brokkr/run-states/nothex/scratch"),
        PathBuf::from("/home/u/.local/x/brokkr/run-states")
            .join(keyed.key().as_str())
            .join(SEAT_SCRATCH),
    ] {
        assert_eq!(Keyed::of_scratch(&other), None, "{}", other.display());
    }
}

/// #1091 ar13's correctness HIGH 3: a session's run state's root is held,
/// so renaming the adopter's `.brokkr` between its placement and its first
/// session moves nothing. The session stands under the root at its key,
/// its seat scratch root beside it, and nothing stands in the worktree or
/// where `.brokkr` went. Removal control: put the session back under
/// `<state>/hands`, and it is made where `.brokkr` was renamed to.
#[test]
fn a_rename_in_the_worktree_after_placement_moves_no_session() {
    let (_dir, root, work) = fixture();
    let nested = work.join("nested");
    std::fs::create_dir_all(nested.join(".brokkr/state")).unwrap();
    git(&work, &["init", "-q"]);
    homed(&root);
    let keyed = Keyed::of(&root.join("home"), &nested.join(".brokkr/state"));
    let placement = Placement::of(&keyed, &nested, unasked).unwrap();
    std::fs::rename(nested.join(".brokkr"), work.join("moved")).unwrap();
    std::fs::create_dir(nested.join(".brokkr")).unwrap();
    let session = Session::placed("test", &placement).unwrap();
    assert!(
        session.path().starts_with(keyed.path().join("hands")),
        "{session:?}"
    );
    let scratch = std::fs::metadata(keyed.path().join(SEAT_SCRATCH)).unwrap();
    assert_eq!(scratch.permissions().mode() & 0o7777, 0o700);
    for left in [work.join("moved"), nested.join(".brokkr")] {
        let found: Vec<_> = walked(&left);
        assert!(found.iter().all(|at| !at.ends_with("hands")), "{found:?}");
    }
}

/// Every path below `at`.
fn walked(at: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![at.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path.clone());
            }
            found.push(path);
        }
    }
    found
}

/// A run state's root reached for a reap or its dry run is reached by the
/// protected walk making nothing: absent, it reaps and lists nothing and
/// makes nothing; with a link at a component, here `run-states`, each
/// keeps its session root whole, typed as the walk's refusal at that link,
/// and the tree beyond the link and its mode stand. On a clean chain, a
/// dead owner's free tree is reaped.
#[test]
fn a_keyed_reap_walks_to_its_root_and_follows_no_link() {
    let (_dir, root, _work) = fixture();
    homed(&root);
    let keyed = Keyed::of(&root.join("home"), &root.join("state"));
    assert_eq!(reap_keyed(&keyed), super::super::Reaped::default());
    assert_eq!(
        list_reapable_keyed(&keyed),
        super::super::Listing::default()
    );
    assert!(!root.join("home/.local").exists(), "nothing is made");
    let elsewhere = root.join("elsewhere");
    let key = elsewhere.join(keyed.key().as_str());
    for made in [key.join("hands"), key.join(SEAT_SCRATCH)] {
        std::fs::create_dir_all(&made).unwrap();
        std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let dead = super::super::tests::dead_pid().to_string();
    let tree = super::super::tests::unheld(&key.join("hands"), "serve", &dead);
    let brokkr = root.join("home/.local/state/brokkr");
    std::fs::create_dir_all(&brokkr).unwrap();
    std::os::unix::fs::symlink(&elsewhere, brokkr.join(RUN_STATES)).unwrap();
    use super::super::{admitted::Unadmitted, Kept};
    use crate::tree::TreeError;

    let linked = Unprotected::Linked(brokkr.join(RUN_STATES));
    let unadmitted = Unadmitted::Unprotected(linked);
    let why = Kept::Unadmitted(unadmitted.clone());
    let reaped = reap_keyed(&keyed);
    assert_eq!(reaped.removed().count(), 0, "{reaped}");
    let [(path, kept)] = reaped.kept.as_slice() else {
        panic!("expected one kept root: {reaped:?}");
    };
    let sessions = keyed.path().join("hands");
    assert_eq!((path, kept), (&sessions, &why));
    let listed = list_reapable_keyed(&keyed);
    assert_eq!(listed.kept().count(), 0);
    let [found] = listed.reapable.as_slice() else {
        panic!("expected one refused listing: {listed:?}")
    };
    let Err(TreeError::Io { path, cause }) = &found.count else {
        panic!("expected the typed listing refusal: {found:?}");
    };
    assert_eq!((&found.tree, path), (&sessions, &sessions));
    assert_eq!(
        cause
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Kept>()),
        Some(&why)
    );

    let scratch = keyed.path().join(SEAT_SCRATCH);
    let attempt = scratch.join("attempt");
    let outside = key.join(SEAT_SCRATCH).join("attempt");
    std::fs::create_dir(&outside).unwrap();
    let remove = crate::hands::remove_seat_tree(&attempt).unwrap_err();
    let count = crate::hands::count_seat_tree(&attempt).unwrap_err();
    for refused in [remove, count] {
        let TreeError::Io { path, cause } = refused else {
            panic!("expected a root refusal: {refused:?}");
        };
        assert_eq!(path, scratch);
        assert_eq!(
            cause
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<Unadmitted>()),
            Some(&unadmitted)
        );
    }
    assert!(outside.is_dir());
    assert!(tree.is_dir(), "the tree beyond the link stands");
    std::fs::remove_file(brokkr.join(RUN_STATES)).unwrap();
    std::fs::rename(&elsewhere, brokkr.join(RUN_STATES)).unwrap();
    std::fs::set_permissions(
        brokkr.join(RUN_STATES),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    std::fs::set_permissions(keyed.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(reap_keyed(&keyed).removed().count(), 1);
}

/// #1091 ar14, M5: a link at a run state's own name, entered as an anchor
/// by the one opener, is `Misplaced::Linked`, as one on its chain is, and
/// nothing is made through it. Removal control: drop the final component's
/// look (`RunState::anchor` without its `descended`), and the walk's
/// untyped refusal answers.
#[test]
fn a_link_at_a_run_states_own_name_is_linked() {
    let (_dir, root, work) = fixture();
    let (state, elsewhere) = (work.join(".forge"), root.join("elsewhere"));
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &state).unwrap();
    let refused = super::super::RunState::of(&state).unwrap().anchor().err();
    let linked = crate::hands::Misplaced::Linked {
        state: state.clone(),
        at: state.clone(),
    };
    let Some(super::super::Unanchored::Misplaced(misplaced)) = refused else {
        panic!("not the typed link: {refused:?}");
    };
    assert_eq!(misplaced, linked);
    assert_eq!(
        std::fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "nothing made"
    );
}
