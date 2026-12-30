//! The engine's seat-tree record (decision 0104 rulings 6 and 7, slice
//! 5b): the row lands before the tree, a refused record makes no tree and
//! carries its words, a panel and a sequence share one attempt's row, and
//! a boxed or hands-less site records none.

use std::path::PathBuf;

use brokkr_core::realms::Boundary;
use brokkr_hands::hands::HandsSpec;
use serde_json::json;

use super::*;
use crate::engine::capability_tests::provision_tests::survey_tests::installed;
use crate::engine::tests::{engine, member, panel_input, set_site_hands, single_body};
use crate::engine::Selection;

const EFFECT: &str = "effect-a";
const ATTEMPT: &str = "11111111-1111-4111-8111-111111111111";

/// The append's ids: one effect, one engine-minted attempt.
fn ids() -> AttemptIds<'static> {
    AttemptIds {
        effect: EFFECT,
        attempt: ATTEMPT,
    }
}

/// An unboxed exec dispatch: four tokens, the third `exec`.
fn exec() -> Vec<String> {
    ["/usr/local/bin/brokkr", "driver", "exec", "--", "true"]
        .map(String::from)
        .to_vec()
}

/// The root the engine joins an attempt id to: the seat scratch root of
/// its run state's root under the test's own HOME (#1091 ar14, W2).
fn root(engine: &Engine) -> PathBuf {
    engine.keyed().unwrap().path().join(SEAT_SCRATCH)
}

/// [`root`], made as the walk makes it: the run state's root by the
/// protected walk, the scratch root in it at 0700.
fn made_root(engine: &Engine) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    engine.keyed().unwrap().anchor().unwrap();
    let root = root(engine);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    root
}

/// The attempt's one row, as the engine's own journal reads it.
fn one_row(engine: &Engine) {
    let rows = engine.store.seat_trees(&engine.run_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].attempt_id, ATTEMPT);
}

/// The refusal is an unmade tree at `path`, with the sentence the spawn
/// carries around its cause.
fn assert_unmade(refused: &Unready, path: &std::path::Path) {
    assert!(matches!(
        refused,
        Unready::Unmade { attempt, path: named, .. }
            if attempt == ATTEMPT && named.as_path() == path
    ));
    let words = refused.to_string();
    assert!(
        words.starts_with(&format!(
            "the seat tree for attempt '{ATTEMPT}' could not be made at '{}': ",
            path.display()
        )),
        "{words}"
    );
}

#[test]
fn unboxed_scratch_without_engine_home_has_no_root_to_record() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    HOME.set(None);
    let refused = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap_err();
    assert!(
        matches!(&refused, Unready::Homeless { attempt } if attempt == ATTEMPT),
        "{refused:?}",
    );
    assert_eq!(
        refused.to_string(),
        format!("the seat tree for attempt '{ATTEMPT}' is not placed: the engine has no HOME"),
    );
    assert_eq!(engine.store.seat_trees(&engine.run_id).unwrap().len(), 0);
}

/// A repository Git gives no answer of names no committer, and a seat is not
/// run as nobody: its tree is refused with that cause, after one wait.
/// Mutation: the unanswered identity taken for an empty one.
#[test]
fn an_unanswered_identity_refuses_the_seat_tree() {
    crate::engine::tests::own_engine!();
    use brokkr_hands::hands::corpus::{stall_included_config, stalled};
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let workdir = engine.workdir();
    crate::engine::tests::git_commit(&workdir, "base");
    stall_included_config(&workdir);
    let (refused, waited) = stalled(|| unboxed(&mut engine, ids(), &HandsSpec::default()));
    let told = format!(
        "the seat tree for attempt '{ATTEMPT}' has no Git identity: git gave no answer at '{}': \
         git question reached its deadline",
        workdir.canonicalize().unwrap().display()
    );
    assert_eq!((refused.unwrap_err().to_string(), waited), (told, 1));
}

#[test]
fn the_row_lands_before_the_tree() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let root = made_root(&engine);
    // A file where the tree would go: the row's append has already
    // happened by the time `create_dir_all` fails.
    std::fs::write(root.join(ATTEMPT), "").unwrap();

    let refused = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap_err();
    let rows = engine.store.seat_trees(&engine.run_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].effect_id.as_str(), rows[0].attempt_id.as_str()),
        (EFFECT, ATTEMPT)
    );
    assert_eq!(rows[0].root, root);
    assert!(root.join(ATTEMPT).is_file());
    assert!(!root.join(ATTEMPT).join("home").exists());
    assert_unmade(&refused, &root.join(ATTEMPT).join("home"));

    // The tree's second directory failing leaves the same row and no tree.
    std::fs::remove_file(root.join(ATTEMPT)).unwrap();
    std::fs::create_dir(root.join(ATTEMPT)).unwrap();
    std::fs::write(root.join(ATTEMPT).join("tmp"), "").unwrap();
    let refused = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap_err();
    assert_unmade(&refused, &root.join(ATTEMPT).join("tmp"));
    assert_eq!(engine.store.seat_trees(&engine.run_id).unwrap().len(), 1);
}

#[test]
fn a_panel_of_two_unboxed_members_writes_one_row() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.boundary = Boundary::Open;
    engine.site_composer.network_prefix = Some(false);
    for label in ["review:left", "review:right"] {
        set_site_hands(&mut engine.bundle, label, HandsSpec::default());
    }
    let members = [member("left", exec()), member("right", exec())];
    let input = panel_input(&["left", "right"]);
    let runs = engine.member_runs(
        ids(),
        "review",
        &members,
        &input["members"],
        &input,
        &input["context"],
        &Selection::new(),
        "",
        false,
    );
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|run| run.spawn.refusal.is_none()));
    one_row(&engine);
}

