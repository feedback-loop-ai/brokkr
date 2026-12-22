//! What the close compares, and which change it names first: symlinks on the
//! way to a target, closed locations, the worktree and gitlink allowances,
//! and the order of routes, regions and additions.

use super::*;
use crate::hands::git::ask::DataQuestion;
use std::os::unix::fs::{symlink, PermissionsExt};

fn plain() -> Fixture {
    Layout::Ordinary(Ordinary::Plain).build()
}

fn armed(f: &Fixture) -> GitPins {
    let pins = arm_fixture(f, &f.repo).unwrap();
    pins.verify_entry().unwrap();
    pins
}

fn assert_changed(pins: &GitPins, path: &Path) {
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(path)
        })
    );
}

/// Repoint `mid` from `one` to `two`, expect the close to name it, and put
/// it back.
fn assert_repoint_refused(pins: &GitPins, mid: &Path) {
    replace_link(mid, Path::new("two"));
    assert_changed(pins, mid);
    replace_link(mid, Path::new("one"));
    pins.verify_entry().unwrap();
}

fn file(path: &Path, data: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

fn mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

fn clone_into(f: &Fixture, at: &str) -> PathBuf {
    let top = f.repo.join(at);
    let (from, to) = (f.repo.to_str().unwrap(), top.to_str().unwrap());
    f.run(&f.root, &["clone", "--no-local", "-q", from, to]);
    top
}

#[test]
fn a_repointed_link_on_the_way_to_a_symlinked_leaf_refuses_at_that_link() {
    // The leaf, its target's kind, and both targets stay as the arm met them.
    for (leaf, directory) in [
        ("hooks/post-checkout", false),
        ("info/attributes", false),
        ("extra", true),
        ("logs", true),
    ] {
        let f = plain();
        for name in ["one", "two"] {
            let target = f.repo.join("tools").join(name);
            if directory {
                file(&target.join("entry"), name);
            } else {
                file(&target, name);
            }
        }
        let mid = f.repo.join("tools/mid");
        symlink("one", &mid).unwrap();
        let link = f.repo.join(".git").join(leaf);
        let _ = std::fs::remove_dir_all(&link);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&mid, &link).unwrap();
        let pins = armed(&f);
        assert_repoint_refused(&pins, &mid);
    }
}

#[test]
fn a_directory_on_the_way_to_a_hook_target_may_not_become_a_symlink() {
    // `turn/..` leads elsewhere once `turn` is a link. Git ignores `turn`,
    // so no scope check stands in for the recorded route.
    let f = plain();
    file(&f.repo.join(".gitignore"), "turn\n");
    file(&f.repo.join("tools/hook"), "armed");
    file(&f.repo.join("elsewhere/tools/hook"), "other");
    std::fs::create_dir(f.repo.join("elsewhere/inner")).unwrap();
    let turn = f.repo.join("turn");
    std::fs::create_dir(&turn).unwrap();
    let hooks = f.repo.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    symlink("../../turn/../tools/hook", hooks.join("post-checkout")).unwrap();
    let pins = armed(&f);
    // A real directory made anew keeps the target.
    std::fs::remove_dir(&turn).unwrap();
    std::fs::create_dir(&turn).unwrap();
    pins.verify_entry().unwrap();
    std::fs::remove_dir(&turn).unwrap();
    symlink("elsewhere/inner", &turn).unwrap();
    assert_eq!(
        std::fs::read_to_string(hooks.join("post-checkout")).unwrap(),
        "other"
    );
    assert_changed(&pins, &turn);
}

#[test]
fn a_repointed_link_under_a_symlinked_commondir_refuses_at_that_link() {
    for nested in [false, true] {
        let mut f = plain();
        let admin = if nested {
            // The checkout holds a linked worktree of an outside repository.
            f.run(&f.root, &["clone", "-q", f.repo.to_str().unwrap(), "main"]);
            let lib = f.repo.join("lib");
            let main = f.root.join("main");
            let add = ["worktree", "add", "-q", "--detach", lib.to_str().unwrap()];
            f.run(&main, &add);
            main.join(".git/worktrees/lib")
        } else {
            let linked = Layout::Ordinary(Ordinary::Linked).build();
            f = linked;
            f.root.join("R/.git/worktrees/linked")
        };
        let commondir = admin.join("commondir");
        let mid = f.repo.join("tools/mid");
        for name in ["one", "two"] {
            file(&f.repo.join("tools").join(name), "../..\n");
        }
        symlink("one", &mid).unwrap();
        replace_link(&commondir, &mid);
        let pins = armed(&f);
        assert_repoint_refused(&pins, &mid);
        // Git takes this route to its direction, so another directory on the
        // way is a change though it holds the same entries.
        let (tools, armed) = (f.repo.join("tools"), f.repo.join("armed"));
        std::fs::rename(&tools, &armed).unwrap();
        std::fs::create_dir(&tools).unwrap();
        for name in ["one", "two", "mid"] {
            std::fs::rename(armed.join(name), tools.join(name)).unwrap();
        }
        assert_changed(&pins, &tools);
    }
}

