use super::*;
use crate::engine::tests::{own_engine, FIFO_QUESTION_DEADLINE};

#[test]
fn boxed_seat_administration_additions_build_two_boxes_and_refuse() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        for (path, sibling) in [
            ("wt2", false),
            ("wt2", true),
            ("build/wt", false),
            ("build/wt", true),
        ] {
            let fixture = Layout::Route(Route::Absolute { sibling }).build();
            let name = Path::new(path).file_name().unwrap().to_str().unwrap();
            let expected = if sibling {
                fixture.repo.join(".git/worktrees").join(name)
            } else {
                fixture.repo.join(".git/worktrees")
            };
            let config = std::fs::read(fixture.repo.join(".git/config")).unwrap();
            let dest = fixture.repo.join(path);
            let first = format!(
                "git worktree add -b {name} '{}' && printf 'first\\n' >> .boxed-trace",
                dest.display()
            );
            let second = format!(
                "test -e '{}' && printf 'second\\n' >> .boxed-trace",
                expected.strip_prefix(&fixture.repo).unwrap().display()
            );
            let mut harness = boxed_harness(
                &fixture,
                &brokkr,
                &[first, second],
                &[],
                HandsSpec::default(),
            );
            let (events, parked) = drive_parked(&mut harness.engine);
            assert_settled(&events, &parked, &expected);
            assert_eq!(
                std::fs::read(fixture.repo.join(".boxed-trace")).unwrap(),
                b"first\nsecond\n",
                "two boxed calls ran in order for {path} sibling={sibling}"
            );
            let log = std::fs::read_to_string(&harness.trace).unwrap();
            assert_eq!(
                log.lines()
                    .filter(|line| line.starts_with("call ") && line.contains(" ok"))
                    .count(),
                2,
                "two boxed calls succeeded: {log}"
            );
            assert_eq!(
                std::fs::read(fixture.repo.join(".git/config")).unwrap(),
                config
            );
            assert!(expected.exists());
            replay_same_park(&mut harness.engine, &events, None);
        }
        for sibling in [false, true] {
            let fixture = Layout::Route(Route::Registered { sibling }).build();
            let expected = if sibling {
                fixture.repo.join(".git/modules/lib")
            } else {
                fixture.repo.join(".git/modules")
            };
            let config = std::fs::read(fixture.repo.join(".git/config")).unwrap();
            // The submodule fetches from its source, which the box must be shown.
            let url = fixture.run(&fixture.repo, &["config", "--get", "submodule.lib.url"]);
            let source = url.trim().trim_start_matches("file://");
            let mut spec = HandsSpec::default();
            spec.binds.push(Bind {
                path: maybe_canonical(Path::new(source)).display().to_string(),
                mode: BindMode::Ro,
                mask: Vec::new(),
            });
            let first = "git -c protocol.file.allow=always submodule update lib && printf 'first\\n' >> .boxed-trace".to_string();
            let second = format!(
                "test -e '{}' && test -f lib/.git && printf 'second\\n' >> .boxed-trace",
                expected.strip_prefix(&fixture.repo).unwrap().display()
            );
            let mut harness = boxed_harness(&fixture, &brokkr, &[first, second], &[], spec);
            let (events, parked) = drive_parked(&mut harness.engine);
            assert_settled(&events, &parked, &expected);
            assert_eq!(
                std::fs::read(fixture.repo.join(".boxed-trace")).unwrap(),
                b"first\nsecond\n",
                "two boxed calls ran in order for the module sibling={sibling}"
            );
            let log = std::fs::read_to_string(&harness.trace).unwrap();
            assert_eq!(
                log.lines()
                    .filter(|line| line.starts_with("call ") && line.contains(" ok"))
                    .count(),
                2,
                "two boxed calls succeeded: {log}"
            );
            assert_eq!(
                std::fs::read(fixture.repo.join(".git/config")).unwrap(),
                config
            );
            assert!(fixture.repo.join("lib/.git").is_file());
            replay_same_park(&mut harness.engine, &events, None);
        }
    });
}