#[test]
fn a_sequence_of_two_unboxed_steps_writes_one_row() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.boundary = Boundary::Open;
    engine.site_composer.network_prefix = Some(false);
    for label in ["review:a", "review:b"] {
        set_site_hands(&mut engine.bundle, label, HandsSpec::default());
    }
    let selection = Selection::new();
    for label in ["review:a", "review:b"] {
        let site: crate::engine::Site = None;
        let composition = crate::engine::sequence::StepComposition {
            label,
            effect_id: EFFECT,
            attempt_id: ATTEMPT,
            gate: false,
            command: &exec(),
            site: &site,
            selection: &selection,
        };
        let (spawn, _) = engine.compose_step(
            composition,
            json!({"role_path": "role.md", "result_path": "result.json"}),
        );
        assert_eq!(spawn.refusal, None, "{label}");
    }
    one_row(&engine);
}

#[test]
fn a_refused_record_makes_no_tree_and_names_the_record() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.boundary = Boundary::Open;
    engine.site_composer.network_prefix = Some(false);
    let root = root(&engine);
    engine
        .store
        .record_seat_tree(&engine.run_id, "another-effect", ATTEMPT, &root)
        .unwrap();
    let unready = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap_err();
    assert!(matches!(unready, Unready::Unrecorded { .. }));

    let spawn = engine.compose_at(
        None,
        ids(),
        false,
        exec(),
        Some(&HandsSpec::default()),
        None,
        "r.json",
    );
    let refused = spawn.refusal.expect("the spawn is refused");
    let expected = format!(
        "the seat tree record for attempt '{ATTEMPT}' was not written: run '{}' already records \
         a seat tree for attempt '{ATTEMPT}' with another effect or root; this one was not \
         written",
        engine.run_id
    );
    assert_eq!(refused, expected);
    assert!(!root.join(ATTEMPT).exists());
    assert_eq!(engine.store.seat_trees(&engine.run_id).unwrap().len(), 1);
}

#[test]
fn a_boxed_dispatch_and_a_site_with_no_hands_write_no_row() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let _boxed = engine.compose_at(
        None,
        ids(),
        false,
        exec(),
        Some(&HandsSpec::default()),
        None,
        "r.json",
    );
    let _unhanded = engine.compose_at(None, ids(), false, exec(), None, None, "r.json");
    assert_eq!(engine.store.seat_trees(&engine.run_id).unwrap(), vec![]);
    assert!(!root(&engine).join(ATTEMPT).exists());
}