#[test]
fn a_closed_location_refuses_any_other_kind_and_a_searchable_directory() {
    let f = Layout::Route(Route::Environment(Environment::Unreadable)).build();
    let (own, dir) = (
        f.root.join("home/.gitconfig"),
        f.root.join("home/.config/git"),
    );
    let readable = f.root.join("readable");
    file(&readable, "[core]\n\tfsmonitor = false\n");
    let pins = armed(&f);

    std::fs::remove_file(&own).unwrap();
    symlink(&readable, &own).unwrap();
    assert_changed(&pins, &own);
    std::fs::remove_file(&own).unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, &own, rustix::fs::Mode::empty()).unwrap();
    assert_changed(&pins, &own);
    std::fs::remove_file(&own).unwrap();
    std::fs::create_dir(&own).unwrap();
    mode(&own, 0o000);
    assert_changed(&pins, &own);
    std::fs::remove_dir(&own).unwrap();
    std::fs::write(&own, "closed").unwrap();
    mode(&own, 0o000);
    pins.verify_entry().unwrap();

    // Searchable and unlisted: Git opens `config` beneath it.
    mode(&dir, 0o700);
    file(&dir.join("config"), "[core]\n\tfsmonitor = false\n");
    mode(&dir, 0o111);
    assert!(std::fs::read_dir(&dir).is_err());
    assert!(std::fs::read(dir.join("config")).is_ok());
    assert_changed(&pins, &dir);
    // Listed and unsearchable: Git still cannot look `config` up.
    mode(&dir, 0o444);
    pins.verify_entry().unwrap();
    mode(&dir, 0o700);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "closed").unwrap();
    mode(&dir, 0o000);
    assert_changed(&pins, &dir);
    std::fs::remove_file(&dir).unwrap();
    symlink(f.root.join("absent"), &dir).unwrap();
    assert_changed(&pins, &dir);
}

#[test]
fn a_new_worktrees_container_needs_only_valid_external_administration() {
    fn outside(f: &Fixture) {
        let outside = f.root.join("outside");
        let add = ["worktree", "add", "-q", "--detach"];
        f.run(&f.repo, &[&add[..], &[outside.to_str().unwrap()]].concat());
    }
    let shapes: [fn(&Fixture, &Path); 7] = [
        |_, at| std::fs::create_dir(at).unwrap(),
        |_, at| std::fs::write(at, "file").unwrap(),
        |f, at| symlink(f.root.join("home"), at).unwrap(),
        |_, at| file(&at.join("logs/commondir"), "../..\n"),
        |f, at| {
            // A link to a valid administration directory is not one.
            outside(f);
            std::fs::rename(at.join("outside"), at.join("moved")).unwrap();
            symlink("moved", at.join("outside")).unwrap();
        },
        |f, at| {
            // Git writes each back-pointer as a regular file.
            outside(f);
            let data = f.root.join("commondir");
            std::fs::write(&data, "../..\n").unwrap();
            replace_link(&at.join("outside/commondir"), &data);
        },
        |f, at| {
            outside(f);
            let gitdir = at.join("outside/gitdir");
            let data = f.root.join("gitdir");
            std::fs::copy(&gitdir, &data).unwrap();
            replace_link(&gitdir, &data);
        },
    ];
    for shape in shapes {
        let f = plain();
        let pins = armed(&f);
        let container = f.repo.join(".git/worktrees");
        shape(&f, &container);
        assert_changed(&pins, &container);
    }
}

