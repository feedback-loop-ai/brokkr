//! Linux namespace box checks for Git's direction routes (design DD12,
//! task 6.4). Mounts, command outcomes, host state and the typed pin close
//! are asserted here; boxed engine launch, journal and replay assertions
//! live in `brokkr-runtime`'s `direction_tests::boxed`.

use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::hands::git::corpus::{
    Fixture, Held, Hooks, Include, Intermediate, Layout, ModuleRoute, NestedKind, Ordinary, Route,
};
use crate::hands::{
    boundary_evidence_required, execute, git_facts, require_bwrap, seal, skip_boundary_proof,
    GitEnvironment, GitPinError, GitPinTrust, GitPins, HandsSpec, Session,
};

/// A Git question deadline that lets the non-blocking questions finish on
/// a loaded suite while the FIFO question still expires: short beside
/// production's 120 seconds, long beside the old 150-300 ms bounds.
const FIFO_QUESTION_DEADLINE: Duration = Duration::from_secs(10);

const ERRNO_PROBE: &str = r#"import errno, os
def show(label, fn):
    try:
        fn()
        print(label, "OK")
    except OSError as e:
        print(label, errno.errorcode.get(e.errno, str(e.errno)))
"#;

fn box_available() -> bool {
    if !require_bwrap().is_ok_and(crate::namespace::namespace_probe) {
        let reason = "this environment cannot create a bubblewrap namespace";
        skip_boundary_proof(boundary_evidence_required(), reason);
        return false;
    }
    true
}

fn private_root(fixture: &Fixture) {
    crate::hands::tests::allow_boxed_without_sysfs();
    let _ = std::fs::set_permissions(&fixture.root, std::fs::Permissions::from_mode(0o700));
}

fn run_box_with(fixture: &Fixture, spec: HandsSpec, script: &str) -> crate::hands::Executed {
    private_root(fixture);
    let artifacts = fixture.root.join("direction-artifacts");
    std::fs::create_dir_all(&artifacts).unwrap();
    let dir = fixture.root.join("direction-session");
    std::fs::create_dir_all(&dir).unwrap();
    let reach = seal(
        &spec,
        &fixture.root.join("home"),
        &fixture.repo,
        &git_facts(&fixture.repo).unwrap(),
        None,
    );
    let session = Session::placed_under(
        &dir,
        &fixture.repo,
        &format!("seat-{}", uuid::Uuid::new_v4()),
    );
    execute(
        &spec,
        &fixture.repo,
        &artifacts,
        &reach,
        &session,
        script,
        Duration::from_secs(30),
    )
    .unwrap()
}

fn run_box(fixture: &Fixture, script: &str) -> crate::hands::Executed {
    run_box_with(fixture, HandsSpec::default(), script)
}

fn box_script(probe: &str) -> String {
    format!("python3 - <<'PY'\n{ERRNO_PROBE}{probe}PY\n")
}

fn assert_errno(ran: &crate::hands::Executed, label: &str, expected: &str) {
    let wanted = format!("{label} {expected}");
    assert!(
        ran.stdout.lines().any(|line| line.trim() == wanted),
        "expected `{wanted}` in box output:\n{}",
        ran.render()
    );
}

fn arm(fixture: &Fixture) -> GitPins {
    let git = GitEnvironment::from(fixture);
    GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap()
}

fn canonical(path: &Path) -> PathBuf {
    crate::hands::CanonicalPath::of(path).unwrap().into_path()
}

fn assert_refused_at(pins: &GitPins, path: &Path) {
    let expected = canonical(path);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: expected })
    );
}

#[test]
fn operated_git_entry_is_immovable_and_direction_leaves_are_read_only() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let config = fixture.repo.join(".git/config");
    let exclude = fixture.repo.join(".git/info/exclude");
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    std::fs::write(&exclude, "exclude\n").unwrap();
    let config_before = std::fs::read(&config).unwrap();
    let pins = arm(&fixture);
    let script = box_script(
        r##"show("rename-git", lambda: os.rename(".git", ".git-moved"))
show("rmdir-git", lambda: os.rmdir(".git"))
show("write-config", lambda: open(".git/config", "a").write("x\n"))
show("write-exclude", lambda: open(".git/info/exclude", "a").write("x\n"))
"##,
    );
    let ran = run_box(&fixture, &script);
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_errno(&ran, "rename-git", "EBUSY");
    assert_errno(&ran, "rmdir-git", "EBUSY");
    assert_errno(&ran, "write-config", "EROFS");
    assert_errno(&ran, "write-exclude", "EROFS");
    assert!(fixture.repo.join(".git").is_dir());
    assert!(!fixture.repo.join(".git-moved").exists());
    assert_eq!(std::fs::read(&config).unwrap(), config_before);
    assert_eq!(std::fs::read(&exclude).unwrap(), b"exclude\n");
    pins.verify_entry().unwrap();
}

