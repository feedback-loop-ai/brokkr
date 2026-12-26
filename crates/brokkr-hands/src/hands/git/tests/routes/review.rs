use super::*;
use crate::hands::git::corpus::NestedKind;
use std::ffi::OsStr;
use std::time::Duration;

#[test]
fn symlinked_hook_script_and_commondir_targets_refuse_edits_at_close() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let target = f.root.join("hook-target");
    std::fs::write(&target, "#!/bin/sh\necho one\n").unwrap();
    let dangle = f.root.join("dangling-target");
    let hooks = f.repo.join(".githooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::os::unix::fs::symlink(&target, hooks.join("post-checkout")).unwrap();
    std::os::unix::fs::symlink(&dangle, hooks.join("pre-commit")).unwrap();
    f.config("core.hooksPath", ".githooks");
    let pins = arm_fixture(&f, &f.repo).unwrap();
    assert_eq!(
        pins.direction_manifest()
            .unwrap()
            .entries()
            .get(&canonical(&target))
            .map(|entry| entry.observed()),
        Some(&Record::Regular {
            digest: {
                let mut digest = [0u8; 32];
                digest.copy_from_slice(&target_digest(&target));
                digest
            },
            executable: false,
        })
    );
    let bytes = std::fs::read(&target).unwrap();
    std::fs::write(&target, b"#!/bin/sh\necho evil\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&target)
        })
    );
    std::fs::write(&target, bytes).unwrap();
    pins.verify_entry().unwrap();
    std::fs::write(&dangle, "#!/bin/sh\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&dangle)
        })
    );
    std::fs::remove_file(&dangle).unwrap();
    pins.verify_entry().unwrap();

    let linked = Layout::Ordinary(Ordinary::Linked).build();
    let admin = linked.root.join("R/.git/worktrees/linked");
    let common_target = admin.join("commondir-target");
    std::fs::write(&common_target, "../..\n").unwrap();
    let commondir = admin.join("commondir");
    std::fs::remove_file(&commondir).unwrap();
    std::os::unix::fs::symlink("commondir-target", &commondir).unwrap();
    let pins = arm_fixture(&linked, &linked.repo).unwrap();
    assert_eq!(
        pins.direction_manifest()
            .unwrap()
            .entries()
            .get(&canonical(&common_target))
            .map(|entry| entry.observed()),
        Some(&Record::Regular {
            digest: {
                let mut digest = [0u8; 32];
                digest.copy_from_slice(&target_digest(&common_target));
                digest
            },
            executable: false,
        })
    );
    std::fs::write(&common_target, "../..\n\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&common_target)
        })
    );
    std::fs::write(&common_target, "../..\n").unwrap();
    pins.verify_entry().unwrap();
}

fn target_digest(path: &Path) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    Sha256::digest(std::fs::read(path).unwrap()).to_vec()
}

fn close_in_thread(pins: GitPins) -> Result<(), GitPinError> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(pins.verify_entry());
    });
    receive
        .recv_timeout(Duration::from_secs(60))
        .expect("the close must not block on a FIFO")
}

#[test]
fn post_arm_fifos_in_bounded_direction_reads_refuse_without_blocking() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let admin = f.repo.join(".git/worktrees/stuck");
    std::fs::create_dir_all(&admin).unwrap();
    let commondir = admin.join("commondir");
    crate::hands::git::corpus::fifo(&commondir, 0o400);
    // The new container is the first addition, before the FIFO beneath it.
    assert_eq!(
        close_in_thread(pins),
        Err(GitPinError::DirectionChanged {
            path: canonical(&f.repo.join(".git/worktrees"))
        })
    );

    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let objects = f.repo.join(".git/objects");
    std::fs::create_dir_all(objects.join("info")).unwrap();
    let alternates = objects.join("info/alternates");
    crate::hands::git::corpus::fifo(&alternates, 0o400);
    assert_eq!(
        close_in_thread(pins),
        Err(GitPinError::DirectionChanged {
            path: canonical(&alternates)
        })
    );
}

#[test]
fn fresh_meta_record_refuses_oversized_regular_files_at_the_one_mib_cap() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let config = f.repo.join(".git/config");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&config)
        .unwrap();
    file.set_len(2 * 1024 * 1024).unwrap();
    drop(file);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionEntryTooLarge {
            path: canonical(&config),
            limit: 1024 * 1024,
        })
    );
}

#[test]
fn escaping_symlink_into_a_nested_regions_git_directory_refuses_at_close() {
    let f = Layout::Route(Route::NestedKind(NestedKind::ExternalNested)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let link = f.repo.join("escape");
    std::os::unix::fs::symlink(f.root.join("external"), &link).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&link)
        })
    );
}

#[test]
fn close_reports_lost_scope_before_refused_shapes_and_walk_additions() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let untracked = f.repo.join("untracked");
    std::fs::create_dir_all(&untracked).unwrap();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    std::fs::write(f.repo.join(".gitignore"), "untracked/\n").unwrap();
    std::os::unix::fs::symlink(f.repo.join(".git"), f.repo.join("a-link")).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&untracked)
        })
    );

    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let nested = f.repo.join("a/nested/.git");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let alias = f.repo.join("z/.GIT");
    std::fs::create_dir_all(alias.parent().unwrap()).unwrap();
    std::fs::write(&alias, "gitdir: x\n").unwrap();
    let expected = if alias.with_file_name(".git").symlink_metadata().is_ok() {
        // On a case-insensitive filesystem (APFS), `z/.GIT` is `.git`, so
        // `a/nested/.git` precedes it in canonical order.
        canonical(&nested)
    } else {
        canonical(&alias)
    };
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: expected })
    );
}