#[test]
fn an_external_worktree_of_another_repository_is_no_ordinary_work() {
    let f = Layout::Ordinary(Ordinary::Module).build();
    let pins = armed(&f);
    let outside = f.root.join("outside");
    let add = ["worktree", "add", "-q", "--detach"];
    let args = [&add[..], &[outside.to_str().unwrap()]].concat();
    f.run(&f.repo.join("lib"), &args);
    assert_changed(&pins, &f.repo.join(".git/modules/lib/worktrees"));
    // The same worktree of the operated repository is.
    f.run(
        &f.repo.join("lib"),
        &["worktree", "remove", outside.to_str().unwrap()],
    );
    pins.verify_entry().unwrap();
    f.run(&f.repo, &args);
    pins.verify_entry().unwrap();
}

#[test]
fn gitlinks_count_when_added_or_removed_at_a_nested_entry_alone() {
    let f = plain();
    let lib = clone_into(&f, "lib");
    std::fs::create_dir(f.repo.join("empty")).unwrap();
    f.run(&f.repo, &["add", "lib"]);
    let pins = armed(&f);
    let entry = std::fs::read(lib.join(".git/HEAD")).unwrap();
    f.run(&f.repo, &["rm", "--cached", "-fq", "lib"]);
    assert_eq!(std::fs::read(lib.join(".git/HEAD")).unwrap(), entry);
    assert_changed(&pins, &lib);
    f.run(&f.repo, &["add", "lib"]);
    pins.verify_entry().unwrap();

    // `empty` holds no `.git`, so its gitlink is index data both ways.
    let head = f.run(&f.repo, &["rev-parse", "HEAD"]);
    let link = format!("160000,{},empty", head.trim_end());
    f.run(&f.repo, &["update-index", "--add", "--cacheinfo", &link]);
    let staged = f.run(&f.repo, &["ls-files", "--stage", "empty"]);
    assert!(staged.starts_with("160000 "), "{staged}");
    pins.verify_entry().unwrap();
    let pins = armed(&f);
    f.run(&f.repo, &["rm", "--cached", "-fq", "empty"]);
    pins.verify_entry().unwrap();
}

#[test]
fn regions_answer_in_the_canonical_order_of_their_entries() {
    let f = plain();
    let tops = ["a/deep/lib", "a/deep/lib/inner", "b", "z/lib"].map(|at| clone_into(&f, at));
    let pins = armed(&f);
    let indexes = tops.each_ref().map(|top| {
        let index = top.join(".git/index");
        let bytes = std::fs::read(&index).unwrap();
        std::fs::write(&index, b"bad").unwrap();
        (index, bytes)
    });
    for (top, (index, bytes)) in tops.iter().zip(indexes) {
        match pins.verify_entry() {
            Err(GitPinError::CloseQuestion {
                repository,
                question: DataQuestion::IndexStage,
                ..
            }) => assert_eq!(repository.as_path(), canonical(top)),
            other => panic!("{top:?}: {other:?}"),
        }
        std::fs::write(index, bytes).unwrap();
    }
    pins.verify_entry().unwrap();
}

#[test]
fn a_moved_route_is_named_at_its_first_change_before_the_tail_it_left() {
    // The include's route is `z`, then `a`, then the file; only the second
    // case reaches `a` by a route of its own.
    for independent in [false, true] {
        let f = plain();
        for name in ["a", "b"] {
            let data = format!("[fixture]\n\tobservation = {name}\n");
            file(&f.repo.join(name).join("x.cfg"), &data);
        }
        symlink("a", f.repo.join("z")).unwrap();
        let add = ["config", "--add", "include.path"];
        f.run(&f.repo, &[&add[..], &["../z/x.cfg"]].concat());
        if independent {
            f.run(&f.repo, &[&add[..], &["../a/x.cfg"]].concat());
        }
        let pins = armed(&f);
        replace_link(&f.repo.join("z"), Path::new("b"));
        std::fs::remove_dir_all(f.repo.join("a")).unwrap();
        assert_changed(&pins, &f.repo.join(if independent { "a" } else { "z" }));
    }

    // Content walked behind a link is a tail of that link's route.
    let f = plain();
    file(&f.repo.join(".aa/entry"), "armed");
    file(&f.repo.join("b/entry"), "other");
    let link = f.repo.join(".git/extra");
    symlink("../.aa", &link).unwrap();
    let pins = armed(&f);
    file(&f.repo.join(".aa/entry"), "edited");
    assert_changed(&pins, &f.repo.join(".aa/entry"));
    replace_link(&link, Path::new("../b"));
    assert_changed(&pins, &link);
}