#[test]
fn configuration_named_worktree_content_is_writable_and_refuses_at_the_file() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
    let hook = fixture.repo.join(".githooks/pre-commit");
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\ntest -d .githooks\nprintf '#!/bin/sh\\necho seat\\n' > .githooks/pre-commit\nchmod 644 .githooks/pre-commit\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(std::fs::read(&hook).unwrap(), b"#!/bin/sh\necho seat\n");
    assert_eq!(
        std::fs::metadata(&hook).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_refused_at(&pins, &hook);

    let fixture = Layout::Route(Route::Include(Include::TrackedInclude)).build();
    let include = fixture.repo.join("tools/git.config");
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\ntest -f tools/git.config\nprintf '[fixture]\\n\\tobservation = direct\\n' > tools/git.config\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(
        std::fs::read(&include).unwrap(),
        b"[fixture]\n\tobservation = direct\n"
    );
    assert_refused_at(&pins, &include);

    let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
    let before = std::fs::read(fixture.repo.join(".githooks/pre-commit")).unwrap();
    let mode = std::fs::metadata(fixture.repo.join(".githooks/pre-commit"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\nfor f in .githooks/pre-commit; do cp -p \"$f\" \"$f.tmp\" && mv -f \"$f.tmp\" \"$f\"; done\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(
        std::fs::read(fixture.repo.join(".githooks/pre-commit")).unwrap(),
        before
    );
    assert_eq!(
        std::fs::metadata(fixture.repo.join(".githooks/pre-commit"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        mode
    );
    pins.verify_entry().unwrap();
}

#[test]
fn tracked_switch_and_conditional_hooks_activation_refuse_in_the_box() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
    fixture.run(&fixture.repo, &["switch", "-c", "other"]);
    std::fs::write(fixture.repo.join(".githooks/pre-commit"), "other\n").unwrap();
    fixture.run(&fixture.repo, &["commit", "-am", "other"]);
    fixture.run(&fixture.repo, &["switch", "-q", "main"]);
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\ntest \"$(git config --get core.hooksPath)\" = .githooks\ngit switch -q other\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    let hook = fixture.repo.join(".githooks/pre-commit");
    assert_eq!(std::fs::read(&hook).unwrap(), b"other\n");
    assert_eq!(
        fixture
            .run(&fixture.repo, &["config", "--get", "core.hooksPath"])
            .trim(),
        ".githooks"
    );
    assert_refused_at(&pins, &hook);

    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let config = fixture.repo.join("tools/feat.cfg");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "[core]\n hooksPath = .feathooks\n").unwrap();
    fixture.run(
        &fixture.repo,
        &[
            "config",
            "includeIf.onbranch:feat/**.path",
            "../tools/feat.cfg",
        ],
    );
    fixture.run(&fixture.repo, &["branch", "feat/x"]);
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\ngit switch -q feat/x\nmkdir -p .feathooks\nprintf 'feature\\n' > .feathooks/post-index-change\nchmod 644 .feathooks/post-index-change\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    let child = fixture.repo.join(".feathooks/post-index-change");
    assert_eq!(std::fs::read(&child).unwrap(), b"feature\n");
    assert_eq!(
        fixture
            .run(&fixture.repo, &["config", "--get", "core.hooksPath"])
            .trim(),
        ".feathooks"
    );
    assert_refused_at(&pins, &fixture.repo.join(".feathooks"));
}

#[test]
fn system_config_creation_refuses_at_the_canonical_file() {
    if !box_available() {
        return;
    }
    for with_nosystem in [false, true] {
        let mut fixture = Layout::Ordinary(Ordinary::Plain).build();
        std::fs::create_dir_all(fixture.repo.join("tools")).unwrap();
        std::fs::write(fixture.repo.join("tools/keep"), "keep\n").unwrap();
        fixture.run(&fixture.repo, &["add", "tools"]);
        fixture.run(&fixture.repo, &["commit", "-qm", "tools"]);
        let system = fixture.repo.join("tools/system.gitconfig");
        fixture
            .env
            .insert("GIT_CONFIG_SYSTEM".into(), system.as_os_str().to_owned());
        if with_nosystem {
            fixture.env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        } else {
            fixture
                .env
                .remove(std::ffi::OsStr::new("GIT_CONFIG_NOSYSTEM"));
        }
        let pins = arm(&fixture);
        let prefix = if with_nosystem {
            "export GIT_CONFIG_NOSYSTEM=1"
        } else {
            "unset GIT_CONFIG_NOSYSTEM"
        };
        let script = format!(
            "set -e\n{prefix}\nexport GIT_CONFIG_SYSTEM='{}'\ntest -d tools\ntest ! -e tools/system.gitconfig\nprintf '[fixture]\\n\\tobservation = created\\n' > tools/system.gitconfig\nchmod 644 tools/system.gitconfig\n",
            system.display()
        );
        let ran = run_box(&fixture, &script);
        assert_eq!(ran.exit_code, 0, "{}", ran.render());
        assert_eq!(
            std::fs::read(&system).unwrap(),
            b"[fixture]\n\tobservation = created\n"
        );
        assert_eq!(
            std::fs::metadata(&system).unwrap().permissions().mode() & 0o777,
            0o644
        );
        assert_refused_at(&pins, &system);
        let listing = fixture.output(
            &fixture.repo,
            &["config", "--list", "--show-origin", "--show-scope"],
        );
        let text = String::from_utf8_lossy(&listing.stdout);
        let row = format!("system\tfile:{}", system.display());
        assert_eq!(
            text.lines().any(|line| line.starts_with(&row)),
            !with_nosystem,
            "{text}"
        );
    }
}

#[test]
fn intermediate_route_components_refuse_at_their_links() {
    if !box_available() {
        return;
    }
    for (case, entry, target) in [
        (Intermediate::ConfiguredHooks, ".hk", "evil"),
        (Intermediate::DefaultHooks, ".hk2", "evil"),
        (Intermediate::LinkedHooks, ".hk3", "evil3"),
        (Intermediate::TemplateLink, "tl", "evil"),
    ] {
        let fixture = Layout::Route(Route::Intermediate(case)).build();
        let link = fixture.repo.join(entry);
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        let pins = arm(&fixture);
        let script = format!(
            "set -e\nrm '{}'\nln -s '{}' '{}'\n",
            link.display(),
            target,
            link.display()
        );
        let ran = run_box(&fixture, &script);
        assert_eq!(ran.exit_code, 0, "{case:?}: {}", ran.render());
        assert_eq!(std::fs::read_link(&link).unwrap(), PathBuf::from(target));
        assert_refused_at(&pins, &link);
        if case == Intermediate::TemplateLink {
            let fresh = fixture.root.join("fresh-template-copy");
            std::fs::create_dir_all(&fresh).unwrap();
            fixture.run(&fresh, &["init", "-q", "-b", "main"]);
            assert_eq!(
                std::fs::read(fresh.join(".git/hooks/post-checkout")).unwrap(),
                b"second\n"
            );
        } else {
            let selected = fixture.run(&fixture.repo, &["rev-parse", "--git-path", "hooks"]);
            let selected = fixture.repo.join(selected.trim());
            let expected = match case {
                Intermediate::ConfiguredHooks | Intermediate::DefaultHooks => {
                    fixture.repo.join("evil/hooks")
                }
                Intermediate::LinkedHooks => fixture.repo.join("evil3/hooks"),
                Intermediate::TemplateLink => unreachable!(),
            };
            assert_eq!(
                selected.canonicalize().unwrap(),
                expected.canonicalize().unwrap(),
                "{case:?}"
            );
        }
    }
}

#[test]
fn module_worktree_and_external_mods_links_refuse_at_the_link() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Route(Route::ModuleRoute(ModuleRoute::WorktreeLink)).build();
    let w = fixture.repo.join("w");
    let pins = arm(&fixture);
    let ran = run_box(&fixture, "set -e\nrm w\nln -s alt w\n");
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(std::fs::read_link(&w).unwrap(), PathBuf::from("alt"));
    assert_refused_at(&pins, &w);
    assert_eq!(
        std::fs::read(fixture.repo.join("alt/lib/.hk/post-commit")).unwrap(),
        b"alternate"
    );

    let fixture = Layout::Route(Route::ExternalMods).build();
    let mods = fixture.repo.join("mods");
    let gitfile = fixture.repo.join("lib/.git");
    let gitfile_before = std::fs::read(&gitfile).unwrap();
    let old_before = std::fs::read(fixture.root.join("old/lib/config")).unwrap();
    let new_before = std::fs::read(fixture.root.join("new/lib/config")).unwrap();
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\ntest -L mods\nrm mods\nln -s ../new mods\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(std::fs::read_link(&mods).unwrap(), PathBuf::from("../new"));
    assert_eq!(std::fs::read(&gitfile).unwrap(), gitfile_before);
    assert_eq!(
        std::fs::read(fixture.root.join("old/lib/config")).unwrap(),
        old_before
    );
    assert_eq!(
        std::fs::read(fixture.root.join("new/lib/config")).unwrap(),
        new_before
    );
    assert_refused_at(&pins, &mods);
    assert_eq!(
        fixture
            .run(
                &fixture.root.join("new/lib"),
                &["config", "--get", "fixture.observation"],
            )
            .trim(),
        "new"
    );
}

