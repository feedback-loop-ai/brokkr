use super::*;
use crate::hands::git::corpus::{
    Environment, Fixture, Held, Intermediate, Layout, ModuleRoute, Ordinary, Refusal, Route,
};
use crate::hands::git::direction::budget::BudgetOwner;
use crate::hands::git::refusal::TemplateEntry;

mod close;
mod comparison;
mod review;

fn arm_fixture(f: &Fixture, at: &Path) -> Result<GitPins, GitPinError> {
    let git = GitEnvironment::from(f);
    GitPins::arm_in(at, GitPinTrust::Namespace, &git)
}

fn canonical(path: &Path) -> PathBuf {
    CanonicalPath::of(path).unwrap().into_path()
}

fn canonical_path(path: &Path) -> CanonicalPath {
    CanonicalPath::of(path).unwrap()
}

#[test]
fn converging_includes_arm_at_exact_shared_and_held_totals() {
    let f = Layout::Route(Route::Converging { overflow: false }).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let manifest = pins.direction_manifest().unwrap();
    let shared = manifest.budget_used(&BudgetOwner::SharedConfig);
    let module = canonical(&f.repo.join(".git/modules/lib"));
    let held = manifest.budget_used(&BudgetOwner::GitDir(module));
    assert_eq!(shared.0, 512, "shared entries: {shared:?}");
    assert_eq!(held.0, 511, "held entries: {held:?}");
    pins.verify_entry().unwrap();
}

#[test]
fn converging_include_overflow_names_the_canonical_second_file() {
    let f = Layout::Route(Route::Converging { overflow: true }).build();
    let expected = canonical(&f.root.join("z/b.cfg"));
    let error = arm_fixture(&f, &f.repo).unwrap_err();
    assert_eq!(
        error,
        GitPinError::DirectionManifestTooLarge {
            path: expected,
            limit: 512,
        }
    );
}

#[test]
fn many_modules_arm() {
    let f = Layout::Ordinary(Ordinary::ManyModules).build();
    let _pins = arm_fixture(&f, &f.repo).unwrap();
}

use crate::hands::git::direction::record::{Barred, Record};

#[test]
fn unreadable_configuration_locations_are_recorded_and_close_refuses_changes() {
    use std::os::unix::fs::PermissionsExt;
    let f = Layout::Route(Route::Environment(Environment::Unreadable)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let home = f.root.join("home");
    let gitconfig = home.join(".gitconfig");
    let config_dir = home.join(".config/git");
    let manifest = pins.direction_manifest().unwrap();
    assert_eq!(
        manifest
            .entries()
            .get(&gitconfig)
            .map(|entry| entry.observed()),
        Some(&Record::Unreadable(Barred::File))
    );
    assert_eq!(
        manifest
            .entries()
            .get(&config_dir)
            .map(|entry| entry.observed()),
        Some(&Record::Unreadable(Barred::Directory))
    );
    pins.verify_entry().unwrap();
    let saved = std::fs::read(&gitconfig).unwrap_or_default();
    let _ = saved;
    // Removing the unreadable file refuses at its canonical path.
    std::fs::remove_file(&gitconfig).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: gitconfig.clone()
        })
    );
    std::fs::write(&gitconfig, "[fixture]\n observation = unreadable\n").unwrap();
    std::fs::set_permissions(&gitconfig, std::fs::Permissions::from_mode(0o000)).unwrap();
    pins.verify_entry().unwrap();
    // Making the file readable refuses.
    std::fs::set_permissions(&gitconfig, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: gitconfig.clone()
        })
    );
    std::fs::set_permissions(&gitconfig, std::fs::Permissions::from_mode(0o000)).unwrap();
    pins.verify_entry().unwrap();
    // Making the directory readable refuses.
    std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: config_dir.clone()
        })
    );
    std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    pins.verify_entry().unwrap();
    // Removing the unreadable directory refuses.
    std::fs::remove_dir(&config_dir).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: config_dir.clone()
        })
    );
    std::fs::create_dir(&config_dir).unwrap();
    std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    pins.verify_entry().unwrap();
    std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&gitconfig, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn device_configuration_locations_are_character_devices_with_no_listing() {
    use std::os::unix::fs::MetadataExt;
    let device = std::fs::symlink_metadata("/dev/null").unwrap();
    for layout in [
        Layout::Route(Route::Environment(Environment::GlobalNull)),
        Layout::Route(Route::Environment(Environment::SystemNull)),
    ] {
        let f = layout.build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let manifest = pins.direction_manifest().unwrap();
        assert_eq!(
            manifest
                .entries()
                .get(Path::new("/dev/null"))
                .map(|entry| entry.observed()),
            Some(&Record::Special {
                format: device.mode() & libc::S_IFMT,
                rdev: device.rdev(),
            })
        );
    }
}

#[test]
fn command_scope_route_values_name_their_variable_by_case() {
    for (setting, variable) in [
        (
            (
                "GIT_CONFIG_COUNT",
                "1",
                "GIT_CONFIG_KEY_0",
                "core.hooksPath",
                "GIT_CONFIG_VALUE_0",
                ":(optional)h",
            ),
            "GIT_CONFIG_KEY_0",
        ),
        (
            (
                "GIT_CONFIG_PARAMETERS",
                "'Core.HooksPath'=':(optional)p'",
                "",
                "",
                "",
                "",
            ),
            "GIT_CONFIG_PARAMETERS",
        ),
    ] {
        let mut f = Layout::Ordinary(Ordinary::Plain).build();
        if !setting.0.is_empty() {
            let pairs = [
                (setting.0, setting.1),
                (setting.2, setting.3),
                (setting.4, setting.5),
            ];
            for (key, value) in pairs {
                if !key.is_empty() {
                    f.set(key, value);
                }
            }
        }
        let error = arm_fixture(&f, &f.repo).unwrap_err();
        assert_eq!(
            error,
            GitPinError::Arm(ArmRefusal::UnsupportedRoute {
                origin: RouteOrigin::Command(variable.to_string()),
                cause: crate::hands::git::refusal::RouteCause::OptionalPath,
            })
        );
    }
}

#[test]
fn data_links_record_their_target_identity_without_walking_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git = root.join("git");
    std::fs::create_dir_all(git.join("lfs")).unwrap();
    for (name, target_name) in [
        ("objects", "store"),
        ("refs", "refs-target"),
        ("logs", "logs-target"),
        ("rr-cache", "rr-target"),
        ("lfs/objects", "lfs-target"),
    ] {
        let target = root.join(target_name);
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("inside"), "x\n").unwrap();
        let link = git.join(name);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
    }
    let read_meta = |path: &Path| std::fs::symlink_metadata(path);
    let manifest = super::direction::DirectionManifest::observe_with(&[&git], &read_meta).unwrap();
    for target_name in [
        "store",
        "refs-target",
        "logs-target",
        "rr-target",
        "lfs-target",
    ] {
        let target = root.join(target_name);
        let meta = std::fs::symlink_metadata(&target).unwrap();
        assert_eq!(
            manifest
                .entries()
                .get(&target)
                .map(|entry| entry.observed()),
            Some(&Record::Identified {
                device: {
                    use std::os::unix::fs::MetadataExt;
                    meta.dev()
                },
                inode: {
                    use std::os::unix::fs::MetadataExt;
                    meta.ino()
                },
            }),
            "{target_name}"
        );
        assert!(!manifest.entries().contains_key(&target.join("inside")));
    }
    for name in ["objects", "refs", "logs", "rr-cache", "lfs/objects"] {
        let link = git.join(name);
        assert!(
            matches!(
                manifest.entries().get(&link).map(|entry| entry.observed()),
                Some(Record::Symlink { .. })
            ),
            "{name}"
        );
    }
}

