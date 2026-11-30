//! #1091 ar15, H1: the trees at a run state's old layout positions are
//! listed read-only, following no link from the repository's root down,
//! and nothing in them, or through a link, is touched.

use std::os::unix::fs::PermissionsExt;

use super::*;

/// Every entry below `root`, observed without following a link: its path,
/// its mode, and a file's bytes.
fn snapshot(root: &Path) -> Vec<(PathBuf, u32, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(at) = stack.pop() {
        let meta = std::fs::symlink_metadata(&at).unwrap();
        let bytes = meta.is_file().then(|| std::fs::read(&at).unwrap());
        found.push((at.clone(), meta.permissions().mode(), bytes));
        if meta.is_dir() {
            stack.extend(std::fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()));
        }
    }
    found.sort();
    found
}

/// A run state's old trees under `repo`, at the layout `anchor` names
/// (`.forge` or `.brokkr/state`): `hands` holding a session tree and
/// `scratch` a seat tree, each with a file. The run state's path.
fn planted(repo: &Path, anchor: &str) -> PathBuf {
    let state = repo.join(anchor);
    for (tree, name) in [
        (SESSIONS, "brokkr-hands-serve-1-x"),
        (SEAT_SCRATCH, "attempt"),
    ] {
        let at = state.join(tree).join(name);
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("kept"), tree).unwrap();
    }
    state
}

/// #1091 ar15, H1: a real legacy tree, a library's `.forge` or an adopter's
/// `.brokkr/state`, is listed as standing at both its trees and left
/// byte-identical, modes included. A run state at no layout position, or
/// one whose chain is absent, lists nothing.
#[test]
fn a_real_legacy_tree_is_listed_and_left_byte_identical() {
    for anchor in [".forge", ".brokkr/state"] {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let state = planted(&repo, anchor);
        let before = snapshot(dir.path());
        assert_eq!(
            legacy_trees(&state),
            [
                Legacy::Standing(state.join(SESSIONS)),
                Legacy::Standing(state.join(SEAT_SCRATCH)),
            ],
            "{anchor}"
        );
        assert_eq!(snapshot(dir.path()), before, "{anchor}: nothing moved");
        assert_eq!(legacy_trees(&repo.join("elsewhere")), [], "{anchor}");
        assert_eq!(legacy_trees(&dir.path().join("gone").join(anchor)), []);
    }
}

/// #1091 ar15, H1: a link swapped in at the repository's root, at the
/// adopter's `.brokkr`, at `state`, at a library's `.forge`, and at each of
/// `hands` and `scratch`, each to a directory outside holding a legacy tree
/// of its own: the listing names that component as linked and lists
/// nothing through it, and nothing anywhere, outside or in, is moved.
/// Removal control: open the repository's root with links followed
/// (`rustix::fs::open(root, DESCEND, ..)` in `legacy_trees`), and the
/// root-swap case lists the replacement's trees as standing.
#[test]
fn a_link_at_any_component_is_listed_as_linked_and_not_read() {
    let cases: [(&str, &str); 6] = [
        (".brokkr/state", ""),
        (".brokkr/state", ".brokkr"),
        (".brokkr/state", ".brokkr/state"),
        (".forge", ".forge"),
        (".brokkr/state", ".brokkr/state/hands"),
        (".brokkr/state", ".brokkr/state/scratch"),
    ];
    for (anchor, swapped) in cases {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let state = planted(&repo, anchor);
        let outside = dir.path().join("outside");
        planted(&outside, anchor);
        let (at, target) = (repo.join(swapped), outside.join(swapped));
        let at = match swapped {
            "" => repo.clone(),
            _ => at,
        };
        std::fs::rename(&at, dir.path().join("moved")).unwrap();
        std::os::unix::fs::symlink(&target, &at).unwrap();
        let before = snapshot(dir.path());
        let listed = legacy_trees(&state);
        let want = match swapped {
            ".brokkr/state/hands" => vec![
                Legacy::Linked(at.clone()),
                Legacy::Standing(state.join(SEAT_SCRATCH)),
            ],
            ".brokkr/state/scratch" => vec![
                Legacy::Standing(state.join(SESSIONS)),
                Legacy::Linked(at.clone()),
            ],
            _ => vec![Legacy::Linked(at.clone())],
        };
        assert_eq!(listed, want, "a link at '{swapped}'");
        assert_eq!(snapshot(dir.path()), before, "'{swapped}': nothing moved");
    }
}

/// #1091 ar15, H1: what is no tree lists nothing, and what cannot be
/// observed is said with its errno, never read as absent. A file at
/// `.brokkr` or at `hands` lists nothing there; a directory above the
/// repository that does not stand, a `.brokkr` that cannot be searched,
/// and a run state that cannot be searched are each listed unread.
#[cfg(target_os = "linux")]
#[test]
fn what_is_no_tree_lists_nothing_and_an_unobserved_component_is_said() {
    let moded = |at: &Path, mode| {
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let state = planted(&repo, ".brokkr/state");
    std::fs::remove_dir_all(state.join(SESSIONS)).unwrap();
    std::fs::write(state.join(SESSIONS), "a file").unwrap();
    let scratch = Legacy::Standing(state.join(SEAT_SCRATCH));
    assert_eq!(legacy_trees(&state), [scratch]);
    moded(&state, 0o000);
    let unread = |tree| Legacy::Unread(state.join(tree), Errno::ACCESS);
    assert_eq!(
        legacy_trees(&state),
        [unread(SESSIONS), unread(SEAT_SCRATCH)]
    );
    moded(&state, 0o700);
    moded(&repo.join(".brokkr"), 0o000);
    assert_eq!(
        legacy_trees(&state),
        [Legacy::Unread(state.clone(), Errno::ACCESS)]
    );
    moded(&repo.join(".brokkr"), 0o700);
    let filed = dir.path().join("filed");
    std::fs::create_dir(&filed).unwrap();
    std::fs::write(filed.join(".brokkr"), "a file").unwrap();
    assert_eq!(legacy_trees(&filed.join(".brokkr/state")), []);
    let gone = dir.path().join("gone/repo/.forge");
    let above = Legacy::Unread(dir.path().join("gone"), Errno::NOENT);
    assert_eq!(legacy_trees(&gone), [above]);
}
