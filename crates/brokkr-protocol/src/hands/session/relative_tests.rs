//! #1091 ar10, P3: the steps a session's tree takes by name, each made
//! relative to the directory it holds, every one proved by a replacement
//! put in place just before the step.

use std::os::unix::fs::PermissionsExt;

use super::*;

/// Move the directory at `at` aside to its `.old` name and put another,
/// empty and 0700, in its place: what a writer of the parent does just
/// before a step that would reach the entry by its name.
fn swapped(at: &Path) {
    std::fs::rename(at, at.with_extension("old")).unwrap();
    std::fs::create_dir(at).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// The staging entry standing in `tmp` beside its moved original, empty:
/// the replacement a refused make left as it was put.
fn replacement_left(tmp: &Path) -> PathBuf {
    let names = std::fs::read_dir(tmp).unwrap();
    let mut names: Vec<String> = names
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let kept = names.iter().map(|name| name.strip_suffix(".old"));
    assert_eq!(
        kept.map(|stem| stem.is_some()).collect::<Vec<_>>(),
        [false, true],
        "the replacement and the original moved aside: {names:?}"
    );
    assert!(names[0].starts_with(STAGING), "{names:?}");
    let staging = tmp.join(&names[0]);
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    staging
}

/// The staging step: a make refused after its mkdir(2) removes only the
/// directory it opened there, relative to its held parent and while that
/// name is still it. A refused lock, its staging entry replaced just
/// before the removal, and a walk refused because its entry was replaced
/// between the judgement and the mode set, each leave the replacement
/// standing, empty as it was put, beside the original moved aside.
/// Removal control: remove whatever stands at the staging name again
/// (the identity guard in `held::unstage` dropped), and both replacements
/// are removed.
#[test]
fn a_refused_make_removes_only_the_staging_tree_it_made() {
    let tmp = tempfile::tempdir().unwrap();
    held::UNSTAGING.set(Some(Box::new(swapped)));
    let made = Session::create_in(tmp.path(), "serve", flock, tests::no_space);
    let no_space = Some(Errno::NOSPC.raw_os_error());
    let refused = match made {
        Err(SessionError::Io(cause)) => cause.raw_os_error(),
        other => panic!("not the create's refusal: {other:?}"),
    };
    assert_eq!(refused, no_space, "the lock's create refused");
    replacement_left(tmp.path());

    let tmp = tempfile::tempdir().unwrap();
    walk::JUDGED.set(Some(Box::new(swapped)));
    let error = Session::create_in(tmp.path(), "serve", flock, create_lock).unwrap_err();
    let staging = replacement_left(tmp.path());
    let SessionError::Io(cause) = &error else {
        panic!("{error:?}");
    };
    let changed = Unprivate::Changed { path: staging };
    let refused = cause.get_ref().and_then(|inner| inner.downcast_ref());
    assert_eq!(refused, Some(&changed));
}

/// The staging step's other ends: a make whose mkdir(2) is refused has
/// nothing of its own to remove, and removes nothing; one whose entry was
/// replaced by a file before its open cannot name the entry as its own,
/// and leaves it, said; and one whose entry is gone by its rollback finds
/// nothing to remove.
#[test]
fn a_make_that_never_held_its_staging_tree_removes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let sealed = tmp.path().join("sealed");
    std::fs::create_dir(&sealed).unwrap();
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o500)).unwrap();
    let refused = Session::create_in(&sealed, "serve", flock, create_lock).unwrap_err();
    let SessionError::Io(cause) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(cause.raw_os_error(), Some(Errno::ACCESS.raw_os_error()));
    assert_eq!(std::fs::read_dir(&sealed).unwrap().count(), 0);

    let tmp = tempfile::tempdir().unwrap();
    let filed = |at: &Path| {
        std::fs::remove_dir(at).unwrap();
        std::fs::write(at, "a file").unwrap();
    };
    walk::MADE.set(Some(Box::new(filed)));
    Session::create_in(tmp.path(), "serve", flock, create_lock).unwrap_err();
    let names = std::fs::read_dir(tmp.path()).unwrap();
    let names: Vec<_> = names.map(|entry| entry.unwrap().path()).collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert_eq!(std::fs::read_to_string(&names[0]).unwrap(), "a file");
    let unidentified = tree::Unheld::Unidentified {
        path: PathBuf::from("/s"),
    };
    assert_eq!(
        unidentified.to_string(),
        "hands: '/s' could not be opened as the directory made there, so it is left as it stands"
    );

    let tmp = tempfile::tempdir().unwrap();
    let gone = |at: &Path| std::fs::remove_dir(at).unwrap();
    held::UNSTAGING.set(Some(Box::new(gone)));
    Session::create_in(tmp.path(), "serve", flock, tests::no_space).unwrap_err();
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
}