#[test]
fn close_charges_additions_in_canonical_order_before_later_size_checks() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    f.prepare_flood();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let flood = f.repo.join(".git/info/flood");
    std::fs::create_dir(&flood).unwrap();
    for n in (0..520).rev() {
        let path = flood.join(format!("entry-{n:03}"));
        if n == 519 {
            let file = std::fs::File::create(&path).unwrap();
            file.set_len(1024 * 1024 + 1).unwrap();
        } else {
            std::fs::write(&path, b"x").unwrap();
        }
    }
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionManifestTooLarge {
            path: canonical(&flood.join("entry-001")),
            limit: 512,
        })
    );
}

#[test]
fn gitlink_added_inside_a_nested_region_names_the_region_top() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let outer = f.repo.join("outer");
    f.run(
        &f.root,
        &[
            "clone",
            "--no-local",
            f.repo.to_str().unwrap(),
            outer.to_str().unwrap(),
        ],
    );
    let lib = outer.join("lib");
    f.run(
        &f.root,
        &[
            "clone",
            "--no-local",
            outer.to_str().unwrap(),
            lib.to_str().unwrap(),
        ],
    );
    let pins = arm_fixture(&f, &f.repo).unwrap();
    f.run(&outer, &["add", "lib"]);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&lib)
        })
    );
}

#[test]
fn dot_git_alias_filters_only_hfs_ignorable_code_points() {
    for name in [".g\u{200e}it", ".g\u{202a}it"] {
        let f = Layout::Ordinary(Ordinary::Plain).build();
        let alias = f.repo.join(name);
        std::fs::write(&alias, "x\n").unwrap();
        assert_eq!(
            arm_fixture(&f, &f.repo).unwrap_err(),
            GitPinError::Arm(ArmRefusal::DotGitAlias {
                path: canonical_path(&alias)
            }),
            "{name:?}"
        );
    }
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let visible = f.repo.join(".g\u{2000}it");
    std::fs::write(&visible, "x\n").unwrap();
    arm_fixture(&f, &f.repo).unwrap();
}

#[test]
fn command_hooks_with_unset_home_refuses_unsupported_form() {
    let mut f = Layout::Ordinary(Ordinary::Plain).build();
    let valid = f.repo.join("valid-hooks");
    std::fs::create_dir_all(&valid).unwrap();
    f.set("GIT_CONFIG_COUNT", "2");
    f.set("GIT_CONFIG_KEY_0", "core.hooksPath");
    f.set("GIT_CONFIG_VALUE_0", "~/h");
    f.set("GIT_CONFIG_KEY_1", "core.hooksPath");
    f.set("GIT_CONFIG_VALUE_1", valid.to_str().unwrap());
    f.env.remove(OsStr::new("HOME"));
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::Arm(ArmRefusal::UnsupportedRoute {
            origin: crate::hands::git::refusal::RouteOrigin::Command(
                "GIT_CONFIG_KEY_0".to_string()
            ),
            cause: crate::hands::git::refusal::RouteCause::UnsupportedForm,
        })
    );
}

#[test]
fn alternates_comment_lines_are_ignored() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let objects = f.repo.join(".git/objects");
    std::fs::create_dir_all(objects.join("info")).unwrap();
    std::fs::write(
        objects.join("info/alternates"),
        "# not-a-path\n# second-comment\n",
    )
    .unwrap();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let manifest = pins.direction_manifest().unwrap();
    for comment in ["# not-a-path", "# second-comment"] {
        let path = canonical(&objects.join(comment));
        assert!(
            !manifest.entries().contains_key(&path),
            "comment recorded as {comment}: {:?}",
            manifest.entries().get(&path)
        );
    }
    pins.verify_entry().unwrap();
}

#[test]
fn symlinked_include_directory_shares_one_listing_pair() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let real = f.repo.join("tools/real");
    std::fs::create_dir_all(&real).unwrap();
    let included = real.join("a.cfg");
    std::fs::write(&included, "[fixture]\n observation = linked\n").unwrap();
    std::os::unix::fs::symlink("tools/real", f.repo.join("alias")).unwrap();
    f.run(
        &f.repo,
        &["config", "--add", "include.path", "../tools/real/a.cfg"],
    );
    f.run(
        &f.repo,
        &["config", "--add", "include.path", "../alias/a.cfg"],
    );
    let canonical_include = canonical(&included);
    crate::hands::git::ask::test_probe::start();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let questions = crate::hands::git::ask::test_probe::take();
    let listings = questions
        .iter()
        .filter(|question| {
            matches!(
                question,
                crate::hands::git::ask::Question::Route(
                    crate::hands::git::ask::RouteQuestion::ConfigFile(path)
                ) if path.as_path() == canonical_include
            )
        })
        .count();
    assert_eq!(listings, 1, "questions: {questions:?}");
    pins.verify_entry().unwrap();
}