#[test]
fn a_gitfile_route_directory_refuses_at_x_y() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Module).build();
    let lib = fixture.repo.join("lib");
    std::fs::write(lib.join(".git"), "gitdir: ../x/y/../../.git/modules/lib\n").unwrap();
    std::fs::create_dir_all(fixture.repo.join("x/y")).unwrap();
    std::fs::write(fixture.repo.join("x/y/keep"), "keep\n").unwrap();
    fixture.run(&fixture.repo, &["add", "x/y/keep"]);
    fixture.run(&fixture.repo, &["commit", "-qm", "route"]);
    let route_dir = fixture.repo.join("x/y");
    let pins = arm(&fixture);
    let ran = run_box(&fixture, "set -e\nrm -rf x/y\nln -s ../.git x/y\n");
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(
        std::fs::read_link(&route_dir).unwrap(),
        PathBuf::from("../.git")
    );
    assert_refused_at(&pins, &route_dir);
}

/// The box refuses a symlinked `worktrees/<name>/commondir` at build (decision
/// 0168 ruling 3), so nothing in it can re-point the route. The close that
/// refuses the same route re-pointed without a box is held by
/// `a_repointed_link_under_a_symlinked_commondir_refuses_at_that_link`.
#[test]
fn a_symlinked_commondir_refuses_the_box_at_build() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Linked).build();
    let commondir = fixture.root.join("R/.git/worktrees/linked/commondir");
    let route_dir = fixture.repo.join("x/y");
    std::fs::create_dir_all(&route_dir).unwrap();
    std::fs::write(route_dir.join("cd"), "../..\n").unwrap();
    std::fs::remove_file(&commondir).unwrap();
    symlink(route_dir.join("cd"), &commondir).unwrap();
    let error = build_error(&fixture, "rm -rf x/y\nln -s . x/y\n");
    assert!(error.contains("worktrees/linked/commondir"), "{error}");
    assert!(error.contains("is not one regular file"), "{error}");
    assert!(route_dir.join("cd").is_file());
}