/// The placement step's own last look: the name the descriptor gives is
/// held to it, so a directory put at that name after the open is named
/// refuses as unresolved, and nothing is made.
#[cfg(target_os = "linux")]
#[test]
fn a_placement_whose_open_is_renamed_before_its_name_is_held_refuses() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let outside = root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    opener::NAMED.set(Some(Box::new(swapped)));
    let unasked = |_: &Path, _: &str| -> Result<bool, std::convert::Infallible> {
        unreachable!("refused before Git is asked")
    };
    let refused = Placement::of(&outside.join("state"), &work, unasked).unwrap_err();
    let unresolved = Misplaced::Unresolved {
        path: outside.join("state"),
        cause: said(Errno::NOENT).to_string(),
    };
    assert_eq!(refused, unresolved);
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

/// What a session make refused with, as the walk's own variant.
fn changed_by(made: Result<Session, SessionError>) -> Unprivate {
    let Err(SessionError::Io(cause)) = made else {
        panic!("the session was published: {made:?}");
    };
    let refused = cause.get_ref().and_then(|inner| inner.downcast_ref());
    refused.cloned().unwrap_or_else(|| panic!("{cause}"))
}

/// The publication step: the rename that publishes a session's tree is
/// made relative to its held parent, and the names on either side of it
/// are held to the tree. A staging entry replaced before the publication
/// refuses at its staging name, and one replaced between that check and
/// the rename refuses at its published name; each replacement is left
/// as it was put, empty, and no session is published. Removal controls:
/// drop the check before the rename, and the first refuses at the
/// published name instead; drop the check after it, and the second is
/// published over the replacement.
#[test]
fn a_session_is_published_only_while_its_names_are_its_tree() {
    let tmp = tempfile::tempdir().unwrap();
    held::PUBLISHING.set(Some(Box::new(swapped)));
    let made = Session::create_in(tmp.path(), "serve", flock, create_lock);
    let staging = replacement_left(tmp.path());
    assert_eq!(changed_by(made), Unprivate::Changed { path: staging });

    let tmp = tempfile::tempdir().unwrap();
    held::RENAMING.set(Some(Box::new(swapped)));
    let made = Session::create_in(tmp.path(), "serve", flock, create_lock);
    let names = std::fs::read_dir(tmp.path()).unwrap();
    let names: Vec<_> = names.map(|entry| entry.unwrap().path()).collect();
    let published = names
        .iter()
        .find(|name| owner_pid(&name.file_name().unwrap().to_string_lossy()).is_some());
    let published = published.unwrap_or_else(|| panic!("{names:?}")).clone();
    assert_eq!(
        names.len(),
        2,
        "the replacement published and the original aside: {names:?}"
    );
    assert_eq!(std::fs::read_dir(&published).unwrap().count(), 0);
    assert_eq!(changed_by(made), Unprivate::Changed { path: published });
}

/// The reap step: the next start's reap removes only the tree its probe
/// identified, relative to the root it holds. A dead owner's free tree,
/// replaced once its probe answered (`PROBED`) by a directory holding a
/// file, is kept and said as replaced, and the replacement keeps its
/// file. Removal control: remove the probed tree by its path again
/// (`tree::remove_tree` in `removed`), and the replacement is reaped.
#[test]
fn the_reap_removes_only_the_tree_its_probe_identified() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = tests::unheld(tmp.path(), "serve", &tests::dead_pid().to_string());
    let replaced = |at: &Path| {
        swapped(at);
        std::fs::write(at.join("kept"), "").unwrap();
    };
    PROBED.set(Some(Box::new(replaced)));
    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    assert_eq!(reaped.removed().count(), 0, "{reaped}");
    let why = "it was replaced after its probe, and it is left as it stands".to_string();
    assert_eq!(reaped.kept().collect::<Vec<_>>(), [(tree.as_path(), why)]);
    assert!(tree.join("kept").exists(), "the replacement keeps its file");
}

/// The reap's unseal: a dead owner's free tree whose root its owner can
/// search but not read is set to 0700 through the descriptor its probe
/// read it by, and reaped. On every host (#1091 ar11, R3): where the
/// reap's open needs read, it opens the root only after unsealing it
/// (`held::UNSEALING`; the Apple build is unmeasured here), and the
/// listing, which changes nothing, leaves the root at 0100. Removal
/// control: no unseal in `removed`, and the tree is kept as unremovable.
#[test]
fn the_reap_unseals_a_probed_root_it_cannot_read_and_removes_it() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = tests::unheld(tmp.path(), "serve", &tests::dead_pid().to_string());
    std::fs::set_permissions(&tree, std::fs::Permissions::from_mode(0o100)).unwrap();
    list_reapable_in(tmp.path(), flock);
    let mode = std::fs::metadata(&tree).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o100, "the listing unseals nothing");
    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    assert_eq!(reaped.removed().count(), 1, "{reaped}");
    assert_eq!(reaped.kept().count(), 0, "{reaped}");
    assert!(!tree.exists(), "the unreadable tree is reaped");
}