#[test]
fn an_unknown_queue_version_makes_the_tree_with_no_row() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let journal = engine.store.path().to_path_buf();
    let peer = rusqlite::Connection::open(&journal).unwrap();
    peer.execute(
        "UPDATE meta SET value = '10' WHERE key = 'queue_schema'",
        [],
    )
    .unwrap();
    drop(peer);
    unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap();
    let root = root(&engine);
    assert!(root.join(ATTEMPT).join("home").is_dir());
    assert!(root.join(ATTEMPT).join("tmp").is_dir());
    let peer = rusqlite::Connection::open(&journal).unwrap();
    let count: i64 = peer
        .query_row("SELECT COUNT(*) FROM seat_trees", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

/// The part marker of the umask role (#1091): its presence plays the part.
const UMASK_ROLE: &str = "BROKKR_SEAT_TREE_UMASK_ROLE";

/// The mode bits of `path`.
fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// The part this binary plays when a umask test re-executes it: alone in
/// its process, so the umask it sets races no parallel test. The umask is
/// the role marker's value, in octal, set once the fixture and the run's
/// state stand and before the attempt's tree, none of whose directories
/// exists yet. Under
/// it the scratch root the tree makes, the attempt's directory and its
/// `home/` and `tmp/` are 0700, and a `mktemp` in the seat's shell lands in
/// its `tmp/` (on macOS, one given a template there). Run on its own, it
/// plays none.
#[test]
#[ignore = "played only when a test re-executes this binary"]
fn umask_role() {
    let Some(umask) = std::env::var_os(UMASK_ROLE) else {
        return;
    };
    let umask = rustix::fs::RawMode::from_str_radix(umask.to_str().unwrap(), 8).unwrap();
    let (dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let scratch = root(&engine);
    assert!(!scratch.exists(), "the attempt's parents are absent");
    rustix::process::umask(rustix::fs::Mode::from_bits_truncate(umask));
    // The run state's root, the walk's anchor, absent yet, is made by the
    // protected walk at 0700, whatever the umask (#1091 ar4; ar14, W2).
    let fresh = Keyed::of(
        &dir.path().canonicalize().unwrap().join("home"),
        &dir.path().join("x"),
    );
    let anchor = anchored(ATTEMPT, &fresh).unwrap();
    assert_eq!(
        (anchor.narrowed(), mode(&fresh.path())),
        (None, 0o700),
        "{umask:o}"
    );
    let unboxed = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap();
    let tree = scratch.join(ATTEMPT);
    let made = [&scratch, &tree, &tree.join("home"), &tree.join("tmp")];
    let modes = made.map(|path| mode(path));
    assert_eq!(modes, [0o700; 4], "owner-only under umask {umask:o}");
    // macOS's `mktemp` takes its directory from the system, not from
    // `TMPDIR`, unless a template names it (decision 0043, #1504).
    let mktemp = if cfg!(target_os = "macos") {
        "mktemp \"$TMPDIR/tmp.XXXXXX\""
    } else {
        "mktemp"
    };
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", mktemp])
        .env_clear()
        .envs(&unboxed.env)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let made = PathBuf::from(String::from_utf8(out.stdout).unwrap().trim_end());
    assert_eq!(made.parent(), Some(tree.join("tmp").as_path()));
}

/// [`umask_role`] played under `umask`, only in the child this execs;
/// libtest's `--exact` with no match exits 0 with nothing run, so
/// "1 passed" is the proof the role ran.
fn played_under(umask: &str) {
    let exact = "engine::seat_tree::tests::umask_role";
    let seen = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", exact, "--ignored"])
        .env(UMASK_ROLE, umask)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&seen.stdout);
    assert!(seen.status.success(), "{out}");
    assert!(out.contains("1 passed"), "the role ran: {out}");
}

/// #1091: the unboxed seat's private HOME and TMPDIR are 0700 under any
/// umask, as the box's are: Ubuntu's 002, which would leave them
/// group-writable,
#[test]
fn the_unboxed_trees_home_and_tmp_are_owner_only_under_umask_002() {
    played_under("002");
}

/// and one that masks the owner's own bits, which would leave a parent
/// the tree makes unsearchable and a leaf 0600 (#1091 review, F2).
#[test]
fn the_unboxed_trees_home_and_tmp_are_owner_only_under_umask_177() {
    played_under("177");
}

/// and ones that mask the owner's own read, or every bit, which leave each
/// directory mkdir(2) makes 0300 or 0000: the walk sets its mode without
/// a read bit before it opens one to descend (#1091 ar2 review, F3). On
/// Linux, whose `O_PATH` open needs no bit: elsewhere the walk sets no mode
/// by name (#1091 ar7, B4) and refuses, typed, as the session's lock role
/// pins.
#[cfg(target_os = "linux")]
#[test]
fn the_unboxed_trees_home_and_tmp_are_owner_only_under_umask_400_and_777() {
    played_under("400");
    played_under("777");
}

/// and none at all, under which `create_dir_all` would leave an absent run
/// state 0777 for another user to rename its entries (#1091 ar4, A1).
#[test]
fn the_unboxed_trees_anchor_and_directories_are_owner_only_under_umask_000() {
    played_under("000");
}

/// #1091 ar4, A1; ar14, W2: the run state's root, the walk's anchor,
/// checked on the production path. Standing at 0777 under the protected
/// per-user root, it is refused, typed as the protected walk's refusal
/// there, and nothing is made below it or repaired; at 0700 the tree is
/// made below it. Removal control: judge the root by the shared rule
/// (`private` false for the key), and the tree is made in a root another
/// user may write.
#[test]
fn a_run_states_root_others_may_write_refuses_the_unboxed_scratch() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let state = engine.keyed().unwrap().path();
    engine.keyed().unwrap().anchor().unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o777)).unwrap();
    let refused = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap_err();
    let exposed = Unprotected::Exposed {
        at: state.clone(),
        owner: brokkr_hands::hands::ids().0,
        mode: 0o777,
    };
    assert!(
        matches!(&refused, Unready::Unprotected { attempt, cause }
            if attempt == ATTEMPT && *cause == exposed),
        "{refused}"
    );
    assert_eq!(
        (mode(&state), root(&engine).exists()),
        (0o777, false),
        "nothing made, nothing repaired"
    );
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap();
    assert_eq!(mode(&root(&engine).join(ATTEMPT).join("tmp")), 0o700);
}

/// #1091 review, F1: a link planted at a private directory's place is
/// refused before any mode is set, so its target keeps its own: the
/// production maker opens the leaf without following it.
#[test]
fn a_link_at_a_private_directory_refuses_and_leaves_its_target_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("operators");
    std::fs::create_dir(&target).unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = dir.path().join("tmp");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let below = std::path::Path::new("tmp");
    let anchor = Anchor::open(dir.path()).unwrap();
    let refused = private_with(kept, ATTEMPT, &anchor, below).unwrap_err();
    assert_unmade(&refused, &path);
    let Unready::Unmade { cause, .. } = &refused else {
        unreachable!("assert_unmade matched Unmade")
    };
    // Linux answers a link opened `O_DIRECTORY | O_NOFOLLOW` with
    // `ENOTDIR`; `O_NOFOLLOW`'s own answer is `ELOOP`.
    let refusals = [rustix::io::Errno::NOTDIR, rustix::io::Errno::LOOP];
    let refusals = refusals.map(|errno| Some(errno.raw_os_error()));
    assert!(refusals.contains(&cause.raw_os_error()), "{cause}");
    assert_eq!(mode(&target), 0o755, "the link's target is untouched");
}

/// #1091: a private directory left wider than 0700 refuses the attempt
/// with its own words and is not repaired (0001).
#[test]
fn a_private_directory_left_group_writable_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tmp");
    let wide = |anchor: &Anchor, below: &std::path::Path| {
        use std::os::unix::fs::PermissionsExt;
        let path = anchor.path().join(below);
        std::fs::create_dir(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o775))?;
        std::fs::File::open(&path).map(std::os::fd::OwnedFd::from)
    };
    let below = std::path::Path::new("tmp");
    let anchor = Anchor::open(dir.path()).unwrap();
    let refused = private_with(wide, ATTEMPT, &anchor, below).unwrap_err();
    assert!(matches!(
        &refused,
        Unready::Unnarrowed { attempt, path: named, mode: 0o775 }
            if attempt == ATTEMPT && *named == path
    ));
    assert_eq!(
        refused.to_string(),
        format!(
            "the seat tree for attempt '{ATTEMPT}' is not owner-only at '{}': its mode is 775, \
             not 700",
            path.display()
        )
    );
    assert_eq!(mode(&path), 0o775, "not repaired");
}