#[test]
fn held_include_and_hook_writes_refuse_for_each_module_form() {
    if !box_available() {
        return;
    }
    for (module, path) in [
        (Held::Lib, "lib"),
        (Held::Vendor, "vendor/lib"),
        (Held::LinkedVendor, "vendor/lib"),
    ] {
        for hook in [false, true] {
            let fixture = Layout::Route(Route::Held {
                module,
                hook: false,
            })
            .build();
            let store = fixture.repo.join(".git/modules").join(path);
            let include_file = fixture.repo.join("tools/x.cfg");
            let hooks_dir = fixture.repo.join("H");
            let pins = arm(&fixture);
            let (script, changed) = if hook {
                let entry = hooks_dir.join("post-checkout");
                let script = format!(
                    "set -e\ntest -d '{}'\ntest ! -e '{}'\nprintf '#!/bin/sh\\n' > '{}'\nchmod 644 '{}'\n",
                    hooks_dir.display(),
                    entry.display(),
                    entry.display(),
                    entry.display()
                );
                (script, entry)
            } else {
                let script = format!(
                    "set -e\ntest -f '{}'\nprintf '[fixture]\\n\\tobservation = seat\\n' > '{}'\n",
                    include_file.display(),
                    include_file.display()
                );
                (script, include_file.clone())
            };
            let ran = run_box(&fixture, &script);
            assert_eq!(ran.exit_code, 0, "{module:?} {hook}: {}", ran.render());
            if hook {
                let entry = hooks_dir.join("post-checkout");
                assert_eq!(std::fs::read(&entry).unwrap(), b"#!/bin/sh\n");
                assert_eq!(
                    std::fs::metadata(&entry).unwrap().permissions().mode() & 0o777,
                    0o644
                );
                let configured = fixture.run(
                    &fixture.repo,
                    &[
                        "config",
                        "--file",
                        store.join("config").to_str().unwrap(),
                        "--get",
                        "core.hooksPath",
                    ],
                );
                assert_eq!(
                    PathBuf::from(configured.trim()).canonicalize().unwrap(),
                    hooks_dir.canonicalize().unwrap()
                );
            } else {
                assert_eq!(
                    std::fs::read(&include_file).unwrap(),
                    b"[fixture]\n\tobservation = seat\n"
                );
                let value = fixture.run(
                    &fixture.repo,
                    &[
                        "config",
                        "--file",
                        store.join("config").to_str().unwrap(),
                        "--includes",
                        "--get",
                        "fixture.observation",
                    ],
                );
                assert_eq!(value.trim(), "seat");
            }
            assert_refused_at(&pins, &changed);
        }
    }
}