#[test]
fn additions_are_charged_before_a_directory_that_cannot_be_scanned() {
    for closed in ["aaa", "zzz"] {
        let f = plain();
        f.prepare_flood();
        let pins = armed(&f);
        let closed = f.repo.join(".git/info/flood").join(closed);
        std::fs::create_dir_all(&closed).unwrap();
        mode(&closed, 0o000);
        // One small addition: the scan is incomplete, and says where.
        match pins.verify_entry() {
            Err(GitPinError::Io { path, kind, .. }) => {
                assert_eq!(path.as_path(), canonical(&closed));
                assert_eq!(kind, std::io::ErrorKind::PermissionDenied);
            }
            other => panic!("{closed:?}: {other:?}"),
        }
        mode(&closed, 0o700);
        std::fs::remove_dir_all(f.repo.join(".git/info/flood")).unwrap();
        f.flood(false);
        std::fs::create_dir(&closed).unwrap();
        mode(&closed, 0o000);
        let crossing = if closed.ends_with("aaa") {
            "entry-000"
        } else {
            "entry-001"
        };
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionManifestTooLarge {
                path: canonical(&f.repo.join(".git/info/flood").join(crossing)),
                limit: 512,
            })
        );
        mode(&closed, 0o700);
    }
}

#[test]
fn an_invalid_back_pointer_waits_for_the_least_addition() {
    let f = Layout::Ordinary(Ordinary::OutsideWorktree).build();
    let git = f.repo.join(".git");
    let pins = armed(&f);
    let admin = git.join("worktrees/w");
    file(&admin.join("commondir"), "\n");
    assert_changed(&pins, &admin);
    file(&git.join("info/aaa"), "x");
    assert_changed(&pins, &git.join("info/aaa"));
}

#[test]
fn a_new_link_is_the_addition_and_the_scan_follows_none() {
    // The second name is one Git keeps data under.
    for name in ["extra", "rr-cache"] {
        let f = plain();
        file(&f.repo.join(".aa/entry"), "x");
        let pins = armed(&f);
        let link = f.repo.join(".git").join(name);
        symlink("../.aa", &link).unwrap();
        assert_changed(&pins, &link);
    }
}

#[test]
fn an_entry_that_can_no_longer_be_looked_up_is_a_change() {
    let f = Layout::Ordinary(Ordinary::Module).build();
    let info = f.repo.join(".git/info");
    let exclude = info.join("exclude");
    file(&exclude, "x");
    let pins = armed(&f);
    let changed = GitPinError::DirectionChanged {
        path: canonical(&exclude),
    };
    mode(&info, 0o600);
    assert_eq!(pins.verify_entry(), Err(changed));
    mode(&info, 0o700);
    pins.verify_entry().unwrap();

    // The nested entry comes first and is behind a file: the directory that
    // stood there is the first change on its route.
    let lib = f.repo.join("lib");
    std::fs::rename(&lib, f.repo.join("aside")).unwrap();
    std::fs::write(&lib, "file").unwrap();
    assert_changed(&pins, &lib);
}

#[test]
fn an_unlisted_lfs_directory_is_recorded_whole() {
    let f = plain();
    let entry = f.repo.join(".git/lfs/extra/deep/entry");
    file(&entry, "x");
    let pins = armed(&f);
    std::fs::write(&entry, "y").unwrap();
    assert_changed(&pins, &entry);
}

#[test]
fn a_link_into_a_closed_directory_refuses_the_arm_there() {
    let f = plain();
    let closed = f.repo.join("tools/closed");
    file(&closed.join("target/entry"), "x");
    symlink(closed.join("target"), f.repo.join(".git/extra")).unwrap();
    mode(&closed, 0o000);
    let refused = arm_fixture(&f, &f.repo).unwrap_err();
    mode(&closed, 0o700);
    let expected = crate::hands::CanonicalPath::of(&closed).unwrap();
    assert!(
        matches!(
            &refused,
            GitPinError::Io { path, kind: std::io::ErrorKind::PermissionDenied, .. }
                if *path == expected
        ),
        "{refused:?}"
    );
    armed(&f);
}

/// Give the nested repository `lib` a program that leaves `marker`, for a
/// `git status` of the checkout to run once a gitlink names `lib`.
fn plant_program(f: &Fixture, lib: &Path, marker: &Path) {
    let program = f.root.join("program");
    file(
        &program,
        &format!("#!/bin/sh\n: > '{}'\n", marker.display()),
    );
    mode(&program, 0o755);
    f.run(
        lib,
        &["config", "core.fsmonitor", program.to_str().unwrap()],
    );
}