/// #1091 ar2 review, F5: the unboxed path repairs nothing it did not make.
/// A `home/` already standing at 0755 in the attempt's tree refuses the
/// attempt as `Unnarrowed` and keeps 0755. A 0700 tree, as an earlier
/// member of a panel or step of a sequence sharing the attempt made it,
/// is re-entered.
#[test]
fn a_wider_leaf_standing_in_the_attempts_tree_refuses_and_is_kept_as_it_stands() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap();
    unboxed(&mut engine, ids(), &HandsSpec::default()).expect("a 0700 tree is re-entered");
    let home = root(&engine).join(ATTEMPT).join("home");
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
    let refused = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap_err();
    assert!(matches!(
        &refused,
        Unready::Unnarrowed { attempt, path, mode: 0o755 } if attempt == ATTEMPT && *path == home
    ));
    assert_eq!(mode(&home), 0o755, "kept as it stands");
}

/// The unboxed attempt with `step` taken at [`CHECKED`], refused as
/// `Changed` at the attempt's `tmp`: the refusal, for its words.
fn changed_at_checked(engine: &mut Engine, step: Box<dyn FnOnce()>, tmp: &Path) -> Unready {
    CHECKED.set(Some(step));
    let refused = unboxed(engine, ids(), &HandsSpec::default()).unwrap_err();
    assert!(
        matches!(&refused, Unready::Changed { attempt, path, .. }
            if attempt == ATTEMPT && path == tmp),
        "{refused}"
    );
    refused
}

/// #1091 ar3, G1: the unboxed seat is handed only the directories the walk
/// made and checked. Its `tmp/` replaced after the check and before the
/// spawn (the window [`CHECKED`] steps into), by another 0700 directory
/// the engine's uid owns or by a link to one, refuses the attempt as
/// `Changed` at that path, and the replacement keeps its one file.
#[test]
fn a_tmp_replaced_after_the_check_refuses_the_unboxed_spawn() {
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let tmp = root(&engine).join(ATTEMPT).join("tmp");
    let other = engine.keyed().unwrap().path().join("other");
    for linked in [false, true] {
        let (at, elsewhere) = (tmp.clone(), other.clone());
        let step = move || {
            std::fs::rename(&at, at.with_extension(format!("old-{linked}"))).unwrap();
            let made = if linked { &elsewhere } else { &at };
            std::fs::create_dir(made).unwrap();
            std::fs::write(made.join("replacement"), "").unwrap();
            let owner_only = std::os::unix::fs::PermissionsExt::from_mode(0o700);
            std::fs::set_permissions(made, owner_only).unwrap();
            if linked {
                std::os::unix::fs::symlink(&elsewhere, &at).unwrap();
            }
        };
        let refused = changed_at_checked(&mut engine, Box::new(step), &tmp);
        let replaced = if linked { &other } else { &tmp };
        let names = std::fs::read_dir(replaced).unwrap().count();
        assert_eq!((names, mode(replaced)), (1, 0o700), "{linked}: untouched");
        if !linked {
            assert_eq!(
                refused.to_string(),
                format!(
                    "the seat tree for attempt '{ATTEMPT}' changed at '{}' after it was made \
                     and checked: hands private directory '{}' is not the directory made and \
                     checked there: something replaced it",
                    tmp.display(),
                    tmp.display()
                )
            );
            std::fs::remove_dir_all(&tmp).unwrap();
        }
    }
}

/// #1091 ar4, A2: the last look before the unboxed spawn enforces the
/// owner and the mode, not only the identity. The checked `tmp/` widened
/// in place to 0755 after the check (the same inode, at [`CHECKED`])
/// refuses the attempt as `Changed` at that path in the walk's words, and
/// is left as it was found.
#[test]
fn a_tmp_widened_in_place_after_the_check_refuses_the_unboxed_spawn() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    let tmp = root(&engine).join(ATTEMPT).join("tmp");
    let at = tmp.clone();
    let widen = move || {
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let refused = changed_at_checked(&mut engine, Box::new(widen), &tmp);
    assert_eq!(
        refused.to_string(),
        format!(
            "the seat tree for attempt '{ATTEMPT}' changed at '{}' after it was made and \
             checked: hands private directory '{}' is mode 755 at the last look before its use, \
             not 700",
            tmp.display(),
            tmp.display()
        )
    );
    assert_eq!(mode(&tmp), 0o755, "left as it was found");
}