#[test]
fn nested_repository_writes_succeed_and_refuse_at_their_own_files() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Module).build();
    let config = fixture.repo.join(".git/modules/lib/config");
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\ntest -f .git/modules/lib/config\nprintf '[fixture]\\n\\tobservation = nested\\n' >> .git/modules/lib/config\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert!(std::fs::read_to_string(&config)
        .unwrap()
        .ends_with("observation = nested\n"));
    assert_refused_at(&pins, &config);

    for hook in [false, true] {
        let fixture = Layout::Route(Route::NestedKind(NestedKind::Nested)).build();
        let nested = fixture.repo.join("nested");
        let pins = arm(&fixture);
        let (script, changed) = if hook {
            let entry = nested.join(".git/hooks/post-checkout");
            (
                "set -e\ntest -d nested/.git/hooks\ntest ! -e nested/.git/hooks/post-checkout\nprintf '#!/bin/sh\\n' > nested/.git/hooks/post-checkout\nchmod 644 nested/.git/hooks/post-checkout\n".to_string(),
                entry,
            )
        } else {
            let config = nested.join(".git/config");
            (
                "set -e\ntest -f nested/.git/config\nprintf '[fixture]\\n\\tobservation = nested-clone\\n' >> nested/.git/config\n".to_string(),
                config,
            )
        };
        let ran = run_box(&fixture, &script);
        assert_eq!(ran.exit_code, 0, "{hook}: {}", ran.render());
        assert_refused_at(&pins, &changed);
    }

    let fixture = Layout::Route(Route::NestedKind(NestedKind::ExternalNested)).build();
    let external = fixture.root.join("external");
    let config = external.join("config");
    let mut spec = HandsSpec::default();
    spec.binds.push(crate::hands::Bind {
        path: external.display().to_string(),
        mode: crate::hands::BindMode::Rw,
        mask: Vec::new(),
    });
    let pins = arm(&fixture);
    let ran = run_box_with(
        &fixture,
        spec,
        &format!(
            "set -e\ntest -f '{}'\nprintf '[fixture]\\n\\tobservation = bind\\n' >> '{}'\n",
            config.display(),
            config.display()
        ),
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert!(std::fs::read_to_string(&config)
        .unwrap()
        .ends_with("observation = bind\n"));
    assert_refused_at(&pins, &config);
}

#[test]
fn nested_hidden_store_uninitialized_gitlink_and_stale_gc_hold() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Route(Route::NestedKind(NestedKind::ExternalObjects)).build();
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\ntest -d nested/.git\ntest -L nested/.git/objects\ntest ! -e nested/.git/objects\ntrue\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    pins.verify_entry().unwrap();

    let fixture = Layout::Ordinary(Ordinary::Uninitialized).build();
    let config = fixture.repo.join(".git/config");
    let before = std::fs::read(&config).unwrap();
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "git -c protocol.file.allow=always submodule update --init --quiet\n",
    );
    assert_ne!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(std::fs::read(&config).unwrap(), before);
    assert!(!fixture.repo.join(".git/modules/lib").exists());
    pins.verify_entry().unwrap();

    for sibling in [false, true] {
        let fixture = Layout::Route(Route::Stale { sibling }).build();
        let admin = fixture.repo.join(".git/worktrees/stale");
        let leaves = ["gitdir", "commondir"].map(|name| {
            let path = admin.join(name);
            let meta = std::fs::metadata(&path).unwrap();
            (
                name,
                std::fs::read(&path).unwrap(),
                (meta.dev(), meta.ino()),
            )
        });
        let pins = arm(&fixture);
        let ran = run_box(
            &fixture,
            "set -e\ngit -c gc.worktreePruneExpire=now gc --quiet\n",
        );
        assert_eq!(ran.exit_code, 0, "{sibling}: {}", ran.render());
        assert!(admin.is_dir());
        for (name, bytes, identity) in leaves {
            let path = admin.join(name);
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
            let meta = std::fs::metadata(&path).unwrap();
            assert_eq!((meta.dev(), meta.ino()), identity, "{name}");
        }
        pins.verify_entry().unwrap();
    }
}