#[test]
fn store_and_lfs_records_keep_exact_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for with_alternates in [false, true] {
        let git = root.join(if with_alternates {
            "git-alt"
        } else {
            "git-plain"
        });
        std::fs::create_dir_all(git.join("objects/info")).unwrap();
        std::fs::create_dir_all(git.join("objects/pack")).unwrap();
        std::fs::write(git.join("objects/pack/pack-1.pack"), b"pack").unwrap();
        std::fs::create_dir_all(git.join("objects/aa")).unwrap();
        std::fs::write(git.join("objects/aa/bb"), b"loose").unwrap();
        if with_alternates {
            std::fs::write(
                git.join("objects/info/alternates"),
                format!("{}\n", root.join("mirror/objects").display()),
            )
            .unwrap();
        }
        std::fs::create_dir_all(git.join("lfs/objects/ab")).unwrap();
        std::fs::write(git.join("lfs/objects/ab/cd"), b"lfs").unwrap();
        std::fs::write(git.join("lfs/extra"), b"extra").unwrap();
        let read_meta = |path: &Path| std::fs::symlink_metadata(path);
        let manifest =
            super::direction::DirectionManifest::observe_with(&[&git], &read_meta).unwrap();
        let alternates = git.join("objects/info/alternates");
        let alternates_record = manifest
            .entries()
            .get(&alternates)
            .map(|entry| entry.observed());
        if with_alternates {
            assert!(
                matches!(alternates_record, Some(Record::Regular { .. })),
                "alternates present: {alternates_record:?}"
            );
        } else {
            assert_eq!(alternates_record, Some(&Record::Absent));
        }
        assert!(manifest.entries().contains_key(&git.join("objects")));
        assert!(!manifest
            .entries()
            .contains_key(&git.join("objects/pack/pack-1.pack")));
        assert!(!manifest.entries().contains_key(&git.join("objects/aa/bb")));
        assert!(manifest.entries().contains_key(&git.join("lfs")));
        assert!(manifest.entries().contains_key(&git.join("lfs/extra")));
        assert!(!manifest
            .entries()
            .contains_key(&git.join("lfs/objects/ab/cd")));
    }
}

#[test]
fn template_content_records_symlinks_and_refuses_next_step_names() {
    use crate::hands::git::corpus::Refusal;
    for (kind, expected_cause) in [
        (
            Refusal::Template(crate::hands::git::corpus::Template::HooksLink),
            TemplateEntry::Symlink,
        ),
        (
            Refusal::Template(crate::hands::git::corpus::Template::FileLink),
            TemplateEntry::Symlink,
        ),
        (
            Refusal::Template(crate::hands::git::corpus::Template::ObjectsLink),
            TemplateEntry::Symlink,
        ),
        (
            Refusal::Template(crate::hands::git::corpus::Template::Common),
            TemplateEntry::Commondir,
        ),
        (
            Refusal::Template(crate::hands::git::corpus::Template::Alternates),
            TemplateEntry::Alternates,
        ),
        (
            Refusal::Template(crate::hands::git::corpus::Template::Modules),
            TemplateEntry::Modules,
        ),
        (
            Refusal::Template(crate::hands::git::corpus::Template::Worktrees),
            TemplateEntry::Worktrees,
        ),
    ] {
        let f = Layout::Refusal(kind).build();
        let tpl = canonical(&f.root.join("template"));
        let expected = match kind {
            Refusal::Template(crate::hands::git::corpus::Template::HooksLink) => tpl.join("hooks"),
            Refusal::Template(crate::hands::git::corpus::Template::FileLink) => {
                tpl.join("hooks/post-commit")
            }
            Refusal::Template(crate::hands::git::corpus::Template::ObjectsLink) => {
                tpl.join("objects")
            }
            Refusal::Template(crate::hands::git::corpus::Template::Common) => tpl.join("commondir"),
            Refusal::Template(crate::hands::git::corpus::Template::Alternates) => {
                tpl.join("objects/info/alternates")
            }
            Refusal::Template(crate::hands::git::corpus::Template::Modules) => tpl.join("modules"),
            Refusal::Template(crate::hands::git::corpus::Template::Worktrees) => {
                tpl.join("worktrees")
            }
            _ => unreachable!(),
        };
        let error = arm_fixture(&f, &f.repo).unwrap_err();
        match error {
            GitPinError::Arm(ArmRefusal::UnsupportedRoute {
                origin: RouteOrigin::File(path),
                cause: crate::hands::git::refusal::RouteCause::TemplateEntry(entry),
            }) => {
                assert_eq!(entry, expected_cause, "{kind:?}");
                assert_eq!(path.as_path(), expected, "{kind:?}");
            }
            other => panic!("{kind:?}: {other:?}"),
        }
    }
    for kind in [
        crate::hands::git::corpus::Template::Hooks,
        crate::hands::git::corpus::Template::Include,
        crate::hands::git::corpus::Template::Worktree,
    ] {
        let f = Layout::Refusal(Refusal::Template(kind)).build();
        let error = arm_fixture(&f, &f.repo).unwrap_err();
        assert!(
            matches!(error, GitPinError::Arm(ArmRefusal::UnsupportedRoute { .. })),
            "{kind:?}: {error:?}"
        );
    }
    for case in [
        crate::hands::git::corpus::CopyTemplate::Template,
        crate::hands::git::corpus::CopyTemplate::TemplateTree,
        crate::hands::git::corpus::CopyTemplate::TemplateInclude,
        crate::hands::git::corpus::CopyTemplate::TemplateWorktree,
    ] {
        let f = Layout::Route(Route::CopyTemplate(case)).build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        pins.verify_entry().unwrap();
    }
}

fn replace_link(path: &Path, target: &Path) {
    std::fs::remove_file(path).unwrap();
    std::os::unix::fs::symlink(target, path).unwrap();
}

