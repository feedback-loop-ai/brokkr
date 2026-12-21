use super::*;
use crate::hands::git::ask::{EngineQuestion, Question, RouteQuestion};
use crate::hands::git::corpus::{NestedKind, Route as Case};

#[test]
fn retained_slashed_modules_charge_roots_and_list_once() {
    for module_kind in [Held::Vendor, Held::LinkedVendor] {
        let (f, pins, questions, module) = retained_module_arm(module_kind);
        assert_retained_records(&f, module_kind, &pins, &questions, &module);
        assert_retained_changes(&f, module_kind, &pins);
    }
}

fn retained_module_arm(module_kind: Held) -> (Fixture, GitPins, Vec<Question>, PathBuf) {
    let f = Layout::Route(Route::Held {
        module: module_kind,
        hook: false,
    })
    .build();
    crate::hands::git::ask::test_probe::start();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let questions = crate::hands::git::ask::test_probe::take();
    let module = canonical(&f.repo.join(".git/modules/vendor/lib"));
    (f, pins, questions, module)
}

fn retained_config_path(f: &Fixture, module_kind: Held) -> PathBuf {
    if module_kind == Held::LinkedVendor {
        canonical(&f.root.join("saved.cfg"))
    } else {
        canonical(&f.repo.join(".git/modules/vendor/lib/config"))
    }
}

fn assert_retained_records(
    f: &Fixture,
    module_kind: Held,
    pins: &GitPins,
    questions: &[Question],
    module: &Path,
) {
    let manifest = pins.direction_manifest().unwrap();
    let owned_by_module = |path: &Path| {
        manifest
            .entries()
            .get(path)
            .map(|entry| {
                entry
                    .owners()
                    .contains(&BudgetOwner::GitDir(module.to_path_buf()))
            })
            .unwrap_or(false)
    };
    assert!(owned_by_module(module), "{module_kind:?}");
    assert!(
        owned_by_module(&retained_config_path(f, module_kind)),
        "{module_kind:?}"
    );
    if module_kind == Held::LinkedVendor {
        let link = canonical(&f.repo.join(".git/modules/vendor/lib/config"));
        assert!(manifest.entries().get(&link).unwrap().is_symlink());
        assert!(owned_by_module(&link), "{module_kind:?}");
    }
    let include = canonical(&f.repo.join("tools/x.cfg"));
    assert!(owned_by_module(&include), "{module_kind:?}");
    let hooks = canonical(&f.repo.join("H"));
    let hooks_entry = manifest.entries().get(&hooks).unwrap();
    assert!(
        hooks_entry
            .owners()
            .contains(&BudgetOwner::Repository(module.to_path_buf())),
        "{module_kind:?}"
    );
    assert!(
        hooks_entry
            .owners()
            .contains(&BudgetOwner::HooksOrTemplate(hooks.clone())),
        "{module_kind:?}"
    );

    let config = retained_config_path(f, module_kind);
    let config_listed = questions
        .iter()
        .filter(|question| {
            matches!(
                question,
                Question::Route(RouteQuestion::ConfigFile(path)) if path.as_path() == config
            )
        })
        .count();
    assert_eq!(config_listed, 1, "{module_kind:?}: {questions:?}");
    let include_listed = questions
        .iter()
        .filter(|question| {
            matches!(
                question,
                Question::Route(RouteQuestion::ConfigFile(path)) if path.as_path() == include
            )
        })
        .count();
    assert_eq!(include_listed, 1, "{module_kind:?}: {questions:?}");
    let data_questions = questions
        .iter()
        .filter(|question| matches!(question, Question::Engine(EngineQuestion::Data(_))))
        .count();
    assert_eq!(data_questions, 2, "{module_kind:?}: {questions:?}");
    for route in [
        RouteQuestion::GitDir,
        RouteQuestion::CommonDir,
        RouteQuestion::Toplevel,
    ] {
        let count = questions
            .iter()
            .filter(|question| matches!(question, Question::Route(which) if *which == route))
            .count();
        assert_eq!(count, 1, "{module_kind:?} {route:?}: {questions:?}");
    }
    pins.verify_entry().unwrap();
}

