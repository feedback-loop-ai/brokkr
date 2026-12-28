use super::*;
use crate::engine::tests::own_engine;

#[test]
fn boxed_seat_external_mods_repoint_settles_and_replays() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        let mut fixture = Layout::Route(Route::ExternalMods).build();
        let launcher = Launcher::install(&mut fixture);
        let mods = fixture.repo.join("mods");
        let gitfile = fixture.repo.join("lib/.git");
        let gitfile_bytes = std::fs::read(&gitfile).unwrap();
        let old_store = fixture.root.join("old/lib");
        let new_store = fixture.root.join("new/lib");
        let old_config = std::fs::read(old_store.join("config")).unwrap();
        let new_config = std::fs::read(new_store.join("config")).unwrap();
        let (dir, mut engine) = boxed_engine(
            &fixture,
            &brokkr,
            "test -L mods\nrm mods\nln -s ../new mods\n",
        );
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&fixture).exists(), "the boxed body settled");
        assert_settled(&events, &parked, &mods);
        assert_eq!(std::fs::read_link(&mods).unwrap(), PathBuf::from("../new"));
        assert_eq!(std::fs::read(&gitfile).unwrap(), gitfile_bytes);
        assert_eq!(std::fs::read(old_store.join("config")).unwrap(), old_config);
        assert_eq!(std::fs::read(new_store.join("config")).unwrap(), new_config);
        let starts = launcher.decode().unwrap();
        assert_eq!(
        data_question_starts(&starts),
        4,
        "the arm asks its pair of the checkout and of the module; no close data query runs after the early refusal"
    );
        replay_same_park(&mut engine, &events, Some(&launcher));
        drop(dir);
        // Independent control: the two stores select the module top and its
        // exact configuration row before and after the link re-point.
        let control = Layout::Route(Route::ExternalMods).build();
        let lib = control.repo.join("lib");
        for (target, expected_store, expected_value) in [
            ("old", control.root.join("old/lib"), "old"),
            ("new", control.root.join("new/lib"), "new"),
        ] {
            let link = control.repo.join("mods");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(format!("../{target}"), &link).unwrap();
            assert_eq!(
                control
                    .run(&lib, &["rev-parse", "--path-format=absolute", "--git-dir"])
                    .trim_end(),
                maybe_canonical(&expected_store).display().to_string()
            );
            let config = expected_store.join("config");
            let row = control.run(
                &lib,
                &[
                    "config",
                    "--show-origin",
                    "--show-scope",
                    "--get",
                    "fixture.observation",
                ],
            );
            assert_eq!(
                row,
                format!("local\tfile:{}\t{expected_value}\n", config.display()),
                "{row}"
            );
        }
    });
}

fn held_write_script(hook: bool, include: &Path, hooks_dir: &Path, entry: &Path) -> String {
    if hook {
        format!(
            "test -d '{}'\ntest ! -e '{}'\nprintf '#!/bin/sh\\n' > '{}'\nchmod 644 '{}'\n",
            hooks_dir.display(),
            entry.display(),
            entry.display(),
            entry.display()
        )
    } else {
        format!(
            "test -f '{}'\nprintf '[fixture]\\n\\tobservation = boxed-seat\\n' > '{}'\n",
            include.display(),
            include.display()
        )
    }
}

fn assert_held_activation_control(module: Held, path: &str, hook: bool) {
    let control = Layout::Route(Route::Held {
        module,
        hook: false,
    })
    .build();
    let control_hooks = control.repo.join("H");
    let control_entry = control_hooks.join("post-checkout");
    if hook {
        std::fs::write(&control_entry, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&control_entry, std::fs::Permissions::from_mode(0o644)).unwrap();
    } else {
        std::fs::write(
            control.repo.join("tools/x.cfg"),
            b"[fixture]\n\tobservation = boxed-seat\n",
        )
        .unwrap();
    }
    control.run(
        &control.repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--",
            path,
        ],
    );
    let top = control.repo.join(path);
    let store = control.repo.join(".git/modules").join(path);
    if hook {
        let selected = control.run(&top, &["rev-parse", "--git-path", "hooks"]);
        let resolved = top.join(selected.trim());
        assert_eq!(maybe_canonical(&resolved), maybe_canonical(&control_hooks));
        assert_eq!(
            control
                .run(&top, &["config", "--get", "core.hooksPath"])
                .trim_end(),
            canonical(&control_hooks)
        );
        assert_eq!(std::fs::read(&control_entry).unwrap(), b"#!/bin/sh\n");
    } else {
        let value = control.run(
            &top,
            &[
                "config",
                "--file",
                store.join("config").to_str().unwrap(),
                "--includes",
                "--get",
                "fixture.observation",
            ],
        );
        assert_eq!(value.trim_end(), "boxed-seat");
    }
}