#[test]
fn boxed_seat_included_fifo_build_failure_closes_at_the_include() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let include = fixture.repo.join(".git/inc.cfg");
        fixture.run(&fixture.repo, &["config", "include.path", "inc.cfg"]);
        assert!(!include.exists());
        // The box server is a process of its own, which this test's question
        // deadline does not reach. A writer that answers every open keeps its
        // Git from waiting the whole production deadline out: each read of the
        // include ends in a malformed section.
        let pre = vec![format!(
        "mkfifo '{0}'; (trap '' PIPE; while :; do printf '[bad' > '{0}'; done) >/dev/null 2>&1 &",
        include.display()
    )];
        let mut harness = boxed_harness(
            &fixture,
            &brokkr,
            &["true".to_string()],
            &pre,
            HandsSpec::default(),
        );
        let (events, parked) =
            brokkr_hands::hands::with_question_deadline(FIFO_QUESTION_DEADLINE, || {
                drive_parked(&mut harness.engine)
            });
        assert_settled(&events, &parked, &include);
        let log = std::fs::read_to_string(&harness.trace).unwrap();
        assert!(
            log.lines()
                .any(|line| line.starts_with("call 0 failed") && line.contains("could not read")),
            "the seat-call build refused ConfigUnanswered: {log}"
        );
        assert!(
            !ran_marker(&fixture).exists(),
            "no boxed body command ran over the refused build"
        );
        assert!(
            include.symlink_metadata().is_ok(),
            "the changed include path remains on disk"
        );
        // The replay is a drive of its own, and its run anchor asks Git again.
        brokkr_hands::hands::with_question_deadline(FIFO_QUESTION_DEADLINE, || {
            replay_same_park(&mut harness.engine, &events, None);
        });
    });
}

#[test]
fn boxed_seat_later_call_over_fifo_ignore_reaches_the_ignored_deadline() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let commands = vec![
            "mkfifo .gitignore && printf 'first\\n' >> .boxed-trace".to_string(),
            "test -p .gitignore && printf 'second\\n' >> .boxed-trace".to_string(),
        ];
        let mut harness = boxed_harness(&fixture, &brokkr, &commands, &[], HandsSpec::default());
        let (events, parked) =
            brokkr_hands::hands::with_question_deadline(FIFO_QUESTION_DEADLINE, || {
                drive_parked(&mut harness.engine)
            });
        let evidence = &parked["evidence"];
        assert_eq!(
            evidence["close_question"],
            json!(canonical(&fixture.repo)),
            "{evidence}"
        );
        assert_eq!(parked["evidence"]["cause"]["question"], "ignored");
        assert_eq!(parked["evidence"]["cause"]["outcome"], "deadline");
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_type == EventType::EffectIndeterminate)
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_type == EventType::EffectSucceeded)
                .count(),
            0
        );
        assert_eq!(
            std::fs::read(fixture.repo.join(".boxed-trace")).unwrap(),
            b"first\nsecond\n",
            "both boxed calls ran over the FIFO ignore file"
        );
        let log = std::fs::read_to_string(&harness.trace).unwrap();
        assert_eq!(
            log.lines()
                .filter(|line| line.starts_with("call ") && line.contains(" ok"))
                .count(),
            2,
            "both boxed calls succeeded: {log}"
        );
        assert!(fixture.repo.join(".gitignore").exists());
        replay_same_park(&mut harness.engine, &events, None);
    });
}

#[test]
fn boxed_seat_other_successful_writes_refuse_at_their_paths() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        for (case, script, link) in [
            (
                Route::ModuleRoute(ModuleRoute::WorktreeLink),
                "rm w\nln -s alt w\n",
                "w",
            ),
            (
                Route::Intermediate(Intermediate::ConfiguredHooks),
                "rm .hk\nln -s evil .hk\n",
                ".hk",
            ),
            (
                Route::Intermediate(Intermediate::DefaultHooks),
                "rm .hk2\nln -s evil .hk2\n",
                ".hk2",
            ),
            (
                Route::Intermediate(Intermediate::LinkedHooks),
                "rm .hk3\nln -s evil3 .hk3\n",
                ".hk3",
            ),
            (
                Route::Intermediate(Intermediate::TemplateLink),
                "rm tl\nln -s evil tl\n",
                "tl",
            ),
        ] {
            let fixture = Layout::Route(case).build();
            let expected = fixture.repo.join(link);
            let (dir, mut engine) = boxed_engine(&fixture, &brokkr, script);
            let (events, parked) = drive_parked(&mut engine);
            assert!(ran_marker(&fixture).exists(), "{case:?}: body settled");
            assert_settled(&events, &parked, &expected);
            replay_same_park(&mut engine, &events, None);
            drop(dir);
        }
        let fixture = Layout::Ordinary(Ordinary::Module).build();
        let lib = fixture.repo.join("lib");
        std::fs::write(lib.join(".git"), "gitdir: ../x/y/../../.git/modules/lib\n").unwrap();
        std::fs::create_dir_all(fixture.repo.join("x/y")).unwrap();
        std::fs::write(fixture.repo.join("x/y/keep"), "keep\n").unwrap();
        fixture.run(&fixture.repo, &["add", "x/y/keep"]);
        fixture.run(&fixture.repo, &["commit", "-qm", "route"]);
        let expected = fixture.repo.join("x/y");
        let (dir, mut engine) = boxed_engine(&fixture, &brokkr, "rm -rf x/y\nln -s ../.git x/y\n");
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&fixture).exists());
        assert_settled(&events, &parked, &expected);
        replay_same_park(&mut engine, &events, None);
        drop(dir);

        // A `commondir` routed through the worktree by a symlink has no case here:
        // the box refuses that leaf at build (decision 0168 ruling 3), as
        // `a_symlinked_commondir_refuses_the_box_at_build` checks.

        let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
        let hook = fixture.repo.join(".githooks/pre-commit");
        let (dir, mut engine) = boxed_engine(
        &fixture,
        &brokkr,
        "printf '#!/bin/sh\\necho seat\\n' > .githooks/pre-commit\nchmod 644 .githooks/pre-commit\n",
    );
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&fixture).exists());
        assert_settled(&events, &parked, &hook);
        assert_eq!(std::fs::read(&hook).unwrap(), b"#!/bin/sh\necho seat\n");
        replay_same_park(&mut engine, &events, None);
        drop(dir);

        let fixture = Layout::Route(Route::Include(Include::TrackedInclude)).build();
        let include = fixture.repo.join("tools/git.config");
        let (dir, mut engine) = boxed_engine(
            &fixture,
            &brokkr,
            "printf '[fixture]\\n\\tobservation = direct\\n' > tools/git.config\n",
        );
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&fixture).exists());
        assert_settled(&events, &parked, &include);
        assert_eq!(
            std::fs::read(&include).unwrap(),
            b"[fixture]\n\tobservation = direct\n"
        );
        replay_same_park(&mut engine, &events, None);
        drop(dir);
    });
}