#[test]
fn moved_route_links_refuse_naming_the_link() {
    let cases = [
        (
            Layout::Route(Route::ModuleRoute(ModuleRoute::WorktreeLink)),
            "w",
            "alt",
        ),
        (
            Layout::Route(Route::Intermediate(Intermediate::ConfiguredHooks)),
            ".hk",
            "evil",
        ),
        (
            Layout::Route(Route::Intermediate(Intermediate::DefaultHooks)),
            ".hk2",
            "evil",
        ),
        (
            Layout::Route(Route::Intermediate(Intermediate::LinkedHooks)),
            ".hk3",
            "evil3",
        ),
        (
            Layout::Route(Route::Intermediate(Intermediate::TemplateLink)),
            "tl",
            "evil",
        ),
    ];
    for (layout, link_name, target) in cases {
        let f = layout.build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let link = f.repo.join(link_name);
        replace_link(&link, Path::new(target));
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&link)
            }),
            "{layout:?}"
        );
    }
}

#[test]
fn held_module_configuration_and_hooks_close_refuses_edits_and_additions() {
    use crate::hands::git::corpus::Held;
    let f = Layout::Route(Route::Held {
        module: Held::Lib,
        hook: false,
    })
    .build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let include = f.repo.join("tools/x.cfg");
    let hooks = f.repo.join("H");
    let before = std::fs::read(&include).unwrap();
    std::fs::write(&include, b"[fixture]\n observation = edited\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&include)
        })
    );
    std::fs::write(&include, before).unwrap();
    pins.verify_entry().unwrap();
    let hook = hooks.join("post-checkout");
    std::fs::write(&hook, "created\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&hook)
        })
    );
}

#[test]
fn shared_template_bare_and_empty_settings_arm_without_a_route_and_refuse_edits() {
    for layout in [
        Layout::Route(Route::BareTemplate),
        Layout::Route(Route::EmptyTemplate),
    ] {
        let f = layout.build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let config = canonical(&f.root.join("home/.gitconfig"));
        assert!(pins
            .direction_manifest()
            .unwrap()
            .entries()
            .contains_key(&config));
        let before = std::fs::read(&config).unwrap();
        std::fs::write(
            &config,
            b"[init]\n templateDir =\n[fixture]\n observation = changed\n",
        )
        .unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: config.clone()
            })
        );
        std::fs::write(&config, before).unwrap();
        pins.verify_entry().unwrap();
    }
}

#[test]
fn inactive_include_loop_arms() {
    let f = Layout::Route(Route::IncludeLoop).build();
    std::fs::create_dir_all(f.repo.join("tools")).unwrap();
    std::fs::write(
        f.repo.join("tools/next.cfg"),
        "[fixture]\n observation = next\n",
    )
    .unwrap();
    f.run(&f.repo, &["config", "include.path", "../tools/next.cfg"]);
    crate::hands::git::ask::test_probe::start();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let questions = crate::hands::git::ask::test_probe::take();
    let a = canonical_path(&f.repo.join(".git/a.cfg"));
    let listings = questions
        .iter()
        .filter(|question| {
            matches!(
                question,
                crate::hands::git::ask::Question::Route(
                    crate::hands::git::ask::RouteQuestion::ConfigFile(path)
                ) if *path == a
            )
        })
        .count();
    assert_eq!(listings, 1, "questions: {questions:?}");
    let manifest = pins.direction_manifest().unwrap();
    assert!(manifest
        .entries()
        .contains_key(&canonical(&f.repo.join(".git/a.cfg"))));
    assert!(manifest
        .entries()
        .contains_key(&canonical(&f.repo.join("tools/next.cfg"))));
    pins.verify_entry().unwrap();
}

#[test]
fn shared_ordering_and_ordinary_worktree_additions_close_clean() {
    let f = Layout::Route(Route::SharedOrdering).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    pins.verify_entry().unwrap();

    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    f.run(
        &f.repo,
        &[
            "worktree",
            "add",
            "-b",
            "other",
            &format!("{}", f.root.join("other").display()),
        ],
    );
    pins.verify_entry().unwrap();
}

#[test]
fn worktrees_inside_the_checkout_refuse_at_the_parent_or_child() {
    for sibling in [false, true] {
        let f = Layout::Route(Route::Absolute { sibling }).build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let path = f.repo.join("wt2");
        f.run(
            &f.repo,
            &[
                "worktree",
                "add",
                &format!("{}", path.display()),
                "-b",
                "wt2",
            ],
        );
        let worktrees = f.repo.join(".git/worktrees");
        let expected = if sibling {
            worktrees.join("wt2")
        } else {
            worktrees
        };
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&expected)
            }),
            "sibling={sibling}"
        );
    }
}

#[test]
fn relative_first_worktree_refuses_at_the_rewritten_config() {
    let f = Layout::Route(Route::Relative { added: false }).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    f.run(
        &f.repo,
        &[
            "worktree",
            "add",
            &format!("{}", f.root.join("o").display()),
            "-b",
            "o",
        ],
    );
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&f.repo.join(".git/config"))
        })
    );
}

#[test]
fn registered_module_first_checkout_refuses_at_the_new_parent_or_child() {
    for sibling in [false, true] {
        let f = Layout::Route(Route::Registered { sibling }).build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        f.run(
            &f.repo,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "lib",
            ],
        );
        let modules = f.repo.join(".git/modules");
        let expected = if sibling {
            modules.join("lib")
        } else {
            modules
        };
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&expected)
            }),
            "sibling={sibling}"
        );
    }
}

#[test]
fn gc_prunes_a_stale_worktree_and_closes_clean() {
    for sibling in [false, true] {
        let f = Layout::Route(Route::Stale { sibling }).build();
        std::fs::create_dir_all(f.repo.join(".git/info")).unwrap();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        f.run(&f.repo, &["-c", "gc.worktreePruneExpire=now", "gc"]);
        assert!(!f.repo.join(".git/worktrees/stale").exists());
        assert_eq!(f.repo.join(".git/worktrees").exists(), sibling);
        pins.verify_entry().unwrap();
    }
}

#[test]
fn literal_home_with_tilde_records_global_paths_preserving_the_tilde() {
    let f = Layout::Route(Route::Environment(Environment::HomeTilde)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let home = f.root.join("home/~");
    let dotfile = canonical(&home.join(".gitconfig"));
    // The .config directory is absent, so its canonical missing location is
    // the first missing component under the literal home.
    let config_component = canonical(&home.join(".config/git/config"));
    assert_eq!(config_component, canonical(&home.join(".config")));
    let manifest = pins.direction_manifest().unwrap();
    assert_eq!(
        manifest.entries().get(&dotfile).map(|e| e.observed()),
        Some(&Record::Absent)
    );
    assert_eq!(
        manifest
            .entries()
            .get(&config_component)
            .map(|e| e.observed()),
        Some(&Record::Absent)
    );
    assert!(dotfile.to_string_lossy().contains("/~/"));
    assert!(config_component.to_string_lossy().contains("/~/"));
}

#[test]
fn global_includes_follow_the_spelling_and_close_refuses_edits() {
    let f = Layout::Route(Route::Environment(Environment::GlobalLink)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let spelled = f.root.join("home/inc");
    let target = f.root.join("dot/inc");
    let manifest = pins.direction_manifest().unwrap();
    assert!(manifest.entries().contains_key(&canonical(&spelled)));
    assert!(!manifest.entries().contains_key(&canonical(&target)));
    let before = std::fs::read(&spelled).unwrap();
    std::fs::write(&spelled, b"[fixture]\n observation = edited\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&spelled)
        })
    );
    std::fs::write(&spelled, before).unwrap();
    pins.verify_entry().unwrap();

    for layout in [
        Layout::Route(Route::Environment(Environment::Global)),
        Layout::Route(Route::Environment(Environment::Command)),
    ] {
        let f = layout.build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let include = f.root.join("home/inc");
        let before = std::fs::read(&include).unwrap();
        std::fs::write(&include, b"[fixture]\n observation = edited\n").unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&include)
            }),
            "{layout:?}"
        );
        std::fs::write(&include, before).unwrap();
        pins.verify_entry().unwrap();
    }
}

