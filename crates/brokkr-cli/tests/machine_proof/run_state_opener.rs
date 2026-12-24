//! #1091 ar13, O2: no production code outside the one opener opens or
//! makes a run state's folder. Every production call of a primitive that
//! opens or makes a file or directory by path or in a held directory, in
//! the trees that place, make, reap or probe a run state's folders, listed
//! by its file below the crates directory and the function it sits in,
//! with the one-line reason it stands. A new call fails this test until it
//! is listed here with its reason.

use std::path::{Path, PathBuf};

/// The trees that place, make, reap or probe a run state's folders: the
/// protocol's hands and broker sources, its removal walk (`tree.rs`) and
/// protected walk (`protected.rs`, #1091 ar14, W1), the engine, places and
/// the sweep, and the CLI's hands, sweep and doctor sources, the doctor's
/// paths among them (#1091 ar14, M2).
const TREES: [&str; 19] = [
    "brokkr-hands/src/hands.rs",
    "brokkr-hands/src/hands",
    "brokkr-hands/src/broker.rs",
    "brokkr-hands/src/broker",
    "brokkr-hands/src/tree.rs",
    "brokkr-hands/src/protected.rs",
    "brokkr-runtime/src/engine.rs",
    "brokkr-runtime/src/engine",
    "brokkr-runtime/src/lock_file.rs",
    "brokkr-runtime/src/places.rs",
    "brokkr-runtime/src/places",
    "brokkr-runtime/src/sweep.rs",
    "brokkr-runtime/src/sweep",
    "brokkr-cli/src/hands.rs",
    "brokkr-cli/src/hands",
    "brokkr-cli/src/verbs/sweep.rs",
    "brokkr-cli/src/verbs/sweep",
    "brokkr-cli/src/doctor.rs",
    "brokkr-cli/src/doctor",
];

/// The primitives that open, make, list, count or remove a file or a
/// directory: listing (`read_dir`, `Dir::read_from`), `openat2`, and the
/// removal walk's path and held forms joined the opens and makes (#1091
/// ar14, M2).
///
/// The matcher reads one line at a time for these spellings, and so cannot
/// see: a call split across lines between its name and its `(`; a
/// primitive imported or re-exported under another name (`use ... as`); one
/// reached through a function pointer or a macro; or a `std::fs` call
/// spelled as a method (`Path::read_dir`). A token or syntax matcher is the
/// next round's (P4).
const PRIMITIVES: [&str; 15] = [
    "fs::open(",
    "openat(",
    "openat2(",
    "mkdirat(",
    "create_dir_all(",
    "create_dir(",
    "File::open(",
    "OpenOptions",
    "DirBuilder",
    "read_dir(",
    "Dir::read_from(",
    "remove_tree(",
    "count_tree(",
    "remove_tree_in(",
    "count_tree_in(",
];

/// Whether `path` is test code: a `tests.rs`, a `*_tests.rs`, or any file
/// below a `tests` or `*_tests` directory.
fn is_test(path: &Path) -> bool {
    path.iter().any(|part| {
        let part = part.to_str().unwrap_or_default();
        let part = part.strip_suffix(".rs").unwrap_or(part);
        part == "tests" || part.ends_with("_tests")
    })
}