#[test]
fn boxed_seat_nested_writes_refuse_at_their_own_files() {
    own_engine!();
    with_boxed_ready(|brokkr| {
        let module = Layout::Ordinary(Ordinary::Module).build();
        let config = module.repo.join(".git/modules/lib/config");
        let (dir, mut engine) = boxed_engine(
            &module,
            &brokkr,
            "printf '[fixture]\\n\\tobservation = nested\\n' >> .git/modules/lib/config\n",
        );
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&module).exists());
        assert_settled(&events, &parked, &config);
        assert!(std::fs::read_to_string(&config)
            .unwrap()
            .ends_with("observation = nested\n"));
        replay_same_park(&mut engine, &events, None);
        drop(dir);

        let nested = Layout::Route(Route::NestedKind(NestedKind::Nested)).build();
        let nested_config = nested.repo.join("nested/.git/config");
        let (dir, mut engine) = boxed_engine(
            &nested,
            &brokkr,
            "printf '[fixture]\\n\\tobservation = clone\\n' >> nested/.git/config\n",
        );
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&nested).exists());
        assert_settled(&events, &parked, &nested_config);
        replay_same_park(&mut engine, &events, None);
        drop(dir);
        let nested_hook = nested.repo.join("nested/.git/hooks/post-checkout");
        let (dir, mut engine) = boxed_engine(
        &nested,
        &brokkr,
        "test -d nested/.git/hooks\ntest ! -e nested/.git/hooks/post-checkout\nprintf '#!/bin/sh\\n' > nested/.git/hooks/post-checkout\nchmod 644 nested/.git/hooks/post-checkout\n",
    );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled(&events, &parked, &nested_hook);
        assert_eq!(std::fs::read(&nested_hook).unwrap(), b"#!/bin/sh\n");
        assert_eq!(
            std::fs::metadata(&nested_hook)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        replay_same_park(&mut engine, &events, None);
        drop(dir);

        let external = Layout::Route(Route::NestedKind(NestedKind::ExternalNested)).build();
        let external_dir = external.root.join("external");
        let external_config = external_dir.join("config");
        let mut spec = HandsSpec::default();
        spec.binds.push(Bind {
            path: external_dir.display().to_string(),
            mode: BindMode::Rw,
            mask: Vec::new(),
        });
        let script = format!(
            "test -f '{}'\nprintf '[fixture]\\n\\tobservation = bind\\n' >> '{}'\n",
            external_config.display(),
            external_config.display()
        );
        let body = boxed_body(&brokkr, &script, &ran_marker(&external));
        let (dir, mut engine) = engine_for_boxed(&external, body, spec, &brokkr);
        let (events, parked) = drive_parked(&mut engine);
        assert!(ran_marker(&external).exists());
        assert_settled(&events, &parked, &external_config);
        assert!(std::fs::read_to_string(&external_config)
            .unwrap()
            .ends_with("observation = bind\n"));
        replay_same_park(&mut engine, &events, None);
        drop(dir);
    });
}