#[test]
fn absent_system_and_global_locations_refuse_creation() {
    let f = Layout::Route(Route::Environment(Environment::SystemAbsent)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let system = f.root.join("home/absent");
    std::fs::write(&system, "[fixture]\n observation = system\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&system)
        })
    );

    let f = Layout::Route(Route::MissingGlobal).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let dotfile = f.root.join("home/.gitconfig");
    std::fs::write(&dotfile, "[fixture]\n observation = home\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&dotfile)
        })
    );
}

#[test]
fn operated_worktree_extension_enable_refuses_even_when_masked() {
    for linked in [false, true] {
        let f = Layout::Refusal(Refusal::Masked { linked }).build();
        let common = f.root.join("R/.git/config");
        // A competing step-4 or template refusal must not be asked once the
        // operated check refuses.
        let nested = f.repo.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        f.run(&nested, &["init", "-q", "--template=", "-b", "main"]);
        crate::hands::git::ask::test_probe::start();
        let error = arm_fixture(&f, &f.repo).unwrap_err();
        let questions = crate::hands::git::ask::test_probe::take();
        assert!(
            !questions.iter().any(|question| matches!(
                question,
                crate::hands::git::ask::Question::Engine(
                    crate::hands::git::ask::EngineQuestion::Data(_)
                )
            )),
            "linked={linked}: {questions:?}"
        );
        assert!(
            !questions.iter().any(|question| matches!(
                question,
                crate::hands::git::ask::Question::Route(
                    crate::hands::git::ask::RouteQuestion::ConfigFile(path)
                ) if path.as_path().starts_with(f.repo.as_path())
                    && !path
                        .as_path()
                        .starts_with(f.repo.join(".git/config").as_path())
                    && path.as_path() != f.repo.join(".git/config")
            )),
            "linked={linked}: {questions:?}"
        );
        assert_eq!(
            error,
            GitPinError::WorktreeConfigEnabled {
                path: canonical_path(&common)
            },
            "linked={linked}"
        );
    }
    // An explicit empty own value with included false arms.
    let f = Layout::Ordinary(Ordinary::Plain).build();
    std::fs::create_dir_all(f.repo.join(".git")).unwrap();
    f.run(&f.repo, &["config", "extensions.worktreeConfig", ""]);
    std::fs::write(
        f.repo.join(".git/mask.cfg"),
        "[extensions]\n worktreeConfig = false\n",
    )
    .unwrap();
    f.run(&f.repo, &["config", "include.path", "mask.cfg"]);
    let pins = arm_fixture(&f, &f.repo).unwrap();
    pins.verify_entry().unwrap();
}

#[test]
fn per_worktree_extension_refuses_in_other_repositories_and_held_modules() {
    let cases = [
        (Refusal::Sparse { held: false }, "R/.git/modules/lib/config"),
        (Refusal::Sparse { held: true }, "R/.git/modules/lib/config"),
        (Refusal::NestedExtension, "R/nested/.git/config"),
    ];
    for (case, path) in cases {
        let f = Layout::Refusal(case).build();
        let expected = f.root.join(path);
        let error = arm_fixture(&f, &f.repo).unwrap_err();
        assert_eq!(
            error,
            GitPinError::WorktreeConfigEnabled {
                path: canonical_path(&expected)
            },
            "{case:?}"
        );
    }
    let f = Layout::Route(Route::IncludedExtension).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    pins.verify_entry().unwrap();
}

#[test]
fn fifo_index_refuses_before_data_questions_at_arm_and_close() {
    let f = Layout::Refusal(Refusal::FifoIndex).build();
    let index = canonical_path(&f.repo.join(".git/index"));
    let error = arm_fixture(&f, &f.repo).unwrap_err();
    assert_eq!(error, GitPinError::NonRegularIndex { path: index });

    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let index_path = f.repo.join(".git/index");
    std::fs::remove_file(&index_path).unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, &index_path, rustix::fs::Mode::RUSR).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::NonRegularIndex {
            path: canonical_path(&index_path)
        })
    );
}

#[test]
fn invalid_regular_index_refuses_arm_and_close_as_typed_questions() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let top = canonical(&f.repo);
    let index = f.repo.join(".git/index");
    std::fs::write(&index, b"bad").unwrap();
    match pins.verify_entry() {
        Err(GitPinError::CloseQuestion {
            repository,
            question: crate::hands::git::ask::DataQuestion::IndexStage,
            cause:
                crate::hands::git::ask::Unanswered::Failed(
                    crate::hands::git::ask::ExitStatusKind::Code(128),
                ),
            diagnostic: Some(line),
        }) => {
            assert_eq!(repository.as_path(), top);
            assert!(line.contains("index"), "{line}");
        }
        other => panic!("{other:?}"),
    }
    let f = Layout::Refusal(Refusal::TruncatedIndex).build();
    let top = canonical(&f.repo.join("nested"));
    let error = arm_fixture(&f, &f.repo).unwrap_err();
    match error {
        GitPinError::Arm(ArmRefusal::Question {
            repository,
            question:
                crate::hands::git::ask::Question::Engine(crate::hands::git::ask::EngineQuestion::Data(
                    crate::hands::git::ask::DataQuestion::IndexStage,
                )),
            cause:
                crate::hands::git::ask::Unanswered::Failed(
                    crate::hands::git::ask::ExitStatusKind::Code(128),
                ),
            diagnostic: Some(line),
        }) => {
            assert_eq!(repository.as_path(), top);
            assert!(line.contains("index"), "{line}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn walk_scope_skips_ignored_directories_and_never_follows_worktree_links() {
    let f = Layout::Route(Route::DirectoryLinks).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let scope = pins.direction_manifest().unwrap().scope();
    let repo = canonical(&f.repo);
    assert!(scope.contains(&repo.join("src")), "tracked source");
    assert!(scope.contains(&repo.join("untracked")));
    assert!(!scope.contains(&repo.join("empty")), "ignored empty");
    // The isolated read environment pins core.excludesFile to /dev/null,
    // so a directory ignored only by a global excludes file is walked.
    assert!(scope.contains(&repo.join("by-excludes")), "global excludes");
    assert!(!scope.contains(&repo.join("alias")), "tracked symlink");
    assert!(!scope.contains(&repo.join("outside")), "external symlink");
    let build = repo.join("lib/build");
    assert!(!scope.contains(&build), "submodule ignored build");
}

#[test]
fn equal_rewrite_through_a_symlinked_global_file_closes_clean() {
    let f = Layout::Route(Route::Environment(Environment::GlobalLink)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let include = f.root.join("home/inc");
    let bytes = std::fs::read(&include).unwrap();
    let staging = f.root.join("home/inc.new");
    std::fs::write(&staging, &bytes).unwrap();
    std::fs::rename(&staging, &include).unwrap();
    pins.verify_entry().unwrap();
    let mut changed = bytes.clone();
    changed.extend_from_slice(b"\n[fixture]\n observation = changed\n");
    std::fs::write(&staging, &changed).unwrap();
    std::fs::rename(&staging, &include).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&include)
        })
    );
}