/// Each production call of each primitive in `TREES`, as its file below
/// the crates directory, the function it sits in and the primitive. A
/// comment line and a `use` line are no call.
fn calls() -> Vec<(String, String, &'static str)> {
    let crates_dir = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<PathBuf> = TREES.iter().map(|tree| crates_dir.join(tree)).collect();
    while let Some(at) = stack.pop() {
        if at.is_dir() {
            stack.extend(
                std::fs::read_dir(&at)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else if at.extension().is_some_and(|ext| ext == "rs") && !is_test(&at) {
            files.push(at);
        }
    }
    let mut found = Vec::new();
    for path in files {
        let file = path
            .strip_prefix(crates_dir)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let content = std::fs::read_to_string(&path).unwrap();
        let mut function = String::new();
        for line in content.lines() {
            let code = line.trim_start();
            if code.starts_with("//") || code.starts_with("use ") {
                continue;
            }
            if let Some(at) = code.find("fn ") {
                let named = code[at + 3..].split(['(', '<']).next().unwrap_or_default();
                function = named.to_string();
            }
            for primitive in PRIMITIVES {
                for _ in code.matches(primitive) {
                    found.push((file.clone(), function.clone(), primitive));
                }
            }
        }
    }
    found.sort();
    found
}

/// Calls added as direction routes and their tests landed, each with its
/// reason; the same exactness rule holds them as the arrays above.
const ADDED: &[(&str, &str, &str, &str)] = &[
    (
        "brokkr-hands/src/hands/git/config_record/discovery.rs",
        "process_node",
        "File::open(",
        "a configuration file opened while recording direction routes, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/config_record/discovery.rs",
        "resolve_spelling",
        "File::open(",
        "a configuration file opened while recording direction routes, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "budget_inputs_count_real_entries_and_declared_missing_locations",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "budget_inputs_count_real_entries_and_declared_missing_locations",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "budget_inputs_count_real_entries_and_declared_missing_locations",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "discovery_names",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "fill_admin",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "flood",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "init",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "init",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "link",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "new",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "stall_alternate_chain",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "stall_alternate_chain",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "stall_alternates",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "stall_loose_objects",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "stall_loose_objects",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/mod.rs",
        "write",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/operations.rs",
        "verify_commit_kind",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/ordinary.rs",
        "hooks",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/ordinary.rs",
        "large_store",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/ordinary.rs",
        "plan",
        "read_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/ordinary.rs",
        "shared",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/ordinary.rs",
        "shared",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "bare",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "bare",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "build",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "entry",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "entry",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "main_worktree",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "main_worktree",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "special",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "template",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/refused.rs",
        "template",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "build",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "build",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "build",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "build",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "component",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "converging",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "converging_late",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "directories",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "environment",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "environment",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "environment",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "external",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "held",
        "create_dir(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/corpus/routes.rs",
        "nested",
        "create_dir_all(",
        "test-support corpus fixture code, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/direction.rs",
        "prune_candidates",
        "read_dir(",
        "a direction-bearing file or directory observed, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/direction/close.rs",
        "worktree_admins",
        "read_dir(",
        "the common directory's worktree administration listed at close, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/direction/observe.rs",
        "sorted_children",
        "read_dir(",
        "a pinned Git or common direction directory listed, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/direction/record.rs",
        "hash_regular",
        "OpenOptions",
        "a direction regular file opened to digest it, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/route.rs",
        "read_regular_bounded",
        "OpenOptions",
        "a direction route file opened non-blocking and bounded, never a run state's folder",
    ),
    (
        "brokkr-hands/src/hands/git/route.rs",
        "read_small_file",
        "OpenOptions",
        "a small route file opened with O_NOFOLLOW, never a run state's folder",
    ),
];

/// The opener, protocol hands/session/opener.rs: the one code that opens a
/// run state's anchor and every component from its repository's root down
/// to it, following no link.
const OPENER: &str = "the opener";

/// Below a descriptor the opener handed: the walk, the reap and the probe
/// open or make a name in a directory held open, following no link there,
/// and never reach a run state's folder by a path.
const HELD: &str = "a name in a held directory, reached from the opener, following no link";

/// The run state's anchor in the worktree and what the engine keeps in it,
/// made by path (#1091 ar14, M1): `results`, `artifacts` and the store's
/// folder, the anchor and a missing `.brokkr` above it made through a link
/// that stands there, not by the opener. What it makes holds no hands or
/// scratch: those stand under the protected per-user root, which no box can
/// write (W2), so a link here moves no seat scratch; the evidence root's own
/// checks judge `artifacts` before a box is handed it.
const ANCHOR: &str = "the run state's anchor and results, artifacts or the store's folder in it, \
     made by path, through a link standing on its chain: it holds no hands or scratch";

/// The protected walk, protocol protected.rs (#1091 ar14, W1): from `/`,
/// one plain name at a time, no link followed, every component judged; how
/// a run state's root under the protected per-user root, and the broker's
/// coordination root, are reached.
const WALK: &str = "the protected walk from `/`, following no link, every component judged";

/// A seat tree or a session tree in the seat scratch or session root a
/// reap, a removal or a count holds, that root reached by the protected
/// walk or the opener and admitted (#1091 ar14, L1).
const ADMITTED: &str = "a tree in a held, admitted root, reached by the protected walk or the \
     opener, following no link";

/// The removal walk below a root it holds: each entry opened or listed in
/// its held parent, following no link.
const BELOW: &str = "an entry below a tree held open, following no link";

/// A function's own definition line, which the matcher reads as its name.
const DEFINED: &str = "its own definition: no call";

/// The protocol's sources, by file and function, with what each call
/// opens or makes and why it stands.
const PROTOCOL: &[(&str, &str, &str, &str)] = &[
    ("brokkr-hands/src/broker/ledger.rs", "open", "openat(", "the broker's ledger file, in the attempt's protected directory below the coordination root: no run state's folder"),
    ("brokkr-hands/src/broker/ledger/retention.rs", "staged", "openat(", "a retained response's stage, beside its ledger below the coordination root: no run state's folder"),
    ("brokkr-hands/src/hands/git.rs", "empty_git_home_in", "DirBuilder", "owner-only 0500 empty `/tmp/brokkr-git-home-<uid>` dir for isolated engine Git `HOME`/`XDG_CONFIG_HOME`: no run state's folder"),
    ("brokkr-hands/src/hands/git.rs", "has_local_git", "read_dir(", "operated repository's `<repo>/.git` dir, peeked for non-emptiness to bound Git upward discovery (#1570): no run state's folder"),
    ("brokkr-hands/src/hands/git.rs", "is_usable_empty_git_home", "read_dir(", "owner-only 0500 `/tmp/brokkr-git-home-<uid>` dir, verified empty before use as isolated engine Git `HOME`/`XDG_CONFIG_HOME`: no run state's folder"),
    ("brokkr-hands/src/hands/git/pins.rs", "open_git_entry", "OpenOptions", "the checkout's physical `.git` entry opened once with `O_NONBLOCK` and `O_NOFOLLOW` to classify and read it before any engine Git read: no run state's folder"),
    ("brokkr-hands/src/hands/namespace/identity.rs", "generate", "openat(", "a server box's identity file, made in the identity tree's held descriptor: a file, not a folder"),
    ("brokkr-hands/src/hands/namespace/sources.rs", "handle", "openat(", "a sealed mount source re-observed in its held parent: what a box mounts, which the masks keep from every run state's roots"),
    ("brokkr-hands/src/hands/namespace/sources/host.rs", "mount_table", "File::open(", "/proc/self/mountinfo: no run state's folder"),
    ("brokkr-hands/src/hands/namespace/sources/host.rs", "readable", "fs::open(", "a regular file reopened through its own path handle: not a folder"),
    ("brokkr-hands/src/hands/namespace/sources/host.rs", "root", "fs::open(", "the host's `/`, every observation's start: no run state's folder"),
    ("brokkr-hands/src/hands/namespace/workspace/git_binds.rs", "sorted_child_dirs", "read_dir(", "lists `worktrees/` and `modules/` inside the sealed Git common directory to bind direction-bearing metadata read-only: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "copy_dir_fd_checked", "create_dir_all(", "a subdirectory of a private Git store staged under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "copy_file_at_nofollow", "openat(", "a source file opened with `O_NOFOLLOW | O_NONBLOCK` beneath an `O_NOFOLLOW`-verified Git directory fd during private store staging: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "ensure_dir_at", "mkdirat(", "a subdirectory (`objects`, `objects/info`) created inside the `O_NOFOLLOW`-verified private Git store fd during reclaim: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "open_dir_step_nofollow", "openat(", "a source directory component walked with `O_NOFOLLOW | O_DIRECTORY` beneath a host Git directory fd during private store staging: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "open_dir_widen", "openat(", "a subdirectory opened with `O_NOFOLLOW | O_DIRECTORY` inside the verified private Git store fd during reclaim or cleanup: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "read_dir_names", "Dir::read_from(", "a verified private Git store directory fd listed during staging, reclaim or cleanup: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "read_dir_names", "openat(", "a verified private Git store directory fd duplicated via `.` to list entries during staging, reclaim or cleanup: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "read_rel_bytes_nofollow", "openat(", "a parent directory component walked with `O_NOFOLLOW` below a verified private Git store fd to read a ref, `HEAD` or index: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "read_rel_bytes_nofollow", "openat(", "a ref, `HEAD` or index file opened with `O_NOFOLLOW | O_NONBLOCK` below a verified private Git store fd: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "verify_private_objects_dir", "openat(", "the `objects` directory verified with `O_NOFOLLOW | O_DIRECTORY` below a verified private Git store fd for gate tree reads: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "write_file_at", "openat(", "a re-authored file (`HEAD`, `config`, `objects/info/alternates`) written with `O_NOFOLLOW` inside the verified private Git store fd during reclaim: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/fs_ops.rs", "write_regular_bytes", "create_dir_all(", "parent directory of a private Git store copy or temporary host index: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/scope.rs", "is_canonical_readable_dir", "read_dir(", "Git's worktree gitdir or common_dir verified readable before staging: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "copy_worktree_admin", "read_dir(", "the linked worktree's Git admin directory copied into a private Git store: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "other_checkout_on", "read_dir(", "Git's `<common_dir>/worktrees/` listed to refuse a second checkout of the same branch: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "stage_files", "create_dir_all(", "a private Git store's `objects/info` directory under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "stage_files", "create_dir_all(", "a private Git store's `logs` directory under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "stage_files", "create_dir_all(", "a private Git store's `refs/heads` directory under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "stage_files", "create_dir_all(", "a private Git store's `refs/tags` directory under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "stage_isolated_worktree", "create_dir_all(", "an isolated private Git store's `hooks` directory under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "stage_isolated_worktree", "create_dir_all(", "an isolated private Git store's `worktrees/<name>` directory under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/private_common/store.rs", "stage_isolated_worktree", "create_dir_all(", "an isolated private Git store's `worktrees/<name>/hooks` mountpoint under TMPDIR: no run state's folder"),
    ("brokkr-hands/src/hands/sealed/opened.rs", "below", "openat(", "Git's config, a pinned folder or the artifact root, beneath a sealed source's handle, no link followed: no seat scratch root"),
    ("brokkr-hands/src/hands/sealed/opened.rs", "handle", "OpenOptions", "a sealed source's path handle for the box to mount: the worktree and authored binds, which the masks and R1's scan keep from every run state's roots"),
    ("brokkr-hands/src/hands/session.rs", "create_in", "create_dir_all(", "the engine's TMPDIR for a server box's identity tree (B6, deferred): no run state's folder"),
    ("brokkr-hands/src/hands/session.rs", "create_in", "fs::open(", "the engine's TMPDIR for a server box's identity tree (B6, deferred): no run state's folder"),
    ("brokkr-hands/src/hands/session.rs", "create_lock", "openat(", HELD),
    ("brokkr-hands/src/hands/session.rs", "probe_at", "openat(", HELD),
    ("brokkr-hands/src/hands/session/admitted.rs", "listable", "fs::open(", "the admitted root's own descriptor reopened through /proc/self/fd, never a name"),
    ("brokkr-hands/src/hands/session/admitted.rs", "names", "Dir::read_from(", ADMITTED),
    ("brokkr-hands/src/hands/session/admitted.rs", "looked", "openat(", HELD),
    ("brokkr-hands/src/hands/session/held.rs", "opened", "openat(", HELD),
    ("brokkr-hands/src/hands/session/opener.rs", "descended", "openat(", OPENER),
    ("brokkr-hands/src/hands/session/opener.rs", "legacy_trees", "fs::open(", OPENER),
    ("brokkr-hands/src/hands/session/opener.rs", "opened", "fs::open(", OPENER),
    ("brokkr-hands/src/hands/session/opener.rs", "opened", "openat(", OPENER),
    ("brokkr-hands/src/hands/session/opener.rs", "opened_at", "fs::open(", OPENER),
    ("brokkr-hands/src/hands/session/opener.rs", "unlinked_from_root", "fs::open(", OPENER),
    ("brokkr-hands/src/hands/session/walk.rs", "made_fresh", "mkdirat(", HELD),
    ("brokkr-hands/src/hands/session/walk.rs", "made_set", "mkdirat(", HELD),
    ("brokkr-hands/src/hands/session/walk.rs", "opened", "openat(", HELD),
    ("brokkr-hands/src/hands/session/walk.rs", "unchanged", "openat(", HELD),
    (
        "brokkr-hands/src/hands/container.rs",
        "prepare_call",
        "create_dir_all(",
        "container-mode call session root outside bwrap run-state folders (#1570)",
    ),
    (
        "brokkr-hands/src/hands/container.rs",
        "prepare_call",
        "create_dir_all(",
        "container-mode per-call private HOME directory (#1570)",
    ),
    (
        "brokkr-hands/src/hands/container.rs",
        "prepare_call",
        "create_dir_all(",
        "container-mode per-call private TMP directory (#1570)",
    ),
    (
        "brokkr-hands/src/hands/snapshot.rs",
        "open_no_follow",
        "OpenOptions",
        "workspace tree SHA-256 read-only snapshot opens workspace and .git integrity files with O_NONBLOCK | O_NOFOLLOW, never run-state folders (#1570)",
    ),
    (
        "brokkr-hands/src/hands/snapshot.rs",
        "sorted_dir_names",
        "read_dir(",
        "workspace tree SHA-256 read-only snapshot walks workspace and .git integrity directories, skipping caller-configured scratch exclusions, never run-state folders (#1570)",
    ),
    ("brokkr-hands/src/hands/evidence.rs", "published", "read_dir(", "the artifact root's `sha256` digests, listed: no hands or scratch"),
    ("brokkr-hands/src/hands/evidence/observed.rs", "btrfs_members", "read_dir(", "/sys/fs/btrfs listed to find a mount's btrfs member block devices: no run state's folder"),
    ("brokkr-hands/src/hands/evidence/observed.rs", "loop_backings_in", "read_dir(", "/sys/block listed to scan bound loop devices' backing files: no run state's folder"),
    ("brokkr-hands/src/hands/evidence/observed.rs", "read_sysfs_links", "read_dir(", "a btrfs filesystem's sysfs `devices/` or a block device's sysfs `slaves/` listed to trace loop backing: no run state's folder"),
    ("brokkr-hands/src/hands/sealed/masked.rs", "directories", "read_dir(", "a writable view's directories, listed by path to find another run state's seat scratch root (R1's walk), never entered as one: nothing is opened, made or removed below it"),
    ("brokkr-hands/src/hands/sealed/opened.rs", "below", "openat2(", "Git's config, a pinned folder or the artifact root, beneath a sealed source's handle, no link followed: no seat scratch root"),
    ("brokkr-hands/src/hands/session.rs", "candidates", "Dir::read_from(", ADMITTED),
    ("brokkr-hands/src/hands/session.rs", "list_in", "count_tree_in(", ADMITTED),
    ("brokkr-hands/src/hands/session/admitted.rs", "count_at", "count_tree_in(", ADMITTED),
    ("brokkr-hands/src/hands/session/admitted.rs", "remove_seat_tree", "remove_tree_in(", ADMITTED),
    ("brokkr-hands/src/protected.rs", "step_with", "mkdirat(", WALK),
    ("brokkr-hands/src/protected.rs", "step_with", "openat(", WALK),
    ("brokkr-hands/src/protected.rs", "walk", "openat(", WALK),
    ("brokkr-hands/src/tree.rs", "count_tree", "count_tree(", DEFINED),
    ("brokkr-hands/src/tree.rs", "count_tree_in", "count_tree_in(", DEFINED),
    ("brokkr-hands/src/tree.rs", "descend_directory", "openat(", BELOW),
    ("brokkr-hands/src/tree.rs", "entry_names", "Dir::read_from(", BELOW),
    ("brokkr-hands/src/tree.rs", "held_child", "openat(", BELOW),
    ("brokkr-hands/src/tree.rs", "held_child", "openat(", BELOW),
    ("brokkr-hands/src/tree.rs", "held_child", "openat(", BELOW),
    ("brokkr-hands/src/tree.rs", "open_final", "openat(", "a tree's root in its held parent, following no link"),
    ("brokkr-hands/src/tree.rs", "open_parent", "openat(", "the path forms' parent, opened by path, following a link there: no production code removes or counts a run state's tree by them (#1091 ar14, L1), only tests and the sweep's test seams"),
    ("brokkr-hands/src/tree.rs", "remove_held", "openat(", "a session's own tree in its held parent, following no link"),
    ("brokkr-hands/src/tree.rs", "remove_tree", "remove_tree(", DEFINED),
    ("brokkr-hands/src/tree.rs", "remove_tree_in", "remove_tree_in(", DEFINED),
    ("brokkr-hands/src/tree.rs", "set_dir_mode", "openat(", "a directory in its held parent, opened O_PATH following no link to set its mode"),
];

/// The engine's, places' and the sweep's sources.
const RUNTIME: &[(&str, &str, &str, &str)] = &[
    (
        "brokkr-runtime/src/lock_file.rs",
        "open_as",
        "openat(",
        "an admission, dispatch or run lock file: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "private",
        "openat(",
        "an attempt's evidence below the coordination root: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "provisioned",
        "openat(",
        "an attempt's evidence below the coordination root: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "read",
        "openat(",
        "an evidence file in its held directory: not a folder",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "retained",
        "openat(",
        "the artifact root `<state>/artifacts` and its digests, read: no hands or scratch",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "retained",
        "openat(",
        "the artifact root `<state>/artifacts` and its digests, read: no hands or scratch",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "rooted",
        "mkdirat(",
        "the artifact root's `sha256`, in its held descriptor: no hands or scratch",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "rooted",
        "openat(",
        "the artifact root `<state>/artifacts` and its digests: no hands or scratch",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "rooted",
        "openat(",
        "the artifact root `<state>/artifacts` and its digests: no hands or scratch",
    ),
    (
        "brokkr-runtime/src/engine/artifacts.rs",
        "written",
        "openat(",
        "a published artifact file in its held directory: not a folder",
    ),
    (
        "brokkr-runtime/src/engine/boxed.rs",
        "kept_store",
        "create_dir_all(",
        ANCHOR,
    ),
    (
        "brokkr-runtime/src/engine/boxed.rs",
        "make_root",
        "DirBuilder",
        ANCHOR,
    ),
    (
        "brokkr-runtime/src/engine/boxed.rs",
        "make_store",
        "OpenOptions",
        "the secrets store file: not a folder",
    ),
    (
        "brokkr-runtime/src/engine/boxed.rs",
        "pin_kept_store",
        "create_dir_all(",
        ANCHOR,
    ),
    (
        "brokkr-runtime/src/engine/broker.rs",
        "sealed",
        "openat(",
        "a plan file below the coordination root: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker.rs",
        "written",
        "mkdirat(",
        "an attempt's control directory below the coordination root: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker.rs",
        "written",
        "openat(",
        "an attempt's control directory below the coordination root: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/evidence/destination.rs",
        "child",
        "openat(",
        "an archive destination (decision 0105): no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/evidence/destination.rs",
        "create",
        "openat(",
        "an archive file: not a folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/evidence/destination.rs",
        "descendants",
        "mkdirat(",
        "an archive destination (decision 0105): no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/evidence/destination.rs",
        "directory",
        "openat(",
        "an archive destination (decision 0105): no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/evidence/destination.rs",
        "sha256_dir",
        "mkdirat(",
        "an archive destination's digests (decision 0105): no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/exclusion.rs",
        "shown_once",
        "File::open(",
        "/proc/self/mountinfo: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/historical.rs",
        "regular",
        "openat(",
        "a historical broker file: not a folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/inventory.rs",
        "entered",
        "openat(",
        "an attempt's inventory below the coordination root: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/root/mod.rs",
        "regular_at",
        "openat(",
        "a regular file below the coordination root: not a folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/root/mod.rs",
        "step_existing",
        "openat(",
        "the coordination root's walk from HOME: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/root/mod.rs",
        "walked",
        "openat(",
        "the coordination root's walk from `/`: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/root/seal.rs",
        "staged_as",
        "openat(",
        "a staged seal file below the coordination root: not a folder",
    ),
    (
        "brokkr-runtime/src/engine/broker/sources.rs",
        "observed",
        "File::open(",
        "/proc/self/mountinfo: no run state's folder",
    ),
    (
        "brokkr-runtime/src/engine/gate_read/patch_file.rs",
        "ensure_child_dir",
        "mkdirat(",
        "the run state's `<state>` or `<state>/gate-reads` delta patch folder created in its held parent: holds no hands or scratch",
    ),
    (
        "brokkr-runtime/src/engine/gate_read/patch_file.rs",
        "open_dir",
        "openat(",
        "each directory leading to the delta patch opened without following symlinks: holds no hands or scratch",
    ),
    (
        "brokkr-runtime/src/engine/gate_read/patch_file.rs",
        "verify_existing_patch",
        "openat(",
        "an existing delta patch file opened without following symlinks or blocking on a FIFO: a file",
    ),
    (
        "brokkr-runtime/src/engine/gate_read/patch_file.rs",
        "publish",
        "openat(",
        "a staging file for the delta patch opened exclusively in its held parent: a file",
    ),
    (
        "brokkr-runtime/src/engine/heads/tree.rs",
        "read_private",
        "OpenOptions",
        "temporary copy of the private Git worktree index under TMPDIR for gate tree reads: no run state's folder",
    ),
    ("brokkr-runtime/src/engine/broker/admission.rs", "evidence", "read_dir(", "the artifact root `<state>/artifacts`, listed for whether it holds evidence: no hands or scratch"),
    ("brokkr-runtime/src/engine/broker/evidence.rs", "digests", "read_dir(", "an attempt's evidence below the coordination root, listed: no run state's folder"),
    ("brokkr-runtime/src/engine/broker/evidence.rs", "removed_tree", "read_dir(", "an archived evidence tree below the coordination root, listed: no run state's folder"),
    ("brokkr-runtime/src/engine/broker/evidence.rs", "validated", "read_dir(", "an attempt's evidence below the coordination root, listed: no run state's folder"),
    ("brokkr-runtime/src/engine/broker/evidence/destination.rs", "empty", "Dir::read_from(", "an archive destination (decision 0105), listed: no run state's folder"),
    ("brokkr-runtime/src/engine/broker/fold.rs", "expected", "Dir::read_from(", "an attempt's directory below the coordination root, listed: no run state's folder"),
    ("brokkr-runtime/src/engine/broker/historical.rs", "verified_with", "read_dir(", "a historical attempt's digests below the coordination root, listed: no run state's folder"),
    ("brokkr-runtime/src/engine/broker/inventory.rs", "listed", "Dir::read_from(", "the protected inventory below the coordination root, listed: no run state's folder"),
    ("brokkr-runtime/src/places.rs", "library", "read_dir(", "a library's `recipes`, listed to choose its layout: no run state's folder"),
    ("brokkr-runtime/src/sweep.rs", "dispatched_keyed_roots_in", "read_dir(", "a dispatched-runs container (`<journal>/runs` or `<state>/brokkr/runs`), listed to derive keyed session roots: no run state's folder"),
];

/// The CLI's hands, sweep and doctor sources.
const CLI: &[(&str, &str, &str, &str)] = &[
    (
        "brokkr-cli/src/hands/container.rs",
        "session_dir",
        "create_dir_all(",
        "container-mode explicit scratch root (e.g. .brokkr/work/sessions), never a run-state folder (#1570)",
    ),
    (
        "brokkr-cli/src/hands.rs",
    "placed",
    "create_dir_all(",
    ANCHOR,
)];

/// #1091 ar13, O2: every production call of an open or a make in the
/// trees that reach a run state's folders is the opener's, or listed with
/// the reason it stands, exactly: a new call fails until it is listed, and
/// a listed call that is gone fails until its line is. Only the opener
/// opens a run state's anchor or a component above it: a reason is
/// [`OPENER`] exactly where its file is the opener's.
/// Removal control: one `create_dir_all` of the run state's scratch in
/// the engine's seat tree (`unboxed`), and this fails naming
/// `brokkr-runtime/src/engine/seat_tree.rs` and `unboxed`; one `read_dir`
/// of `<state>/scratch` in the engine's `run_state` (#1091 ar14, M2), and
/// this fails naming that file and `run_state`.
#[test]
fn no_production_code_but_the_opener_opens_a_run_states_folder() {
    let inventory = [PROTOCOL, RUNTIME, CLI, ADDED].concat();
    let mut listed: Vec<(String, String, &str)> = (inventory.iter())
        .map(|(file, function, primitive, _)| (file.to_string(), function.to_string(), *primitive))
        .collect();
    listed.sort();
    let found = calls();
    let unlisted: Vec<_> = found.iter().filter(|call| !listed.contains(call)).collect();
    let gone: Vec<_> = listed.iter().filter(|call| !found.contains(call)).collect();
    assert_eq!(
        found, listed,
        "unlisted: {unlisted:#?}\nlisted but gone: {gone:#?}"
    );
    let opener = |(file, _, _, why): &&(&str, &str, &str, &str)| {
        file.ends_with("session/opener.rs") == (*why == OPENER)
    };
    assert!(inventory.iter().all(|call| opener(&call)));
}