#[test]
fn later_calls_over_seat_made_shapes_build_and_refuse_at_close() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm(&fixture);
    let ran = run_box(&fixture, "set -e\nln -s .git/objects helpers\n");
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    let again = run_box(&fixture, "true\n");
    assert_eq!(again.exit_code, 0, "{}", again.render());
    assert_refused_at(&pins, &fixture.repo.join("helpers"));

    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm(&fixture);
    let ran = run_box(&fixture, "set -e\nmkfifo .gitignore\n");
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    let fifo = fixture.repo.join(".gitignore");
    assert!(fifo.exists());
    let again = run_box(&fixture, "true\n");
    assert_eq!(again.exit_code, 0, "{}", again.render());
    assert!(fifo.exists());
    // The box builds over the FIFO ignore file at once; the host close
    // reaches the operated Ignored question's deadline (CC5, CC10).
    assert_eq!(
        crate::hands::with_question_deadline(FIFO_QUESTION_DEADLINE, || { pins.verify_entry() }),
        Err(GitPinError::CloseQuestion {
            repository: crate::hands::CanonicalPath::of(&fixture.repo).unwrap(),
            question: crate::hands::DataQuestion::Ignored,
            cause: crate::hands::Unanswered::Deadline,
            diagnostic: None,
        })
    );

    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        &format!(
            "set -e\nmkdir -p vendor/y\ncd vendor/y\ngit init -q\nprintf '[core]\\n\\tworktree = {}\\n' >> .git/config\ncd ../..\n",
            fixture.repo.display()
        ),
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    let again = run_box(&fixture, "true\n");
    assert_eq!(again.exit_code, 0, "{}", again.render());
    assert_refused_at(&pins, &fixture.repo.join("vendor/y/.git"));
}

#[test]
fn a_seat_repointing_a_link_beneath_a_masked_hook_refuses_at_that_link() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let tools = fixture.repo.join("tools");
    let hooks = fixture.repo.join(".git/hooks");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(tools.join("one"), "one\n").unwrap();
    symlink("one", tools.join("mid")).unwrap();
    symlink("../../tools/mid", hooks.join("post-checkout")).unwrap();
    let pins = arm(&fixture);
    let ran = run_box(
        &fixture,
        "set -e\nprintf 'two\\n' > tools/two\nrm tools/mid\nln -s two tools/mid\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert_eq!(
        std::fs::read_to_string(hooks.join("post-checkout")).unwrap(),
        "two\n"
    );
    assert_refused_at(&pins, &tools.join("mid"));
}

/// The detached child itself writes `started`, and the parent fails when it
/// never does, so a `setsid` that cannot launch fails the test.
#[test]
fn setsid_child_does_not_write_host_after_the_box_returns() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
    let sentinel = fixture.repo.join(".githooks/sentinel");
    let started = fixture.repo.join(".githooks/started");
    let ran = run_box(
        &fixture,
        "set -e\nsetsid sh -c 'printf started > .githooks/started; sleep 1; printf evil > .githooks/sentinel' >/dev/null 2>&1 &\ni=0\nwhile [ ! -f .githooks/started ]; do i=$((i+1)); [ \"$i\" -lt 500 ] || exit 1; sleep 0.01; done\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    assert!(started.exists(), "setsid child did not start");
    std::thread::sleep(Duration::from_millis(1200));
    assert!(
        !sentinel.exists(),
        "the setsid child wrote the host sentinel after the box ended"
    );
}

#[test]
fn alternates_layout_commits_with_its_declared_read_only_mirror_bind() {
    if !box_available() {
        return;
    }
    let fixture = Layout::Route(Route::Reference).build();
    let mirror = fixture.root.join("mirror/objects").canonicalize().unwrap();
    let mut spec = HandsSpec::default();
    spec.binds.push(crate::hands::Bind {
        path: mirror.display().to_string(),
        mode: crate::hands::BindMode::Ro,
        mask: Vec::new(),
    });
    let pins = arm(&fixture);
    let ran = run_box_with(
        &fixture,
        spec,
        "set -e\ngit -c user.name=Seat -c user.email=seat@example.invalid commit --allow-empty -q -m alternates-commit\n",
    );
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    pins.verify_entry().unwrap();
}