#[test]
fn a_file_read_by_shared_and_own_config_refuses_a_relative_hooks_path() {
    use crate::hands::git::corpus::Setting;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let shared = f.root.join("home/shared.cfg");
    std::fs::write(&shared, "[core]\n hooksPath = .h\n").unwrap();
    std::fs::write(
        f.root.join("home/.gitconfig"),
        format!("[include]\n path = {}\n", shared.display()),
    )
    .unwrap();
    f.run(
        &f.repo,
        &["config", "include.path", &format!("{}", shared.display())],
    );
    let error = arm_fixture(&f, &f.repo).unwrap_err();
    assert_eq!(
        error,
        GitPinError::Arm(ArmRefusal::UnsupportedRoute {
            origin: RouteOrigin::File(canonical_path(&shared)),
            cause: crate::hands::git::refusal::RouteCause::RelativeHooksPath,
        })
    );
    for (setting, path) in [
        (Setting::GlobalRelativeHooks, "home/.gitconfig"),
        (Setting::HeldRelativeHooks, "R/.git/modules/lib/config"),
    ] {
        let f = Layout::Refusal(Refusal::Setting(setting)).build();
        let expected = canonical_path(&f.root.join(path));
        let error = arm_fixture(&f, &f.repo).unwrap_err();
        assert_eq!(
            error,
            GitPinError::Arm(ArmRefusal::UnsupportedRoute {
                origin: RouteOrigin::File(expected),
                cause: crate::hands::git::refusal::RouteCause::RelativeHooksPath,
            }),
            "{setting:?}"
        );
    }
}

#[test]
fn template_config_worktree_include_is_recorded_without_the_extension() {
    let f = Layout::Route(Route::CopyTemplate(
        crate::hands::git::corpus::CopyTemplate::TemplateWorktree,
    ))
    .build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let included = f.repo.join("tools/x.cfg");
    assert!(pins
        .direction_manifest()
        .unwrap()
        .entries()
        .contains_key(&canonical(&included)));
    let before = std::fs::read(&included).unwrap();
    std::fs::write(&included, b"[fixture]\n observation = edited\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&included)
        })
    );
    std::fs::write(&included, before).unwrap();
    pins.verify_entry().unwrap();
}

#[test]
fn external_mods_repoint_refuses_at_the_link_and_preserves_both_stores() {
    let f = Layout::Route(Route::ExternalMods).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let gitfile = f.repo.join("lib/.git");
    pins.verify_entry().unwrap();
    let gitfile_bytes = std::fs::read(&gitfile).unwrap();
    let old_store = f.root.join("old/lib");
    let new_store = f.root.join("new/lib");
    let old_config = std::fs::read(old_store.join("config")).unwrap();
    let new_config = std::fs::read(new_store.join("config")).unwrap();
    replace_link(&f.repo.join("mods"), &f.root.join("new"));
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&f.repo.join("mods"))
        })
    );
    assert_eq!(std::fs::read(&gitfile).unwrap(), gitfile_bytes);
    assert_eq!(std::fs::read(old_store.join("config")).unwrap(), old_config);
    assert_eq!(std::fs::read(new_store.join("config")).unwrap(), new_config);
}

#[test]
fn ignored_nested_git_layouts_arm_and_refuse_their_config_edit() {
    use crate::hands::git::corpus::NestedKind;
    for layout in [NestedKind::IgnoredLink, NestedKind::IgnoredCommon] {
        let f = Layout::Route(Route::NestedKind(layout)).build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let config = f.repo.join("hidden/config");
        let before = std::fs::read(&config).unwrap();
        let mut changed = before.clone();
        changed.extend_from_slice(b"\n[fixture]\n\tobservation = edited\n");
        std::fs::write(&config, changed).unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&config)
            }),
            "{layout:?}"
        );
        std::fs::write(&config, before).unwrap();
        pins.verify_entry().unwrap();
    }
}

#[test]
fn cc9_post_arm_flood_refuses_before_additions_and_config_change_wins() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    f.prepare_flood();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    pins.verify_entry().unwrap();
    f.flood(false);
    let expected = canonical(&f.repo.join(".git/info/flood/entry-001"));
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionManifestTooLarge {
            path: expected,
            limit: 512,
        })
    );
    let f = Layout::Ordinary(Ordinary::Plain).build();
    f.prepare_flood();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    f.flood(true);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&f.repo.join(".git/config"))
        })
    );
}

#[test]
fn lfs_first_parent_allowance_is_narrow() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let git = f.repo.join(".git");
    std::fs::create_dir_all(git.join("lfs/objects")).unwrap();
    pins.verify_entry().unwrap();
    let extra = git.join("lfs/extra");
    std::fs::write(&extra, "x\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&extra)
        })
    );
    std::fs::remove_file(&extra).unwrap();
    pins.verify_entry().unwrap();
    // The next arm records the parent the first add created, and later
    // content-addressed objects under it stay clean.
    let second = arm_fixture(&f, &f.repo).unwrap();
    let manifest = second.direction_manifest().unwrap();
    assert!(manifest
        .entries()
        .contains_key(&canonical(&git.join("lfs"))));
    let object = git.join("lfs/objects/ef/01/later");
    std::fs::create_dir_all(object.parent().unwrap()).unwrap();
    std::fs::write(&object, "object\n").unwrap();
    second.verify_entry().unwrap();

    for creation in ["empty", "link"] {
        let f = Layout::Ordinary(Ordinary::Plain).build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let git = f.repo.join(".git");
        if creation == "empty" {
            std::fs::create_dir(git.join("lfs")).unwrap();
        } else {
            let target = f.root.join("lfs-target");
            std::fs::create_dir_all(target.join("objects")).unwrap();
            std::os::unix::fs::symlink(&target, git.join("lfs")).unwrap();
        }
        let error = pins.verify_entry().unwrap_err();
        assert_eq!(
            error,
            GitPinError::DirectionChanged {
                path: canonical(&git.join("lfs"))
            },
            "{creation}"
        );
    }
}