/// A directory outside the run's state holding a real `<attempt>/home` and
/// `<attempt>/tmp` at 0755, and the link planted at `link` to `target`,
/// one of its directories: what a linked ancestor would redirect the
/// tree's make into.
fn outside_tree(link: &std::path::Path, target: &str) -> (tempfile::TempDir, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let outside = tempfile::tempdir().unwrap();
    let tree = outside.path().join("scratch").join(ATTEMPT);
    for name in ["home", "tmp"] {
        std::fs::create_dir_all(tree.join(name)).unwrap();
    }
    for path in [
        tree.parent().unwrap(),
        &tree,
        &tree.join("home"),
        &tree.join("tmp"),
    ] {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(outside.path().join(target), link).unwrap();
    (outside, tree)
}

/// The unboxed half of W2, driven through the engine's normal dispatch.
/// The old layout is redirected after discovery. The driver writes the
/// HOME and TMPDIR it used while those directories still stand.
#[test]
fn a_link_after_layout_discovery_moves_no_unboxed_dispatch_scratch() {
    let (dir, mut engine) = engine(single_body(vec!["driver".into()]));
    engine.site_composer.network_prefix = Some(false);
    engine.boundary = Boundary::Open;
    set_site_hands(&mut engine.bundle, "work", HandsSpec::default());
    let dir = dir.path().canonicalize().unwrap();
    let outer = dir.join("work");
    let nested = outer.join("nested");
    let state = nested.join(".brokkr/state");
    std::fs::create_dir_all(&state).unwrap();
    engine.repo = nested.clone();
    engine.state = crate::places::state_of(&nested).unwrap();
    assert_eq!(engine.state.as_ref(), Some(&state));

    let source = dir.join("record-environment.sh");
    let env_log = nested.join("env.log");
    std::fs::write(
        &source,
        r#"#!/bin/sh
test -d "$HOME" && test -d "$TMPDIR" || exit 2
printf '%s\n' "$HOME" "$TMPDIR" > env.log
exit 1
"#,
    )
    .unwrap();
    // Copied in by a child and renamed, never exec'd as written (ETXTBSY).
    let recorder = installed(&dir, "record-environment", &source);
    let work = engine.bundle.seats.get_mut("work").unwrap();
    work.body = single_body(vec![
        recorder.to_str().unwrap().into(),
        "driver".into(),
        "exec".into(),
    ]);
    work.limits.max_attempts = 1;

    let target = outer.join("zzz");
    std::fs::rename(nested.join(".brokkr"), &target).unwrap();
    std::os::unix::fs::symlink("../zzz", nested.join(".brokkr")).unwrap();
    let keyed = engine.keyed().unwrap();
    engine.drive().unwrap();

    let rows = engine.store.seat_trees(&engine.run_id).unwrap();
    let [row] = rows.as_slice() else {
        panic!("one dispatched scratch row, got {rows:?}")
    };
    assert_eq!(row.root, keyed.path().join(SEAT_SCRATCH));
    let attempt = row.root.join(&row.attempt_id);
    let saw: Vec<_> = std::fs::read_to_string(env_log)
        .unwrap()
        .lines()
        .map(PathBuf::from)
        .collect();
    assert_eq!(saw, [attempt.join("home"), attempt.join("tmp")]);

    let redirected = target.join("state");
    assert!(redirected.join("results").is_dir());
    for name in ["hands", SEAT_SCRATCH] {
        assert!(!redirected.join(name).exists());
    }
}

/// #1091 review, F1: a link at any component between the run's state and
/// the tree's leaf refuses the attempt before anything outside the run's
/// state changes: the scratch root linked out, then the attempt's own
/// directory.
#[test]
fn a_linked_ancestor_of_the_tree_refuses_and_leaves_the_outside_tree_alone() {
    let at_attempt = format!("scratch/{ATTEMPT}");
    for (linked, target) in [
        (SEAT_SCRATCH, "scratch"),
        (at_attempt.as_str(), at_attempt.as_str()),
    ] {
        let (_dir, mut engine) = engine(single_body(vec!["driver".into()]));
        engine.site_composer.network_prefix = Some(false);
        engine.keyed().unwrap().anchor().unwrap();
        let link = engine.keyed().unwrap().path().join(linked);
        let (_outside, tree) = outside_tree(&link, target);
        let refused = unboxed(&mut engine, ids(), &HandsSpec::default()).unwrap_err();
        assert_unmade(&refused, &root(&engine).join(ATTEMPT).join("home"));
        let Unready::Unmade { cause, .. } = &refused else {
            unreachable!("assert_unmade matched Unmade")
        };
        let refusals = [rustix::io::Errno::NOTDIR, rustix::io::Errno::LOOP];
        let refusals = refusals.map(|errno| Some(errno.raw_os_error()));
        assert!(
            refusals.contains(&cause.raw_os_error()),
            "{linked}: {cause}"
        );
        let outside = [
            tree.parent().unwrap(),
            &tree,
            &tree.join("home"),
            &tree.join("tmp"),
        ];
        assert_eq!(
            outside.map(mode),
            [0o755; 4],
            "{linked}: the outside tree is untouched"
        );
    }
}

/// #1091 ar8, P1 (0071 ruling 5): the copies brokkr-protocol keeps of
/// the run state's names, which it cannot reach here, held to their
/// sources: the seat scratch root every box masks is this engine's
/// `SEAT_SCRATCH`, and the run state a box's artifact root names is the
/// run-local directory the engine made it in. The run-state anchors the
/// box's walk refuses another state's scratch at, and placement roots a
/// run state by, are the layouts' own names (#1091 ar12, L1): a library's
/// `.forge` and an adopter's `.brokkr/state`.
#[test]
fn the_protocols_run_state_names_are_the_engines() {
    assert_eq!(brokkr_hands::hands::SEAT_SCRATCH, SEAT_SCRATCH);
    use crate::places::{FOLDER, LIBRARY_STATE, STATE};
    let anchors: [&[&str]; 2] = [&[LIBRARY_STATE], &[FOLDER, STATE]];
    assert_eq!(brokkr_hands::hands::RUN_STATE_ANCHORS, anchors);
    let (_dir, engine) = engine(single_body(vec!["driver".into()]));
    let artifacts = crate::engine::artifacts::artifact_root(&engine.run_local());
    let state = std::path::absolute(engine.run_local()).unwrap();
    assert_eq!(
        brokkr_hands::hands::run_state(&artifacts),
        Ok(state.as_path())
    );
}

#[test]
fn unboxed_propagates_max_cpus_and_concurrency_hints_and_fails_closed() {
    let (_dir, mut eng) = engine(single_body(vec!["driver".into()]));
    eng.site_composer.network_prefix = Some(false);
    let spec = HandsSpec {
        network: false,
        binds: Vec::new(),
        max_cpus: Some(1),
        egress: None,
    };
    let built = unboxed(&mut eng, ids(), &spec).unwrap();
    assert_eq!(
        built.env.get("BROKKR_MAX_CPUS").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        built.env.get("BROKKR_EFFECTIVE_CPUS").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        built.env.get("RUST_TEST_THREADS").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        built.env.get("CARGO_BUILD_JOBS").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        built
            .env
            .get("PYTEST_XDIST_AUTO_NUM_WORKERS")
            .map(String::as_str),
        Some("1")
    );

    // Invalid CPU budget refuses before recording any seat tree row.
    let (_dir2, mut engine2) = engine(single_body(vec!["driver".into()]));
    let refused = unboxed_with_os(&mut engine2, ids(), &HandsSpec::default(), |_| {
        Err(
            brokkr_hands::hands::cpu::CpuBudgetError::InvalidMaxCpusEnv {
                value: "0".to_string(),
            },
        )
    })
    .unwrap_err();
    assert!(
        matches!(
            &refused,
            Unready::CpuBudget { attempt, cause }
                if attempt == ATTEMPT
                    && matches!(
                        cause,
                        brokkr_hands::hands::cpu::CpuBudgetError::InvalidMaxCpusEnv { value }
                            if value == "0"
                    )
        ),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "the CPU budget for attempt '{ATTEMPT}' is invalid: \
             BROKKR_MAX_CPUS must be an integer >= 1, got '0'"
        )
    );
    assert_eq!(engine2.store.seat_trees(&engine2.run_id).unwrap().len(), 0);
}