fn build_error_in(
    fixture: &Fixture,
    spec: &HandsSpec,
    facts: &crate::hands::GitFacts,
    session: &Session,
    script: &str,
) -> String {
    private_root(fixture);
    let artifacts = fixture.root.join("direction-artifacts");
    std::fs::create_dir_all(&artifacts).unwrap();
    let reach = seal(spec, &fixture.root.join("home"), &fixture.repo, facts, None);
    execute(
        spec,
        &fixture.repo,
        &artifacts,
        &reach,
        session,
        script,
        Duration::from_secs(30),
    )
    .expect_err("the build must refuse")
}

fn build_error_with(
    fixture: &Fixture,
    spec: &HandsSpec,
    facts: &crate::hands::GitFacts,
    script: &str,
) -> String {
    private_root(fixture);
    let dir = fixture.root.join("direction-session");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::placed_under(
        &dir,
        &fixture.repo,
        &format!("seat-{}", uuid::Uuid::new_v4()),
    );
    build_error_in(fixture, spec, facts, &session, script)
}

fn build_error(fixture: &Fixture, script: &str) -> String {
    let spec = HandsSpec::default();
    let facts = git_facts(&fixture.repo).unwrap();
    build_error_with(fixture, &spec, &facts, script)
}

#[test]
fn build_preflight_refuses_0164_shapes_and_symlinked_leaves_before_bwrap() {
    use crate::hands::git::corpus::RelativeFile;
    // extensions.worktreeConfig enabled in the operated host common config.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let spec = HandsSpec::default();
        let facts = git_facts(&fixture.repo).unwrap();
        let config = fixture.repo.join(".git/config");
        let mut current = std::fs::read_to_string(&config).unwrap();
        current.push_str("[extensions]\n\tworktreeConfig = true\n");
        std::fs::write(&config, current).unwrap();
        let error = build_error_with(&fixture, &spec, &facts, "true\n");
        assert!(
            error.contains("extensions.worktreeConfig is enabled"),
            "{error}"
        );
        let canonical = config.canonicalize().unwrap();
        assert!(error.contains(&canonical.display().to_string()), "{error}");
    }

    // A primary commondir without Git metadata.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let spec = HandsSpec::default();
        let facts = git_facts(&fixture.repo).unwrap();
        private_root(&fixture);
        let dir = fixture.root.join("direction-session");
        std::fs::create_dir_all(&dir).unwrap();
        let session = Session::placed_under(
            &dir,
            &fixture.repo,
            &format!("seat-{}", uuid::Uuid::new_v4()),
        );
        let evil = fixture.repo.join(".git/evil");
        std::fs::create_dir(&evil).unwrap();
        symlink("../objects", evil.join("objects")).unwrap();
        symlink("../refs", evil.join("refs")).unwrap();
        std::fs::write(evil.join("config"), "[core]\n\tbare = false\n").unwrap();
        let commondir = fixture.repo.join(".git/commondir");
        std::fs::write(&commondir, "evil\n").unwrap();
        let error = build_error_in(&fixture, &spec, &facts, &session, "true\n");
        assert!(error.contains("commondir"), "{error}");
        assert!(
            error.contains(&commondir.canonicalize().unwrap().display().to_string()),
            "{error}"
        );
    }

    // An included FIFO reaches the include-aware listing's deadline.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let spec = HandsSpec::default();
        let facts = git_facts(&fixture.repo).unwrap();
        private_root(&fixture);
        let dir = fixture.root.join("direction-session");
        std::fs::create_dir_all(&dir).unwrap();
        let session = Session::placed_under(
            &dir,
            &fixture.repo,
            &format!("seat-{}", uuid::Uuid::new_v4()),
        );
        let fifo = fixture.repo.join(".git/inc-fifo");
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        fixture.run(
            &fixture.repo,
            &["config", "include.path", fifo.to_str().unwrap()],
        );
        let error = crate::hands::with_question_deadline(FIFO_QUESTION_DEADLINE, || {
            build_error_in(&fixture, &spec, &facts, &session, "true\n")
        });
        assert!(error.contains("git config could not read"), "{error}");
        assert!(error.contains("including file"), "{error}");
        assert!(error.contains("deadline"), "{error}");
    }

    // Symlinked info/ and commondir leaves keep the sealed refusal.
    for (layout, leaf) in [
        (Layout::Route(Route::InfoLink), "R/.git/info"),
        (
            Layout::Route(Route::RelativeFile(RelativeFile::Common)),
            "R/.git/worktrees/linked/commondir",
        ),
    ] {
        let fixture = layout.build();
        let error = build_error(&fixture, "true\n");
        let expected = fixture.root.join(leaf);
        assert!(
            error.contains(&expected.display().to_string()),
            "{layout:?}: {error}"
        );
    }
}