#[test]
fn admin_ipc_socket_is_data_while_other_kinds_are_records() {
    use std::os::unix::fs::symlink;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let ipc = f.repo.join(".git/fsmonitor--daemon.ipc");
    let listener = std::os::unix::net::UnixListener::bind(&ipc).unwrap();
    pins.verify_entry().unwrap();
    drop(listener);
    std::fs::remove_file(&ipc).unwrap();
    pins.verify_entry().unwrap();

    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let ipc = f.repo.join(".git/fsmonitor--daemon.ipc");
    rustix::fs::mkfifoat(rustix::fs::CWD, &ipc, rustix::fs::Mode::RUSR).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&ipc)
        })
    );
    std::fs::remove_file(&ipc).unwrap();
    std::os::unix::net::UnixListener::bind(&ipc).unwrap();
    pins.verify_entry().unwrap();
    drop(std::os::unix::net::UnixListener::bind(&ipc));
    let _ = symlink("target", &ipc);
    let _ = std::fs::remove_file(&ipc);
}

#[test]
fn scope_symlink_beside_a_fifo_ignore_file_refuses_without_asking_git() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let tracked = f.repo.join("src");
    std::fs::rename(&tracked, f.repo.join("src-real")).unwrap();
    std::os::unix::fs::symlink("src-real", &tracked).unwrap();
    let ignore = f.repo.join(".gitignore");
    let _ = std::fs::remove_file(&ignore);
    rustix::fs::mkfifoat(rustix::fs::CWD, &ignore, rustix::fs::Mode::RUSR).unwrap();
    crate::hands::git::ask::test_probe::start();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&tracked)
        })
    );
    let questions = crate::hands::git::ask::test_probe::take();
    assert!(
        !questions.iter().any(|question| matches!(
            question,
            crate::hands::git::ask::Question::Engine(crate::hands::git::ask::EngineQuestion::Data(
                _
            ))
        )),
        "{questions:?}"
    );
    std::fs::remove_file(&ignore).unwrap();
}

#[test]
fn worktrees_parent_and_stale_entry_removal_rules_hold_on_the_host() {
    use std::os::unix::fs::symlink;
    // Initially empty worktrees parent may disappear.
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let worktrees = f.repo.join(".git/worktrees");
    std::fs::create_dir(&worktrees).unwrap();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    std::fs::remove_dir(&worktrees).unwrap();
    pins.verify_entry().unwrap();

    // Parent with a live sibling refuses at the parent.
    let f = Layout::Route(Route::Stale { sibling: true }).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    std::fs::remove_dir_all(f.repo.join(".git/worktrees")).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&f.repo.join(".git/worktrees"))
        })
    );

    // A locked stale entry does not qualify: removing it refuses at the entry.
    let f = Layout::Route(Route::Stale { sibling: false }).build();
    std::fs::create_dir_all(f.repo.join(".git/worktrees/stale")).unwrap();
    std::fs::write(f.repo.join(".git/worktrees/stale/locked"), "locked\n").unwrap();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    std::fs::remove_dir_all(f.repo.join(".git/worktrees/stale")).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&f.repo.join(".git/worktrees/stale"))
        })
    );

    // Replacing the parent by a symlink refuses at the parent.
    let f = Layout::Route(Route::Stale { sibling: false }).build();
    let worktrees = f.repo.join(".git/worktrees");
    let pins = arm_fixture(&f, &f.repo).unwrap();
    std::fs::remove_dir_all(&worktrees).unwrap();
    symlink(f.root.join("elsewhere"), &worktrees).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&worktrees)
        })
    );

    // A changed gitdir refuses at the file.
    let f = Layout::Route(Route::Stale { sibling: false }).build();
    let gitdir = f.repo.join(".git/worktrees/stale/gitdir");
    let pins = arm_fixture(&f, &f.repo).unwrap();
    std::fs::write(&gitdir, b"../../elsewhere/.git\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&gitdir)
        })
    );

    // Disappearance of the external worktree target alone closes clean.
    let f = Layout::Route(Route::Stale { sibling: true }).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    std::fs::remove_dir_all(f.root.join("live")).unwrap();
    pins.verify_entry().unwrap();
}

#[test]
fn held_slashed_modules_arm_and_refuse_their_edits() {
    for module in [Held::Vendor, Held::LinkedVendor] {
        let f = Layout::Route(Route::Held {
            module,
            hook: false,
        })
        .build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let include = f.repo.join("tools/x.cfg");
        let before = std::fs::read(&include).unwrap();
        std::fs::write(&include, b"[fixture]\n observation = edited\n").unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&include)
            }),
            "{module:?}"
        );
        std::fs::write(&include, before).unwrap();
        pins.verify_entry().unwrap();
        let hook = f.repo.join("H/post-checkout");
        std::fs::write(&hook, "new\n").unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&hook)
            }),
            "{module:?}"
        );
    }
}

#[test]
fn shared_config_edit_and_hook_edit_choose_the_earlier_phase() {
    let f = Layout::Route(Route::Held {
        module: Held::Lib,
        hook: false,
    })
    .build();
    let global = f.root.join("home/.gitconfig");
    std::fs::write(&global, "[fixture]\n observation = shared\n").unwrap();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let before = std::fs::read(&global).unwrap();
    std::fs::write(&global, b"[fixture]\n observation = changed\n").unwrap();
    let hook = f.repo.join("H/post-merge");
    std::fs::write(&hook, "new\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&global)
        })
    );
    std::fs::write(&global, before).unwrap();
    std::fs::remove_file(&hook).unwrap();
    pins.verify_entry().unwrap();

    let f = Layout::Route(Route::Held {
        module: Held::Lib,
        hook: true,
    })
    .build();
    let global = f.root.join("home/.gitconfig");
    std::fs::write(&global, "[fixture]\n observation = shared\n").unwrap();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let before = std::fs::read(&global).unwrap();
    std::fs::write(&global, b"[fixture]\n observation = changed\n").unwrap();
    let hook = f.repo.join("H/post-checkout");
    std::fs::write(&hook, "changed hook\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&hook)
        })
    );
    let _ = before;
}

#[test]
fn template_absolute_include_edit_names_the_included_file() {
    let f = Layout::Route(Route::CopyTemplate(
        crate::hands::git::corpus::CopyTemplate::TemplateInclude,
    ))
    .build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let include = f.repo.join("tools/x.cfg");
    std::fs::write(&include, b"[fixture]\n observation = edited\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&include)
        })
    );
}

#[test]
fn nested_gitfile_after_symlink_component_change_names_the_component() {
    for common in [false, true] {
        let f = Layout::Route(Route::Component { common }).build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let component = f.repo.join("x/y");
        std::fs::remove_dir_all(&component).unwrap();
        std::fs::create_dir_all(f.root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(f.root.join("elsewhere"), &component).unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&component)
            }),
            "common={common}"
        );
    }
}

#[test]
fn initialized_module_updates_and_gitlink_commits_close_clean() {
    let f = Layout::Ordinary(Ordinary::Module).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    f.run(
        &f.repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
        ],
    );
    pins.verify_entry().unwrap();
    let lib = f.repo.join("lib");
    std::fs::write(lib.join("d1/a"), "changed\n").unwrap();
    f.run(&lib, &["commit", "-qam", "move"]);
    f.run(&f.repo, &["add", "lib"]);
    f.run(&f.repo, &["commit", "-qm", "gitlink"]);
    pins.verify_entry().unwrap();
}