#[test]
fn a_repository_added_behind_a_searchable_unlisted_directory_refuses_at_close() {
    let f = plain();
    let pins = armed(&f);
    let dir = f.repo.join("d");
    let lib = clone_into(&f, "d/lib");
    let marker = f.root.join("ran");
    plant_program(&f, &lib, &marker);
    let head = f.run(&lib, &["rev-parse", "HEAD"]);
    let link = format!("160000,{},d/lib", head.trim_end());
    f.run(&f.repo, &["update-index", "--add", "--cacheinfo", &link]);
    mode(&dir, 0o111);
    assert!(std::fs::read_dir(&dir).is_err());
    assert_changed(&pins, &dir);
    assert!(!marker.exists());
    // What the close refused is what Git reaches without listing `d`.
    f.run(&f.repo, &["status", "--porcelain"]);
    assert!(marker.exists());
    // Closed to search, `d` hides nothing Git can reach.
    std::fs::remove_file(&marker).unwrap();
    mode(&dir, 0o000);
    pins.verify_entry().unwrap();
    f.run(&f.repo, &["status", "--porcelain"]);
    assert!(!marker.exists());
    mode(&dir, 0o700);
}

#[test]
fn a_searchable_unlisted_directory_refuses_the_arm_there() {
    let f = plain();
    let dir = f.repo.join("d");
    clone_into(&f, "d/lib");
    mode(&dir, 0o111);
    let refused = arm_fixture(&f, &f.repo).unwrap_err();
    let expected = canonical_path(&dir);
    assert!(
        matches!(
            &refused,
            GitPinError::Io { path, kind: std::io::ErrorKind::PermissionDenied, .. }
                if *path == expected
        ),
        "{refused:?}"
    );
    mode(&dir, 0o700);
    armed(&f);
}

#[test]
fn an_untracked_directory_that_cannot_be_listed_holds_nothing() {
    let f = plain();
    let closed = f.repo.join("closed");
    std::fs::create_dir(&closed).unwrap();
    mode(&closed, 0o000);
    armed(&f);
    mode(&closed, 0o700);
}

#[test]
fn an_armed_directory_that_can_no_longer_be_listed_is_named_before_its_children() {
    let f = plain();
    let dir = f.repo.join("d");
    std::fs::create_dir_all(dir.join("inner")).unwrap();
    let pins = armed(&f);
    mode(&dir, 0o111);
    assert_changed(&pins, &dir);
    mode(&dir, 0o700);
    pins.verify_entry().unwrap();
}

#[test]
fn a_repository_whose_entry_sorts_before_its_holders_answers_first() {
    // `lib/.config/inner/.git` sorts before `lib/.git`.
    let f = plain();
    let [lib, inner] = ["lib", "lib/.config/inner"].map(|at| clone_into(&f, at));
    let pins = armed(&f);
    for top in [&lib, &inner] {
        std::fs::write(top.join(".git/index"), b"bad").unwrap();
    }
    match pins.verify_entry() {
        Err(GitPinError::CloseQuestion {
            repository,
            question: DataQuestion::IndexStage,
            ..
        }) => assert_eq!(repository.as_path(), canonical(&inner)),
        other => panic!("{other:?}"),
    }
    // The records of the two repositories compare in the same order.
    for top in [&lib, &inner] {
        file(&top.join(".git/config"), "[core]\n\tbare = false\n");
    }
    assert_changed(&pins, &inner.join(".git/config"));
}

#[test]
fn pins_compare_equal_only_over_equal_observations() {
    let f = plain();
    let first = armed(&f);
    assert_eq!(armed(&f), first);
    f.run(&f.repo, &["config", "fixture.observation", "other"]);
    assert_ne!(armed(&f), first);
}

#[test]
fn an_arm_that_finds_no_checkout_refuses_at_the_absent_entry() {
    let f = plain();
    let outside = f.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    assert_eq!(
        arm_fixture(&f, &outside),
        Err(GitPinError::Io {
            path: canonical_path(&outside.join(".git")),
            kind: std::io::ErrorKind::NotFound,
            errno: None,
            detail: "checkout entry resolved to no repository".into(),
        })
    );
}