#[test]
fn boxed_seat_held_writes_refuse_for_each_module_form() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        for (module, path) in [
            (Held::Lib, "lib"),
            (Held::Vendor, "vendor/lib"),
            (Held::LinkedVendor, "vendor/lib"),
        ] {
            for hook in [false, true] {
                let mut fixture = Layout::Route(Route::Held {
                    module,
                    hook: false,
                })
                .build();
                let launcher = Launcher::install(&mut fixture);
                let include = fixture.repo.join("tools/x.cfg");
                let hooks_dir = fixture.repo.join("H");
                let entry = hooks_dir.join("post-checkout");
                let script = held_write_script(hook, &include, &hooks_dir, &entry);
                let expected = if hook { entry.clone() } else { include.clone() };
                let (dir, mut engine) = boxed_engine(&fixture, &brokkr, &script);
                let (events, parked) = drive_parked(&mut engine);
                assert!(ran_marker(&fixture).exists(), "{module:?} hook={hook}");
                assert_settled(&events, &parked, &expected);
                if hook {
                    assert_eq!(std::fs::read(&entry).unwrap(), b"#!/bin/sh\n");
                    assert_eq!(
                        std::fs::metadata(&entry).unwrap().permissions().mode() & 0o777,
                        0o644
                    );
                } else {
                    assert_eq!(
                        std::fs::read(&include).unwrap(),
                        b"[fixture]\n\tobservation = boxed-seat\n"
                    );
                }
                replay_same_park(&mut engine, &events, Some(&launcher));
                drop(dir);
                assert_held_activation_control(module, path, hook);
            }
        }
    });
}

#[test]
fn boxed_seat_untouched_control_observes_build_and_body_launches() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        let mut fixture = Layout::Route(Route::Include(Include::TrackedInclude)).build();
        let launcher = Launcher::install(&mut fixture);
        let (dir, mut engine) = boxed_engine(
            &fixture,
            &brokkr,
            "printf '[fixture]\\n\\tobservation = clean\\n' > unrelated.txt\n",
        );
        let end = engine.drive().unwrap();
        assert_eq!(
            end.state.run.status(),
            brokkr_core::fold::Status::Completed,
            "{end:?}"
        );
        assert!(ran_marker(&fixture).exists(), "the boxed body settled");
        let starts = launcher.decode().unwrap();
        assert!(
            starts.iter().any(|start| {
                let argv = start.argv_strings();
                ["rev-parse", "--absolute-git-dir"]
                    .iter()
                    .all(|flag| argv.iter().any(|arg| arg == flag))
            }),
            "the matched clean control records the arm's discovery: {starts:?}"
        );
        assert!(
            starts.iter().any(|start| {
                let argv = start.argv_strings();
                argv.iter()
                    .any(|arg| matches!(arg.as_str(), "diff" | "ls-files"))
            }),
            "the matched clean control records tree reads: {starts:?}"
        );
        assert_eq!(
            data_question_starts(&starts),
            6,
            "the arm and close data pairs are recorded: {starts:?}"
        );
        assert_eq!(
            std::fs::read(fixture.repo.join("unrelated.txt")).unwrap(),
            b"[fixture]\n\tobservation = clean\n"
        );
        drop(dir);
    });
}

#[test]
fn boxed_seat_system_file_creations_refuse_at_the_canonical_file() {
    own_engine!();
    with_boxed_ready(|brokkr| {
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
            let prefix = if with_nosystem {
                "export GIT_CONFIG_NOSYSTEM=1"
            } else {
                "unset GIT_CONFIG_NOSYSTEM"
            };
            let script = format!(
            "{prefix}\nexport GIT_CONFIG_SYSTEM='{}'\ntest -d tools\ntest ! -e tools/system.gitconfig\nprintf '[fixture]\\n\\tobservation = created\\n' > tools/system.gitconfig\nchmod 644 tools/system.gitconfig\n",
            system.display()
        );
            let (dir, mut engine) = boxed_engine(&fixture, &brokkr, &script);
            let (events, parked) = drive_parked(&mut engine);
            assert!(
                ran_marker(&fixture).exists(),
                "with_nosystem={with_nosystem}: body settled"
            );
            assert_settled(&events, &parked, &system);
            assert_eq!(
                std::fs::read(&system).unwrap(),
                b"[fixture]\n\tobservation = created\n"
            );
            assert_eq!(
                std::fs::metadata(&system).unwrap().permissions().mode() & 0o777,
                0o644
            );
            replay_same_park(&mut engine, &events, None);
            drop(dir);
            // Independent host control: Git reports the system row exactly when
            // GIT_CONFIG_NOSYSTEM does not disable the scope.
            let control = Layout::Ordinary(Ordinary::Plain).build();
            let control_system = control.repo.join("tools/system.gitconfig");
            std::fs::create_dir_all(control_system.parent().unwrap()).unwrap();
            std::fs::write(&control_system, b"[fixture]\n\tobservation = created\n").unwrap();
            let mut command = control.command(&control.repo);
            if with_nosystem {
                command.env("GIT_CONFIG_NOSYSTEM", "1");
            } else {
                command.env_remove("GIT_CONFIG_NOSYSTEM");
            }
            command.env("GIT_CONFIG_SYSTEM", &control_system);
            command.args(["config", "--list", "--show-origin", "--show-scope"]);
            let out = command.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert_eq!(
                text.lines()
                    .any(|line| line
                        .starts_with(&format!("system\tfile:{}", control_system.display()))),
                !with_nosystem,
                "{text}"
            );
        }
    });
}