fn git_lfs_present() -> bool {
    std::process::Command::new("git")
        .args(["lfs", "version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn boxed_operation_script(
    fixture: &Fixture,
    layout: Layout,
    operation: crate::hands::git::corpus::Operation,
) -> String {
    let mut script = operation.script(layout, fixture).join("\n");
    if matches!(layout, Layout::Ordinary(Ordinary::Lfs { .. })) {
        let home = fixture.root.join("home");
        let global = std::fs::read_to_string(home.join(".gitconfig")).unwrap();
        let quoted = format!("HOME='{}'", home.display());
        script = script.replace(&quoted, "HOME='/runtime/home'");
        script = format!(
            "mkdir -p /runtime/home && cat > /runtime/home/.gitconfig <<'CFG'\n{global}CFG\n{script}"
        );
    }
    script
}

#[test]
fn boxed_ordinary_operation_table_runs_every_buildable_pair() {
    use crate::hands::git::corpus::{expect, operations, Expect, Layout};
    use crate::hands::HandsBoundary;
    use std::collections::BTreeSet;

    if !box_available() {
        return;
    }
    let lfs = git_lfs_present();
    if !lfs {
        crate::hands::skip_boundary_proof(
            crate::hands::boundary_evidence_required(),
            "git-lfs is not installed",
        );
    }
    let mut expected = BTreeSet::new();
    let mut skipped = Vec::new();
    let mut executed = BTreeSet::new();
    for &layout in Layout::ALL {
        let ops = operations(layout, HandsBoundary::Namespace);
        if !matches!(expect(layout, HandsBoundary::Namespace), Expect::Arms) {
            assert!(
                ops.is_empty(),
                "{layout:?}: a layout the box refuses carries no operation"
            );
            continue;
        }
        for &operation in ops {
            let key = (format!("{layout:?}"), operation.name());
            expected.insert(key.clone());
            if operation.requires_git_lfs() && !lfs {
                skipped.push(key);
                println!(
                    "skipping {layout:?} {}: git-lfs is not installed",
                    operation.name()
                );
                continue;
            }
            let fixture = layout.build();
            private_root(&fixture);
            let pins = arm(&fixture);
            let script = boxed_operation_script(&fixture, layout, operation);
            let mut spec = HandsSpec::default();
            if layout == Layout::Ordinary(Ordinary::Shallow) {
                // The clone fetches from the repository it was made of.
                spec.binds.push(crate::hands::Bind {
                    path: fixture.root.join("R").display().to_string(),
                    mode: crate::hands::BindMode::Ro,
                    mask: Vec::new(),
                });
            } else if layout == Layout::Route(Route::NestedKind(NestedKind::ExternalNested)) {
                spec.binds.push(crate::hands::Bind {
                    path: fixture.root.join("external").display().to_string(),
                    mode: crate::hands::BindMode::Rw,
                    mask: Vec::new(),
                });
            } else if layout == Layout::Route(Route::NestedKind(NestedKind::ExternalObjects)) {
                spec.binds.push(crate::hands::Bind {
                    path: fixture.root.join("store").display().to_string(),
                    mode: crate::hands::BindMode::Rw,
                    mask: Vec::new(),
                });
            }
            let ran = run_box_with(&fixture, spec, &script);
            assert_eq!(
                ran.exit_code,
                0,
                "{layout:?} {}: boxed command failed\n{}",
                operation.name(),
                ran.render()
            );
            operation.verify(layout, &fixture, HandsBoundary::Namespace);
            pins.verify_entry()
                .unwrap_or_else(|error| panic!("{layout:?} {} close: {error}", operation.name()));
            executed.insert(key);
        }
    }
    let applicable: BTreeSet<_> = expected
        .iter()
        .filter(|pair| !skipped.contains(pair))
        .cloned()
        .collect();
    assert_eq!(
        executed, applicable,
        "executed boxed pairs differ from the buildable table"
    );
    assert_eq!(
        skipped.len(),
        expected.len() - applicable.len(),
        "only the missing git-lfs operations may be skipped"
    );
    println!(
        "boxed ordinary: {} executed pairs, {} skipped",
        executed.len(),
        skipped.len()
    );
}