fn assert_retained_changes(f: &Fixture, module_kind: Held, pins: &GitPins) {
    let store = f.repo.join(".git/modules/vendor/lib");
    let config = retained_config_path(f, module_kind);
    let include = canonical(&f.repo.join("tools/x.cfg"));
    let include_before = std::fs::read(f.repo.join("tools/x.cfg")).unwrap();
    std::fs::write(
        f.repo.join("tools/x.cfg"),
        b"[fixture]\n observation = one\n",
    )
    .unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: include }),
        "{module_kind:?}"
    );
    std::fs::write(f.repo.join("tools/x.cfg"), include_before).unwrap();
    pins.verify_entry().unwrap();

    let hook = f.repo.join("H/post-checkout");
    std::fs::write(&hook, "new\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&hook)
        }),
        "{module_kind:?}"
    );
    std::fs::remove_file(&hook).unwrap();
    pins.verify_entry().unwrap();

    let config_before = std::fs::read(&config).unwrap();
    let mut config_changed = config_before.clone();
    config_changed.extend_from_slice(b"\n[fixture]\n\tobservation = changed\n");
    std::fs::write(&config, &config_changed).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: config.clone()
        }),
        "{module_kind:?}"
    );
    std::fs::write(&config, config_before).unwrap();
    pins.verify_entry().unwrap();

    if module_kind == Held::LinkedVendor {
        let other = f.root.join("other.cfg");
        std::fs::copy(&config, &other).unwrap();
        std::fs::remove_file(store.join("config")).unwrap();
        std::os::unix::fs::symlink(&other, store.join("config")).unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&store.join("config"))
            }),
            "{module_kind:?}"
        );
    }
}

#[test]
fn repository_config_precedes_shared_config_and_a_component_precedes_its_resolution() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let global = f.root.join("home/.gitconfig");
    std::fs::write(&global, crate::hands::git::corpus::observation("shared")).unwrap();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let repo_config = f.repo.join(".git/config");
    let repo_before = std::fs::read(&repo_config).unwrap();
    let global_before = std::fs::read(&global).unwrap();
    let mut repo_after = repo_before.clone();
    repo_after.extend_from_slice(b"\n[fixture]\n\tobservation = repository\n");
    let mut global_after = global_before.clone();
    global_after.extend_from_slice(b"\n[fixture]\n\tobservation = changed\n");
    std::fs::write(&repo_config, repo_after).unwrap();
    std::fs::write(&global, global_after).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&repo_config)
        })
    );

    let f = Layout::Route(Route::Environment(Environment::GlobalLink)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let link = f.root.join("home/.gitconfig");
    let replacement = f.root.join("dot/other");
    std::fs::write(
        &replacement,
        crate::hands::git::corpus::observation("other"),
    )
    .unwrap();
    replace_link(&link, &replacement);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&link)
        })
    );
}

#[test]
fn ignored_nested_git_layouts_match_independent_git_and_close_their_inert_row() {
    for kind in [NestedKind::IgnoredLink, NestedKind::IgnoredCommon] {
        let f = Layout::Route(Case::NestedKind(kind)).build();
        let nested = f.repo.join("nested");
        let hidden = f.repo.join("hidden");
        f.run(&nested, &["config", "fixture.observation", "first"]);
        let rev = |flag: &str| {
            canonical(Path::new(
                f.run(&nested, &["rev-parse", "--path-format=absolute", flag])
                    .trim_end(),
            ))
        };
        assert_eq!(rev("--show-toplevel"), canonical(&nested), "{kind:?}");
        let expected_git = if kind == NestedKind::IgnoredLink {
            canonical(&hidden)
        } else {
            canonical(&nested.join(".git"))
        };
        assert_eq!(rev("--absolute-git-dir"), expected_git, "{kind:?}");
        assert_eq!(rev("--git-common-dir"), canonical(&hidden), "{kind:?}");
        let selected = f.run(
            &nested,
            &["config", "--show-origin", "--get", "fixture.observation"],
        );
        assert!(selected.ends_with("first\n"), "{kind:?}: {selected:?}");
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let config = hidden.join("config");
        let before = std::fs::read(&config).unwrap();
        let after = String::from_utf8(before.clone())
            .unwrap()
            .replace("observation = first", "observation = other");
        std::fs::write(&config, &after).unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&config)
            }),
            "{kind:?}"
        );
        std::fs::write(&config, &before).unwrap();
        pins.verify_entry().unwrap();
    }
}

#[test]
fn large_lfs_objects_and_partial_tmp_writes_close_clean() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = f.repo.join(".git");
    std::fs::create_dir_all(git.join("lfs/objects/ab/cd")).unwrap();
    let object = git.join("lfs/objects/ab/cd/big");
    let file = std::fs::File::create(&object).unwrap();
    file.set_len(2 * 1024 * 1024).unwrap();
    drop(file);
    let pins = arm_fixture(&f, &f.repo).unwrap();
    pins.verify_entry().unwrap();
    let tmp = git.join("lfs/tmp/upload");
    std::fs::create_dir_all(tmp.parent().unwrap()).unwrap();
    std::fs::write(&tmp, "partial").unwrap();
    let later = git.join("lfs/objects/ef/01/later");
    std::fs::create_dir_all(later.parent().unwrap()).unwrap();
    std::fs::write(&later, "object\n").unwrap();
    pins.verify_entry().unwrap();
    let extra = git.join("lfs/extra");
    std::fs::write(&extra, "x\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&extra)
        })
    );
}