#[test]
fn shared_store_checkouts_commit_and_close_clean() {
    use crate::hands::git::corpus::Store;
    for store in [Store::NewWorkdir, Store::Classic, Store::Current] {
        let f = Layout::Ordinary(Ordinary::Shared(store)).build();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        std::fs::write(f.repo.join("src/one"), "changed\n").unwrap();
        f.run(&f.repo, &["commit", "-qam", "store commit"]);
        pins.verify_entry().unwrap();
    }
}

#[test]
fn nested_external_objects_link_and_target_identity_are_recorded() {
    use crate::hands::git::corpus::NestedKind;
    use std::os::unix::fs::MetadataExt;
    let f = Layout::Route(Route::NestedKind(NestedKind::ExternalObjects)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let target = f.root.join("store");
    let meta = std::fs::symlink_metadata(&target).unwrap();
    let link = f.repo.join("nested/.git/objects");
    let manifest = pins.direction_manifest().unwrap();
    assert!(matches!(
        manifest
            .entries()
            .get(&canonical(&link))
            .map(|entry| entry.observed()),
        Some(Record::Symlink { .. })
    ));
    assert_eq!(
        manifest
            .entries()
            .get(&canonical(&target))
            .map(|entry| entry.observed()),
        Some(&Record::Identified {
            device: meta.dev(),
            inode: meta.ino()
        })
    );
    assert_eq!(
        manifest
            .entries()
            .get(&canonical(&target.join("info/alternates")))
            .map(|entry| entry.observed()),
        Some(&Record::Absent)
    );
    pins.verify_entry().unwrap();
}

#[test]
fn staged_nested_repository_in_an_ignored_tree_refuses_at_close() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    std::fs::write(f.repo.join(".gitignore"), "target/\n").unwrap();
    f.run(&f.repo, &["add", ".gitignore"]);
    f.run(&f.repo, &["commit", "-qm", "ignore target"]);
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let sub = f.repo.join("target/sub");
    std::fs::create_dir_all(&sub).unwrap();
    f.run(&sub, &["init", "-q", "--template=", "-b", "main"]);
    std::fs::write(sub.join("file"), "nested\n").unwrap();
    f.run(&sub, &["add", "file"]);
    f.run(&sub, &["commit", "-qm", "nested"]);
    f.run(&f.repo, &["add", "-f", "target/sub"]);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&sub.join(".git"))
        })
    );
}

#[test]
fn a_single_owner_include_flood_refuses_within_the_budget() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let dir = f.root.join("home/includes");
    std::fs::create_dir_all(&dir).unwrap();
    let mut global = String::new();
    for index in 0..513 {
        let file = dir.join(format!("i-{index:03}.cfg"));
        std::fs::write(&file, "[fixture]\n observation = one\n").unwrap();
        global.push_str(&format!("[include]\n path = {}\n", file.display()));
    }
    std::fs::write(f.root.join("home/.gitconfig"), global).unwrap();
    let error = arm_fixture(&f, &f.repo).unwrap_err();
    assert!(
        matches!(
            error,
            GitPinError::DirectionManifestTooLarge { limit: 512, .. }
        ),
        "{error:?}"
    );
}

#[test]
fn module_flood_refuses_naming_a_path_in_it() {
    let f = Layout::Refusal(Refusal::ModuleBudget).build();
    let module = canonical(&f.repo.join(".git/modules/lib"));
    match arm_fixture(&f, &f.repo).unwrap_err() {
        GitPinError::DirectionManifestTooLarge { path, limit } => {
            assert_eq!(limit, 512);
            assert!(path.starts_with(&module), "{}", path.display());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn sparse_huge_file_refuses_before_reading_and_empty_dirs_close_clean() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let huge = f.repo.join(".git/info/huge");
    std::fs::create_dir_all(huge.parent().unwrap()).unwrap();
    let file = std::fs::File::create(&huge).unwrap();
    file.set_len(1u64 << 40).unwrap();
    drop(file);
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::DirectionEntryTooLarge {
            path: canonical(&huge),
            limit: 1024 * 1024,
        }
    );
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    for index in 0..2048 {
        std::fs::create_dir(f.repo.join(format!("empty-{index:04}"))).unwrap();
    }
    pins.verify_entry().unwrap();
}

fn assert_converging_overflow(late: bool) {
    let layout = if late {
        Layout::Route(Route::ConvergingLate { overflow: true })
    } else {
        Layout::Route(Route::Converging { overflow: true })
    };
    let f = layout.build();
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::DirectionManifestTooLarge {
            path: canonical(&f.root.join("z/b.cfg")),
            limit: 512,
        },
        "late={late}"
    );
}

#[test]
fn converging_includes_keep_totals_and_crossing_in_both_arrival_orders() {
    let module = |f: &Fixture| canonical(&f.repo.join(".git/modules/lib"));
    for late in [false, true] {
        let layout = if late {
            Layout::Route(Route::ConvergingLate { overflow: false })
        } else {
            Layout::Route(Route::Converging { overflow: false })
        };
        let f = layout.build();
        crate::hands::git::ask::test_probe::start();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let questions = crate::hands::git::ask::test_probe::take();
        let manifest = pins.direction_manifest().unwrap();
        let shared = manifest.budget_used(&BudgetOwner::SharedConfig);
        let held = manifest.budget_used(&BudgetOwner::GitDir(module(&f)));
        assert_eq!(shared.0, 512, "late={late}");
        assert_eq!(held.0, 511, "late={late}");
        let a = canonical_path(&f.root.join("z/a.cfg"));
        let b = canonical_path(&f.root.join("z/b.cfg"));
        for path in [&a, &b] {
            assert!(manifest.entries().contains_key(path.as_path()));
            let count = questions
                .iter()
                .filter(|question| {
                    matches!(
                        question,
                        crate::hands::git::ask::Question::Route(
                            crate::hands::git::ask::RouteQuestion::ConfigFile(file)
                        ) if *file == *path
                    )
                })
                .count();
            assert_eq!(count, 1, "late={late} {path:?}: {questions:?}");
        }
        let tpl = canonical(&f.root.join("tpl"));
        assert!(manifest.entries().contains_key(&tpl));
        assert!(manifest
            .entries()
            .contains_key(&canonical(&tpl.join("config"))));
        // Shared readership decides the owner of both converging files, and
        // the template's content records stay with the template.
        for path in [&f.root.join("z/a.cfg"), &f.root.join("z/b.cfg")] {
            let entry = manifest.entries().get(&canonical(path)).unwrap();
            assert!(
                entry.owners().contains(&BudgetOwner::SharedConfig),
                "{path:?} {:?}",
                entry.owners()
            );
            assert!(
                !entry.owners().contains(&BudgetOwner::GitDir(module(&f))),
                "{path:?} {:?}",
                entry.owners()
            );
        }
        let template_config = manifest
            .entries()
            .get(&canonical(&tpl.join("config")))
            .unwrap();
        assert!(
            template_config
                .owners()
                .contains(&BudgetOwner::HooksOrTemplate(tpl.clone())),
            "{:?}",
            template_config.owners()
        );
        let module_config = manifest
            .entries()
            .get(&canonical(&f.repo.join(".git/modules/lib/config")))
            .unwrap();
        assert!(
            module_config
                .owners()
                .contains(&BudgetOwner::GitDir(module(&f))),
            "{:?}",
            module_config.owners()
        );
        let mut expected_bytes: u64 = [
            f.root.join("home/.gitconfig"),
            f.root.join("z/a.cfg"),
            f.root.join("z/b.cfg"),
        ]
        .iter()
        .map(|path| std::fs::metadata(path).unwrap().len())
        .sum();
        if late {
            for path in [f.root.join("home/x.cfg"), f.root.join("home/y.cfg")] {
                expected_bytes += std::fs::metadata(path).unwrap().len();
            }
        }
        assert_eq!(shared.1, expected_bytes, "late={late}");
        pins.verify_entry().unwrap();
    }
    for late in [false, true] {
        assert_converging_overflow(late);
    }
}