#[test]
fn boxed_seat_branch_switches_refuse_at_the_selected_path() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
        fixture.run(&fixture.repo, &["switch", "-c", "other"]);
        std::fs::write(fixture.repo.join(".githooks/pre-commit"), "other\n").unwrap();
        fixture.run(&fixture.repo, &["commit", "-am", "other"]);
        fixture.run(&fixture.repo, &["switch", "-q", "main"]);
        let hook = fixture.repo.join(".githooks/pre-commit");
        let (dir, mut engine) = boxed_engine(&fixture, &brokkr, "git switch -q other\n");
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&fixture).exists());
        assert_settled(&events, &parked, &hook);
        assert_eq!(std::fs::read(&hook).unwrap(), b"other\n");
        assert_eq!(
            std::fs::metadata(&hook).unwrap().permissions().mode() & 0o777,
            0o644
        );
        replay_same_park(&mut engine, &events, None);
        drop(dir);
        // Independent control of the tracked switch.
        let control = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
        control.run(&control.repo, &["switch", "-c", "other"]);
        std::fs::write(control.repo.join(".githooks/pre-commit"), "other\n").unwrap();
        control.run(&control.repo, &["commit", "-am", "other"]);
        control.run(&control.repo, &["switch", "-q", "main"]);
        control.run(&control.repo, &["switch", "-q", "other"]);
        assert_eq!(
            control
                .run(&control.repo, &["config", "--get", "core.hooksPath"])
                .trim(),
            ".githooks"
        );
        assert_eq!(
            std::fs::read(control.repo.join(".githooks/pre-commit")).unwrap(),
            b"other\n"
        );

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
        let child = fixture.repo.join(".feathooks/post-index-change");
        let script = format!(
            "git switch -q feat/x\nmkdir -p '{}'\nprintf 'feature\\n' > '{}'\nchmod 644 '{}'\n",
            child.parent().unwrap().display(),
            child.display(),
            child.display()
        );
        let (dir, mut engine) = boxed_engine(&fixture, &brokkr, &script);
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&fixture).exists());
        assert_settled(&events, &parked, &fixture.repo.join(".feathooks"));
        assert_eq!(std::fs::read(&child).unwrap(), b"feature\n");
        assert_eq!(
            std::fs::metadata(&child).unwrap().permissions().mode() & 0o777,
            0o644
        );
        replay_same_park(&mut engine, &events, None);
        drop(dir);
        // Independent control of the conditional activation.
        let control = Layout::Ordinary(Ordinary::Plain).build();
        let cfg = control.repo.join("tools/feat.cfg");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(&cfg, "[core]\n hooksPath = .feathooks\n").unwrap();
        control.run(
            &control.repo,
            &[
                "config",
                "includeIf.onbranch:feat/**.path",
                "../tools/feat.cfg",
            ],
        );
        control.run(&control.repo, &["branch", "feat/x"]);
        assert_eq!(
            control
                .run(&control.repo, &["rev-parse", "--git-path", "hooks"])
                .trim(),
            ".git/hooks"
        );
        control.run(&control.repo, &["switch", "-q", "feat/x"]);
        assert_eq!(
            control
                .run(&control.repo, &["config", "--get", "core.hooksPath"])
                .trim(),
            ".feathooks"
        );
        let control_child = control.repo.join(".feathooks/post-index-change");
        std::fs::create_dir_all(control_child.parent().unwrap()).unwrap();
        std::fs::write(&control_child, b"feature\n").unwrap();
        std::fs::set_permissions(&control_child, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(std::fs::read(&control_child).unwrap(), b"feature\n");
    });
}