/// #1091 ar12, M3: where the reap's open needs read, as macOS's does, a
/// tree is unsealed only once its liveness is known. Played here by an
/// open that needs read (`O_RDONLY`, not Linux's `O_PATH`), in the shared
/// code (`held::unsealed_by`): a search-only (0100) tree whose owner is
/// this live process, a dead owner's whose lock is held, and (#1091 ar13,
/// M3) a dead owner's with a directory at its lock's name, which the
/// reaper's own probe refuses as no regular file, each keep their refused
/// open and their 0100; a dead owner's free one is unsealed to 0700 and
/// opened. The Apple build stays unverified here, and its by-name chmod
/// stays the macOS slice's (T2). Removal controls: unseal before learning
/// liveness (the gate dropped), and every kept tree is widened to 0700;
/// open and lock the lock entry with no regular-file check again (ar12's
/// `removable_unread`), and the directory-locked tree is widened.
#[test]
fn a_tree_is_unsealed_only_once_its_owner_is_dead_and_its_lock_free() {
    let tmp = tempfile::tempdir().unwrap();
    let root = rustix::fs::open(tmp.path(), DESCEND, Mode::empty()).unwrap();
    let reading: held::Open = |root, name| {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        rustix::fs::openat(root, name, flags, Mode::empty())
    };
    let dead = tests::dead_pid().to_string();
    let live = tests::unheld(tmp.path(), "serve", &std::process::id().to_string());
    let (_session, locked) = tests::held_under(tmp.path(), &dead);
    let free = tests::unheld(tmp.path(), "serve", &dead);
    let directory = tests::unheld(tmp.path(), "serve", &dead);
    std::fs::remove_file(directory.join(LOCK)).unwrap();
    std::fs::create_dir(directory.join(LOCK)).unwrap();
    let mode = |tree: &Path| std::fs::metadata(tree).unwrap().permissions().mode() & 0o7777;
    for tree in [&live, &locked, &free, &directory] {
        std::fs::set_permissions(tree, std::fs::Permissions::from_mode(0o100)).unwrap();
    }
    for kept in [&live, &locked, &directory] {
        let opened = held::unsealed_by(reading, root.as_fd(), kept.file_name().unwrap());
        assert_eq!(opened.map(drop), Err(Errno::ACCESS), "{}", kept.display());
        assert_eq!(
            mode(kept),
            0o100,
            "{}: kept, it keeps its mode",
            kept.display()
        );
    }
    let opened = held::unsealed_by(reading, root.as_fd(), free.file_name().unwrap());
    assert!(opened.is_ok(), "{opened:?}");
    assert_eq!(mode(&free), 0o700, "the dead owner's free tree is unsealed");
    for tree in [&live, &locked, &directory] {
        std::fs::set_permissions(tree, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// #1091 ar9's correctness HIGH, reached by the reap step: a placed
/// start reaps through no link. A run state whose session root is a link
/// to a directory holding a dead owner's free tree reaps nothing, keeps
/// the root whole and says so (#1091 ar11, R2), and the tree stands.
/// Removal control: open the session root by its path, following it, and
/// the tree there is reaped.
#[test]
fn a_placed_reap_follows_no_link_to_its_session_root() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let (state, elsewhere) = (root.join("state"), root.join("elsewhere"));
    for made in [&state, &elsewhere] {
        std::fs::create_dir(made).unwrap();
    }
    let tree = tests::unheld(&elsewhere, "serve", &tests::dead_pid().to_string());
    let outside = |_: &Path, _: &str| -> Result<bool, std::convert::Infallible> {
        unreachable!("a run state outside the worktree asks Git nothing")
    };
    // The link is put there once the start is placed: placed through it,
    // the start is refused first (#1091 ar12, H1).
    let placement = Placement::of(&state, &work, outside).unwrap();
    std::os::unix::fs::symlink(&elsewhere, state.join(SESSIONS)).unwrap();
    let linked = Misplaced::Linked {
        state: state.clone(),
        at: state.join(SESSIONS),
    };
    let replaced = Placement::of(&state, &work, outside).map(|_| ());
    assert_eq!(replaced, Err(linked));
    // A link opened as a directory without following it: ENOTDIR on
    // Linux, ELOOP elsewhere (unmeasured here).
    #[cfg(target_os = "linux")]
    let linked = said(Errno::NOTDIR);
    #[cfg(not(target_os = "linux"))]
    let linked = said(Errno::LOOP);
    let why = format!(
        "its run state is not admitted, so nothing in it is reaped: {}: {linked}",
        state.join(SESSIONS).display()
    );
    let kept = placement.reap();
    assert_eq!(kept.removed().count(), 0, "{kept}");
    assert_eq!(
        kept.kept().collect::<Vec<_>>(),
        [(state.join(SESSIONS).as_path(), why)]
    );
    assert!(tree.exists(), "the tree beyond the link stands");
    // A temporary directory's placement reaps in the directory it holds.
    let placement = Placement::temporary(&elsewhere, &work, outside).unwrap();
    assert_eq!(placement.reap().removed().count(), 1);
    assert!(!tree.exists(), "the tree in the held directory is reaped");
}