#[test]
fn distinct_bases_share_one_record_and_charge_each_listing_once() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let included = f.repo.join("tools/inc.cfg");
    std::fs::create_dir_all(included.parent().unwrap()).unwrap();
    std::fs::write(&included, "[fixture]\n observation = base\n").unwrap();
    std::fs::create_dir_all(f.repo.join("other")).unwrap();
    std::os::unix::fs::symlink("../tools/inc.cfg", f.repo.join("other/inc.cfg")).unwrap();
    f.run(
        &f.repo,
        &["config", "--add", "include.path", "../tools/inc.cfg"],
    );
    f.run(
        &f.repo,
        &["config", "--add", "include.path", "../other/inc.cfg"],
    );
    let canonical_include = canonical(&included);
    // A pinned arm records the record once and lists each distinct base.
    crate::hands::git::ask::test_probe::start();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let questions = crate::hands::git::ask::test_probe::take();
    let manifest = pins.direction_manifest().unwrap();
    let entry = manifest.entries().get(&canonical_include).unwrap();
    assert_eq!(
        entry.bytes(),
        std::fs::metadata(&included).unwrap().len() as usize
    );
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
    assert_eq!(listings, 2, "questions: {questions:?}");
    pins.verify_entry().unwrap();
}

#[test]
fn non_regular_configuration_locations_are_never_listed() {
    for kind in [
        crate::hands::git::corpus::Special::Directory,
        crate::hands::git::corpus::Special::Socket,
        crate::hands::git::corpus::Special::Fifo,
    ] {
        let f = Layout::Route(Route::Inactive(kind)).build();
        let target = canonical_path(&f.repo.join(".git/target"));
        crate::hands::git::ask::test_probe::start();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let questions = crate::hands::git::ask::test_probe::take();
        let listed = questions.iter().any(|question| {
            matches!(
                question,
                crate::hands::git::ask::Question::Route(
                    crate::hands::git::ask::RouteQuestion::ConfigFile(path)
                ) if *path == target
            )
        });
        assert!(!listed, "{kind:?}: {questions:?}");
        let manifest = pins.direction_manifest().unwrap();
        assert!(
            manifest.entries().contains_key(target.as_path()),
            "{kind:?}"
        );
        pins.verify_entry().unwrap();
    }
}

#[test]
fn step2_route_answers_are_reused_once_per_pair() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    crate::hands::git::ask::test_probe::start();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let questions = crate::hands::git::ask::test_probe::take();
    let config = canonical_path(&f.repo.join(".git/config"));
    let own = questions
        .iter()
        .filter(|question| {
            matches!(
                question,
                crate::hands::git::ask::Question::Route(
                    crate::hands::git::ask::RouteQuestion::ConfigFile(path)
                ) if *path == config
            )
        })
        .count();
    let reports = questions
        .iter()
        .filter(|question| {
            matches!(
                question,
                crate::hands::git::ask::Question::Route(
                    crate::hands::git::ask::RouteQuestion::ConfigList
                )
            )
        })
        .count();
    assert_eq!(own, 1, "questions: {questions:?}");
    assert_eq!(reports, 1, "questions: {questions:?}");
    pins.verify_entry().unwrap();
}

#[test]
fn changed_nested_index_stops_the_close_at_its_exact_question() {
    let f = Layout::Route(Route::NestedKind(
        crate::hands::git::corpus::NestedKind::Nested,
    ))
    .build();
    crate::hands::git::ask::test_probe::start();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let _ = crate::hands::git::ask::test_probe::take();
    let nested = f.repo.join("nested");
    let index = nested.join(".git/index");
    std::fs::write(&index, b"bad").unwrap();
    let independent = f.output(
        &nested,
        &[
            "--git-dir",
            nested.join(".git").to_str().unwrap(),
            "--work-tree",
            nested.to_str().unwrap(),
            "ls-files",
            "--stage",
            "-z",
        ],
    );
    assert_eq!(independent.status.code(), Some(128));
    let line = String::from_utf8(independent.stderr)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    crate::hands::git::ask::test_probe::start();
    let error = pins.verify_entry().unwrap_err();
    let questions = crate::hands::git::ask::test_probe::take();
    let data = |question: &crate::hands::git::ask::Question| match question {
        crate::hands::git::ask::Question::Engine(crate::hands::git::ask::EngineQuestion::Data(
            which,
        )) => Some(*which),
        _ => None,
    };
    let asked: Vec<_> = questions.iter().filter_map(data).collect();
    assert_eq!(
        asked,
        vec![
            crate::hands::git::ask::DataQuestion::IndexStage,
            crate::hands::git::ask::DataQuestion::Ignored,
            crate::hands::git::ask::DataQuestion::IndexStage,
        ]
    );
    assert_eq!(
        error,
        GitPinError::CloseQuestion {
            repository: canonical_path(&nested),
            question: crate::hands::git::ask::DataQuestion::IndexStage,
            cause: crate::hands::git::ask::Unanswered::Failed(
                crate::hands::git::ask::ExitStatusKind::Code(128)
            ),
            diagnostic: Some(line),
        }
    );
}

#[test]
fn module_marker_metadata_error_is_propagated() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let module = git.join("modules/lib");
    std::fs::create_dir_all(&module).unwrap();
    let head = module.join("HEAD");
    std::fs::write(&head, "ref: refs/heads/main\n").unwrap();
    std::fs::write(module.join("config"), "[core]\n\tbare = false\n").unwrap();
    let read_meta = |path: &Path| -> std::io::Result<std::fs::Metadata> {
        if path == head {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        std::fs::symlink_metadata(path)
    };
    assert!(matches!(
        super::super::direction::DirectionManifest::observe_with(&[&git], &read_meta),
        Err(GitPinError::Io {
            path,
            kind: std::io::ErrorKind::PermissionDenied,
            ..
        }) if path.as_path() == head
    ));
}