fn model_seat_fixture(boundary: Boundary) -> (tempfile::TempDir, Engine, Vec<String>, HandsSpec) {
    let model_cmd = vec![
        "brokkr".to_string(),
        "driver".to_string(),
        "codex".to_string(),
    ];
    let capped = HandsSpec {
        network: true,
        binds: Vec::new(),
        max_cpus: Some(1),
        egress: None,
    };
    let (dir, mut eng) = engine(single_body(model_cmd.clone()));
    eng.boundary = boundary;
    eng.site_composer.network_prefix = Some(false);
    (dir, eng, model_cmd, capped)
}

#[test]
fn non_exec_model_seat_propagates_max_cpus_under_harness_and_open_boundaries() {
    use brokkr_protocol::process::{DriverProcess, SpawnEnv};

    let mut env = crate::env_guard::EnvGuard::lock();
    env.remove("BROKKR_MAX_CPUS");
    env.remove("RUST_TEST_THREADS");
    env.remove("CARGO_BUILD_JOBS");
    env.remove("PYTEST_XDIST_AUTO_NUM_WORKERS");

    for boundary in [Boundary::Harness, Boundary::Open] {
        let (_dir, mut eng, model_cmd, capped) = model_seat_fixture(boundary);

        // Uncapped model seat (max_cpus: None) keeps plain SpawnEnv::Inherit.
        let uncapped_spawn = eng.compose_at(
            None,
            ids(),
            false,
            model_cmd.clone(),
            Some(&HandsSpec::default()),
            None,
            "r.json",
        );
        assert_eq!(uncapped_spawn.refusal, None);
        assert_eq!(uncapped_spawn.env, SpawnEnv::Inherit);

        // Capped model seat (max_cpus: Some(1)) propagates BROKKR_MAX_CPUS and
        // concurrency hints via SpawnEnv::InheritWith without writing a seat-tree row.
        let spawn = eng.compose_at(
            None,
            ids(),
            false,
            model_cmd.clone(),
            Some(&capped),
            None,
            "r.json",
        );
        assert_eq!(spawn.refusal, None);
        let SpawnEnv::InheritWith(ref overlay) = spawn.env else {
            panic!(
                "expected SpawnEnv::InheritWith for {boundary:?}, got {:?}",
                spawn.env
            );
        };
        assert_eq!(
            overlay.get("BROKKR_MAX_CPUS").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            overlay.get("BROKKR_EFFECTIVE_CPUS").map(String::as_str),
            Some("1")
        );
        assert_eq!(eng.store.seat_trees(&eng.run_id).unwrap(), vec![]);

        // End-to-end spawn via DriverProcess: inherited env (CARGO_MANIFEST_DIR) stays
        // intact while the model driver receives BROKKR_MAX_CPUS=1 and bounded hints.
        // Write to a relative file in probe_dir (the child's workdir) so spaces,
        // apostrophes, or non-UTF-8 bytes in TMPDIR never distort the output path.
        let probe_dir = tempfile::tempdir().unwrap();
        let probe_cmd = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            r#"printf '%s|%s|%s|%s|%s|%s' "${CARGO_MANIFEST_DIR:+inherited}" "$BROKKR_MAX_CPUS" "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS" > env.txt"#
                .to_string(),
        ];
        let _report = DriverProcess::spawn(
            &probe_cmd,
            probe_dir.path(),
            None,
            &SpawnEnv::InheritWith(overlay.clone()),
        )
        .unwrap()
        .run_attempt("run", "eff", "att", "work", serde_json::json!({}), |_| {});
        let observed = std::fs::read_to_string(probe_dir.path().join("env.txt")).unwrap();
        assert_eq!(observed, "inherited|1|1|1|1|1");
    }
}

#[test]
fn made_with_fails_closed_for_capped_model_seat_without_falling_back_to_inherit() {
    let eperm = || {
        Err(brokkr_hands::hands::cpu::CpuBudgetError::ReadAffinity {
            source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, "EPERM"),
        })
    };
    let expected_refusal = format!(
        "the CPU budget for attempt '{ATTEMPT}' is invalid: \
         could not read current Linux CPU affinity mask: EPERM"
    );

    for boundary in [Boundary::Harness, Boundary::Open] {
        let (_dir, mut eng, model_cmd, capped) = model_seat_fixture(boundary);

        // Direct `made_with` check binds the exact `Made::Refused(Unready::CpuBudget)` variant.
        let refused_made = made_with(&mut eng, ids(), Some(&capped), &model_cmd, |_| eperm());
        assert!(matches!(
            &refused_made,
            Made::Refused(Unready::CpuBudget {
                attempt,
                cause: brokkr_hands::hands::cpu::CpuBudgetError::ReadAffinity { source },
            }) if attempt == ATTEMPT && source.kind() == std::io::ErrorKind::PermissionDenied
        ));
        assert!(refused_made.unboxed().is_none());

        // End-to-end `Engine::compose_at` check on the actual capped spec: failing
        // budget detection populates `spawn.refusal`, never falls back to an unrefused
        // `SpawnEnv::Inherit`, and writes no seat-tree row.
        DETECT_BUDGET.with_borrow_mut(|slot| *slot = Some(Box::new(move |_| eperm())));
        let refused_spawn = eng.compose_at(
            None,
            ids(),
            false,
            model_cmd.clone(),
            Some(&capped),
            None,
            "r.json",
        );
        assert_eq!(
            refused_spawn.refusal.as_deref(),
            Some(expected_refusal.as_str())
        );
        assert_eq!(refused_spawn.env, SpawnEnv::Inherit);
        assert_eq!(eng.store.seat_trees(&eng.run_id).unwrap(), vec![]);
    }
}

#[test]
fn home_and_engine_env_handle_non_utf8_without_panicking() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let utf8_home = dir.path().join("home-utf8");
    std::fs::create_dir_all(&utf8_home).unwrap();

    assert_eq!(home_from_os(None), None);
    assert_eq!(home_from_os(Some(OsString::from("relative/home"))), None);
    assert_eq!(
        home_from_os(Some(dir.path().join("missing-home").into_os_string())),
        None
    );
    assert_eq!(
        home_from_os(Some(utf8_home.clone().into_os_string())),
        Some(std::fs::canonicalize(&utf8_home).unwrap())
    );
    // Existing absolute non-UTF-8 HOME is preserved losslessly (not dropped as Homeless).
    // APFS on macOS rejects raw non-UTF-8 directory bytes with EILSEQ.
    #[cfg(target_os = "linux")]
    {
        let raw_home = dir.path().join(OsStr::from_bytes(b"home-\xff-raw"));
        std::fs::create_dir_all(&raw_home).unwrap();
        let canonical_raw_home = std::fs::canonicalize(&raw_home).unwrap();
        assert_eq!(
            home_from_os(Some(raw_home.clone().into_os_string())),
            Some(canonical_raw_home.clone())
        );
        assert!(canonical_raw_home
            .as_os_str()
            .as_bytes()
            .windows(4)
            .any(|w| w == b"\xff-ra"));
    }

    let vars = vec![
        (OsString::from("HOME"), utf8_home.clone().into_os_string()),
        (OsString::from("PATH"), OsString::from("/usr/bin")),
        (
            OsString::from("NON_UTF8_VAL"),
            OsStr::from_bytes(b"bad-\xff").to_os_string(),
        ),
        (
            OsStr::from_bytes(b"\x80BAD_KEY").to_os_string(),
            OsString::from("ignored"),
        ),
    ];
    let env = utf8_env_from(vars);
    assert_eq!(brokkr_hands::hands::home_dir(&env), utf8_home);
    assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
    assert!(!env.contains_key("NON_UTF8_VAL"));
}

#[test]
fn build_unboxed_env_preserves_non_utf8_home_and_paths_verbatim() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;

    use brokkr_hands::hands::{Bind, BindMode};

    let dir = tempfile::tempdir().unwrap();
    let utf8_home = dir.path().join("home-utf8");
    let raw_home = dir.path().join(OsStr::from_bytes(b"home-\xff-raw"));

    let mut env = crate::env_guard::EnvGuard::lock();
    env.remove("BROKKR_MAX_CPUS");
    let budget = brokkr_hands::hands::cpu::CpuBudget::detect(Some(1)).unwrap();

    // Pure UTF-8 paths keep `env_os` as None (no needless ExactlyOs upgrade).
    let (_, utf8_os) = build_unboxed_env(
        &[],
        &HandsSpec::default(),
        &[],
        &utf8_home.join("priv-home"),
        &utf8_home.join("priv-tmp"),
        &budget,
    );
    assert_eq!(utf8_os, None);

    // Non-UTF-8 HOME, private scratch paths, PATH, VOLTA_HOME, declared
    // toolchain homes, and CPU quota env vars are preserved verbatim in
    // `SpawnEnv::ExactlyOs` without UTF-8 replacement characters (`U+FFFD`).
    let raw_private_home = raw_home.join("scratch/home");
    let raw_private_tmp = raw_home.join("scratch/tmp");
    let raw_volta_bin = raw_home.join(".volta/bin");
    let raw_path = std::env::join_paths([raw_volta_bin.as_path(), Path::new("/usr/bin")]).unwrap();
    let raw_vars = vec![
        (OsString::from("HOME"), raw_home.clone().into_os_string()),
        (OsString::from("PATH"), raw_path.clone()),
    ];
    let spec = HandsSpec {
        max_cpus: Some(1),
        egress: None,
        binds: vec![Bind {
            path: "~/.cargo".to_string(),
            mode: BindMode::Ro,
            mask: vec![],
        }],
        ..HandsSpec::default()
    };
    let (_, os_table) = build_unboxed_env(
        &raw_vars,
        &spec,
        &[],
        &raw_private_home,
        &raw_private_tmp,
        &budget,
    );
    let os_table = os_table.expect("non-UTF-8 paths must produce lossless OsString table");
    assert_eq!(
        os_table.get(OsStr::new("BROKKR_MAX_CPUS")),
        Some(&OsString::from("1"))
    );
    assert_eq!(
        os_table.get(OsStr::new("BROKKR_EFFECTIVE_CPUS")),
        Some(&OsString::from("1"))
    );
    assert_eq!(
        os_table.get(OsStr::new("HOME")),
        Some(&raw_private_home.into_os_string())
    );
    for key in ["TMPDIR", "TMP", "TEMP"] {
        assert_eq!(
            os_table.get(OsStr::new(key)),
            Some(&raw_private_tmp.as_os_str().to_os_string())
        );
    }
    assert_eq!(os_table.get(OsStr::new("PATH")), Some(&raw_path));
    assert_eq!(
        os_table.get(OsStr::new("VOLTA_HOME")),
        Some(&raw_home.join(".volta").into_os_string())
    );
    assert_eq!(
        os_table.get(OsStr::new("CARGO_HOME")),
        Some(&raw_home.join(".cargo").into_os_string())
    );
    for val in os_table.values() {
        assert!(
            !val.as_bytes()
                .windows(3)
                .any(|w| w == "\u{FFFD}".as_bytes()),
            "lossless OsString env must never contain UTF-8 replacement bytes: {val:?}"
        );
    }

    let mut spawn = SiteSpawn::inherit(vec!["true".to_string()]);
    Made::Ready(Unboxed::default(), None).apply(None, &mut spawn);
    assert_eq!(spawn.refusal, None);
    assert_eq!(spawn.env, SpawnEnv::Inherit);
    Made::Ready(Unboxed::default(), Some(os_table.clone())).apply(None, &mut spawn);
    assert_eq!(spawn.refusal, None);
    assert_eq!(spawn.env, SpawnEnv::ExactlyOs(os_table));
}

#[cfg(target_os = "linux")]
#[test]
fn probe_network_prefix_os_resolves_unshare_beside_non_utf8_path_component() {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let raw_empty = dir.path().join(OsStr::from_bytes(b"bad-\xff-empty"));
    let raw_bin = dir.path().join(OsStr::from_bytes(b"bad-\xfe-bin"));
    let good_bin = dir.path().join("good-bin");
    let fail_bin = dir.path().join("fail-bin");
    for d in [&raw_empty, &raw_bin, &good_bin, &fail_bin] {
        std::fs::create_dir_all(d).unwrap();
    }
    let sources = dir.path().join("sources");
    std::fs::create_dir(&sources).unwrap();
    // Written beside, then copied in by a child and renamed: the probe
    // never execs a file this process held open for writing, which a
    // sibling test's fork could still hold (ETXTBSY).
    let install = |bin: &std::path::Path, code: u8| {
        let source = sources.join(format!("exit-{code}.sh"));
        std::fs::write(&source, format!("#!/bin/sh\nexit {code}\n")).unwrap();
        installed(bin, "unshare", &source);
    };
    install(&good_bin, 0);
    install(&fail_bin, 1);
    install(&raw_bin, 0);

    // Missing PATH and PATH without `unshare` return false without spawning.
    assert!(!probe_network_prefix_os(&BTreeMap::new(), 1000, 1000));
    let only_empty = BTreeMap::from([(OsString::from("PATH"), raw_empty.clone().into_os_string())]);
    assert!(!probe_network_prefix_os(&only_empty, 1000, 1000));

    // A non-UTF-8 PATH entry beside a valid UTF-8 directory still finds `unshare`.
    let mixed_ok = std::env::join_paths([raw_empty.as_path(), good_bin.as_path()]).unwrap();
    let ok_env = BTreeMap::from([(OsString::from("PATH"), mixed_ok)]);
    assert!(probe_network_prefix_os(&ok_env, 1000, 1000));

    let mixed_fail = std::env::join_paths([raw_empty.as_path(), fail_bin.as_path()]).unwrap();
    let fail_env = BTreeMap::from([(OsString::from("PATH"), mixed_fail)]);
    assert!(!probe_network_prefix_os(&fail_env, 1000, 1000));

    // `unshare` inside a non-UTF-8 directory itself is also discovered and invoked.
    let in_raw = BTreeMap::from([(OsString::from("PATH"), raw_bin.into_os_string())]);
    assert!(probe_network_prefix_os(&in_raw, 1000, 1000));

    // Exercise Engine::network_narrowing dispatch for both `Some(env_os)` and `None`.
    let (_ed1, mut eng_os) = engine(single_body(vec!["driver".into()]));
    eng_os.site_composer.network_prefix = None;
    assert!(eng_os.network_narrowing(&BTreeMap::new(), Some(&ok_env), 1000, 1000));

    let (_ed2, mut eng_utf8) = engine(single_body(vec!["driver".into()]));
    eng_utf8.site_composer.network_prefix = None;
    assert!(!eng_utf8.network_narrowing(&BTreeMap::new(), None, 1000, 1000));
}
