use super::*;
use crate::hands::git::bounded::read_answer;
use crate::hands::git::corpus::{Layout, Refusal};
use crate::hands::namespace::workspace::GitArmRefusal;
use std::cell::RefCell;
use std::fs;
use std::time::Duration;

fn file<'a>(git: &'a GitEnvironment, path: &'a Path) -> Invocation<'a> {
    Invocation::Engine(EngineInvocation::File {
        git,
        path,
        listing: Listing::OwnFile,
    })
}

#[test]
fn answers_are_whole_and_only_a_success_can_supply_them() {
    let limits = Limits::PRODUCTION;
    assert_eq!(limits.deadline, Duration::from_secs(120));
    assert_eq!(limits.answer_bound, 67_108_864);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    fs::write(&path, "[sample]\n key = text\n").unwrap();
    let mut git = GitEnvironment::capture();
    let invocation = file(&git, &path);
    let answer = b"sample.key\ntext\0";
    let at = Limits {
        answer_bound: answer.len(),
        ..limits
    };
    assert_eq!(
        listing_with(&invocation, at, launch_question),
        ConfigListing::parse(answer, Listing::OwnFile).map_err(Unanswered::Malformed)
    );
    let short = Limits {
        answer_bound: answer.len() - 1,
        ..limits
    };
    assert_eq!(
        listing_with(&invocation, short, launch_question),
        Err(Unanswered::OverBound)
    );
    let read = fs::File::open(dir.path()).unwrap();
    let failed = read_answer(read, limits.answer_bound).unwrap_err();
    assert_eq!(
        listing_with(&invocation, limits, |_, _| Ran::Unanswered(failed)),
        Err(Unanswered::ReadFailed(io::ErrorKind::IsADirectory))
    );
    let nonzero = Ran::Exited {
        status: ExitStatusKind::Code(128),
        stdout: answer.to_vec(),
        first_line: Some("partial".into()),
    };
    assert_eq!(
        listing_with(&invocation, limits, |_, _| nonzero),
        Err(Unanswered::Failed(ExitStatusKind::Code(128)))
    );
    let unsettled = Ran::Unanswered(Unanswered::Unsettled(Unsettled::Stderr));
    assert_eq!(
        listing_with(&invocation, limits, |_, _| unsettled),
        Err(Unanswered::Unsettled(Unsettled::Stderr))
    );
    assert_eq!(
        diagnostic(b"first\nsecond\n".as_slice()),
        Ok(Some("first".into()))
    );
    git.program = dir.path().join("absent").into_os_string();
    assert_eq!(
        listing_with(&file(&git, &path), limits, launch_question),
        Err(Unanswered::NotStarted(io::ErrorKind::NotFound))
    );
}

#[test]
fn a_killed_git_retains_its_signal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    crate::hands::git::corpus::fifo(&path, 0o400);
    let git = GitEnvironment::capture();
    let result = listing_with(&file(&git, &path), Limits::PRODUCTION, |invocation, _| {
        let launched = Launched::question(&mut invocation.argv()).unwrap();
        let status = launched.end().unwrap();
        Ran::Exited {
            status: status.into(),
            stdout: Vec::new(),
            first_line: None,
        }
    });
    assert_eq!(
        result,
        Err(Unanswered::Failed(ExitStatusKind::Signal(libc::SIGKILL)))
    );
}

/// #1088: the full process-table reads of an arm and its close do not grow
/// with the Git questions they ask, and stay within what one attempt takes.
/// Reads are counted, never timed, and no count depends on the host.
#[cfg(target_os = "linux")]
#[test]
fn an_arm_and_its_close_read_the_process_table_no_more_for_more_questions() {
    use crate::hands::git::corpus::Ordinary;
    use brokkr_protocol::test_support::full_table_reads;
    const ONE_ATTEMPT: usize = 4;
    if !crate::process::in_its_own_engine(
        "hands::git::ask::tests::an_arm_and_its_close_read_the_process_table_no_more_for_more_questions",
    ) {
        return;
    }
    let asked = [Ordinary::Plain, Ordinary::ManyModules].map(|layout| {
        let f = Layout::Ordinary(layout).build();
        let git = GitEnvironment::from(&f);
        test_probe::start();
        let read = full_table_reads();
        let pins = GitPins::arm_in(&f.repo, GitPinTrust::Namespace, &git).unwrap();
        pins.verify_entry().unwrap();
        let (questions, reads) = (test_probe::take().len(), full_table_reads() - read);
        assert!(
            questions > 2 * ONE_ATTEMPT,
            "{layout:?}: {questions} questions"
        );
        assert!(
            reads <= ONE_ATTEMPT,
            "{layout:?}: {reads} full reads for {questions} questions"
        );
        questions
    });
    assert!(asked[1] > 2 * asked[0], "{asked:?}");
}

#[test]
fn own_config_enable_cannot_be_masked_by_an_include() {
    let f = Layout::Refusal(Refusal::Masked { linked: false }).build();
    let config = f.repo.join(".git/config");
    assert!(config_file_enables_worktree_config(&config).unwrap());
    for (value, expected) in [("", true), (" =", false)] {
        fs::write(
            &config,
            format!("[extensions]\n worktreeConfig{value}\n[include]\n path = mask.cfg\n"),
        )
        .unwrap();
        assert_eq!(
            config_file_enables_worktree_config(&config).unwrap(),
            expected
        );
    }
    fs::write(
        config.with_file_name("mask.cfg"),
        "[extensions]\n worktreeConfig = yes\n",
    )
    .unwrap();
    assert!(config_file_enables_worktree_config(&config).unwrap());
}

#[test]
fn file_deadlines_identify_the_listing_and_stop_at_first_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    fs::write(&config, "[include]\n path = fifo\n").unwrap();
    crate::hands::git::corpus::fifo(&root.join("fifo"), 0o400);
    for (failed, expected) in [
        (Listing::OwnFile, vec![Listing::OwnFile]),
        (
            Listing::IncludingFile,
            vec![Listing::OwnFile, Listing::IncludingFile],
        ),
    ] {
        let seen = RefCell::new(Vec::new());
        let error = check_file_with(&config, |invocation, limits| {
            seen.borrow_mut().push(invocation.question());
            if failed == Listing::OwnFile {
                Ran::Unanswered(Unanswered::Deadline)
            } else {
                launch_question(
                    invocation,
                    Limits {
                        deadline: Duration::from_millis(500),
                        ..limits
                    },
                )
            }
        })
        .unwrap_err();
        assert_eq!(
            seen.into_inner(),
            expected
                .into_iter()
                .map(EngineQuestion::Decision0164)
                .map(Question::Engine)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            error.get_ref().unwrap().downcast_ref::<GitArmRefusal>(),
            Some(&GitArmRefusal::ConfigUnanswered {
                path: config.clone(),
                listing: failed,
                cause: Unanswered::Deadline
            })
        );
    }
}

#[test]
fn data_stops_at_a_malformed_stage_and_keeps_the_first_git_diagnostic() {
    use crate::hands::git::corpus::Ordinary;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = GitEnvironment::from(&f);
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&f.repo, trust).unwrap();
    let region = Region {
        git: &git,
        pins: &pins,
        trust,
    };
    let repository = CanonicalPath::of(&f.repo).unwrap();
    let bad = |invocation: &Invocation<'_>, _: Limits| {
        assert_eq!(
            invocation.question(),
            Question::Engine(EngineQuestion::Data(DataQuestion::IndexStage))
        );
        Ran::Exited {
            status: ExitStatusKind::Code(0),
            stdout: b"no-tab\0".to_vec(),
            first_line: None,
        }
    };
    assert_eq!(
        data_with(&region, Stage::Arm, Limits::PRODUCTION, bad),
        Err(GitPinError::Arm(ArmRefusal::Question {
            repository: repository.clone(),
            question: Question::Engine(EngineQuestion::Data(DataQuestion::IndexStage)),
            cause: Unanswered::Malformed(AnswerShape::IncompleteRecord),
            diagnostic: None
        }))
    );
    fs::write(f.repo.join(".git/index"), b"bad").unwrap();
    let answer = f.output(
        &f.repo,
        &[
            "--git-dir",
            f.repo.join(".git").to_str().unwrap(),
            "--work-tree",
            f.repo.to_str().unwrap(),
            "ls-files",
            "--stage",
            "-z",
        ],
    );
    assert_eq!(answer.status.code(), Some(128));
    assert_eq!(answer.stdout, b"");
    let diagnostic = String::from_utf8(answer.stderr)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let seen = RefCell::new(Vec::new());
    let result = data_with(
        &region,
        Stage::Close,
        Limits::PRODUCTION,
        |invocation, limits| {
            seen.borrow_mut().push(invocation.question());
            launch_question(invocation, limits)
        },
    );
    assert_eq!(
        seen.into_inner(),
        [Question::Engine(EngineQuestion::Data(
            DataQuestion::IndexStage
        ))]
    );
    assert_eq!(
        result,
        Err(GitPinError::CloseQuestion {
            repository,
            question: DataQuestion::IndexStage,
            cause: Unanswered::Failed(ExitStatusKind::Code(128)),
            diagnostic: Some(diagnostic)
        })
    );
}

#[test]
fn fifo_ignore_deadline_reaps_the_git_that_followed_the_stage() {
    use crate::hands::git::corpus::Ordinary;
    use rustix::process::{waitpid, Pid, WaitOptions};
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = GitEnvironment::from(&f);
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&f.repo, trust).unwrap();
    crate::hands::git::corpus::fifo(&f.repo.join(".gitignore"), 0o400);
    let region = Region {
        git: &git,
        pins: &pins,
        trust,
    };
    let seen = RefCell::new(Vec::new());
    let limits = Limits {
        deadline: Duration::from_millis(500),
        ..Limits::PRODUCTION
    };
    let result = data_with(&region, Stage::Close, limits, |invocation, limits| {
        launch_with(invocation.argv(), limits, |cmd| {
            let child = Launched::question(cmd)?;
            seen.borrow_mut()
                .push((invocation.question(), Pid::from_child(&child.child)));
            Ok(child)
        })
    });
    let calls = seen.into_inner();
    assert_eq!(
        calls
            .iter()
            .map(|(question, _)| question.clone())
            .collect::<Vec<_>>(),
        [
            Question::Engine(EngineQuestion::Data(DataQuestion::IndexStage)),
            Question::Engine(EngineQuestion::Data(DataQuestion::Ignored))
        ]
    );
    for (_, pid) in calls {
        assert!(matches!(
            waitpid(Some(pid), WaitOptions::NOHANG),
            Err(rustix::io::Errno::CHILD)
        ));
    }
    assert_eq!(
        result,
        Err(GitPinError::CloseQuestion {
            repository: CanonicalPath::of(&f.repo).unwrap(),
            question: DataQuestion::Ignored,
            cause: Unanswered::Deadline,
            diagnostic: None
        })
    );
}

fn with_routes<T>(f: &crate::hands::git::corpus::Fixture, run: impl FnOnce(&Routes<'_>) -> T) -> T {
    let git = GitEnvironment::from(f);
    let observed = ObservedEnv::judge(&git.inherited).unwrap();
    run(&Routes {
        git: &git,
        observed: &observed,
        entry: &f.repo,
        trust: GitPinTrust::Namespace,
    })
}

fn check_command(cmd: Command, args: &[&str], extra: &[(&str, &str)]) {
    use std::collections::BTreeMap;
    assert_eq!(cmd.get_program(), "git");
    assert_eq!(cmd.get_args().collect::<Vec<_>>(), args);
    let vars: BTreeMap<_, _> = cmd
        .get_envs()
        .filter_map(|(name, value)| {
            let name = name.to_str()?;
            name.starts_with("GIT_")
                .then(|| (name, value.unwrap().to_str().unwrap()))
        })
        .collect();
    let expected = [
        ("GIT_ATTR_NOSYSTEM", "1"),
        ("GIT_NO_LAZY_FETCH", "1"),
        ("GIT_ALLOW_PROTOCOL", ""),
        ("GIT_CONFIG_NOSYSTEM", "1"),
    ];
    assert_eq!(
        vars,
        expected.into_iter().chain(extra.iter().copied()).collect()
    );
}

#[test]
fn route_questions_pin_programs_without_overriding_direction() {
    use crate::hands::git::corpus::Ordinary;
    use crate::hands::git::SCRUBBED_GIT_CONFIG_ARGS;
    use RouteQuestion::*;
    let mut f = Layout::Ordinary(Ordinary::Plain).build();
    f.env.insert(
        "GIT_CONFIG_PARAMETERS".into(),
        "'fixture.example=value'".into(),
    );
    let config = CanonicalPath::of(&f.repo.join(".git/config")).unwrap();
    let path = config.as_path().to_str().unwrap();
    let pins: Vec<_> = SCRUBBED_GIT_CONFIG_ARGS
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|pair| pair[1] != "core.hooksPath=/dev/null")
        .flatten()
        .copied()
        .collect();
    assert_eq!(pins.len(), 96);
    for pair in pins.as_chunks::<2>().0 {
        let key = pair[1].split_once('=').unwrap().0.to_ascii_lowercase();
        assert!(
            !matches!(
                key.as_str(),
                "include.path" | "core.hookspath" | "core.worktree" | "init.templatedir"
            ) && !key.starts_with("includeif."),
            "{key}"
        );
    }
    let rev = |flag| vec!["rev-parse", "--path-format=absolute", flag];
    with_routes(&f, |routes| {
        for (question, tail) in [
            (GitDir, rev("--absolute-git-dir")),
            (CommonDir, rev("--git-common-dir")),
            (Toplevel, rev("--show-toplevel")),
            (
                HooksPath,
                vec!["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
            ),
            (
                ConfigList,
                vec!["config", "--list", "--show-origin", "--show-scope", "-z"],
            ),
            (
                ConfigFile(config.clone()),
                vec!["config", "--file", path, "--no-includes", "--list", "-z"],
            ),
            (CountObjects, vec!["count-objects", "-v"]),
            (WorktreeList, vec!["worktree", "list", "--porcelain", "-z"]),
            (Version, vec!["version"]),
            (VarGlobal, vec!["var", "GIT_CONFIG_GLOBAL"]),
        ] {
            let cmd = route_argv(routes, &question);
            assert_eq!(cmd.get_current_dir(), Some(f.repo.as_path()));
            check_command(
                cmd,
                &[pins.as_slice(), &tail].concat(),
                &[
                    ("GIT_CEILING_DIRECTORIES", f.root.to_str().unwrap()),
                    ("GIT_CONFIG_PARAMETERS", "'fixture.example=value'"),
                ],
            );
        }
    });
}

#[test]
fn engine_questions_pin_hooks_and_isolate_files_from_the_checkout() {
    use crate::hands::git::corpus::Ordinary;
    use crate::hands::git::SCRUBBED_GIT_CONFIG_ARGS;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = GitEnvironment::from(&f);
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&f.repo, trust).unwrap();
    let region = Region {
        git: &git,
        pins: &pins,
        trust,
    };
    let dir = f.repo.join(".git");
    let config = dir.join("config");
    let common = dir.to_str().unwrap();
    let dirs = ["--git-dir", common, "--work-tree", f.repo.to_str().unwrap()];
    let fixed = SCRUBBED_GIT_CONFIG_ARGS.as_slice();
    assert!(fixed.contains(&"core.hooksPath=/dev/null"));
    let global = ("GIT_CONFIG_GLOBAL", "/dev/null");
    let data = |question| EngineInvocation::Data {
        region: &region,
        question,
    };
    for (invocation, tail) in [
        (
            data(DataQuestion::IndexStage),
            vec!["ls-files", "--stage", "-z"],
        ),
        (
            data(DataQuestion::Ignored),
            vec![
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
            ],
        ),
        (
            EngineInvocation::Guard { pins: &pins, trust },
            vec!["config", "--show-scope", "--null", "--list"],
        ),
    ] {
        let cmd = engine_argv(&invocation);
        assert_eq!(cmd.get_current_dir(), Some(f.repo.as_path()));
        check_command(
            cmd,
            &[fixed, &dirs, &tail].concat(),
            &[global, ("GIT_COMMON_DIR", common)],
        );
    }
    for (listing, flag) in [
        (Listing::OwnFile, "--no-includes"),
        (Listing::IncludingFile, "--includes"),
    ] {
        let cmd = engine_argv(&EngineInvocation::File {
            git: &git,
            path: &config,
            listing,
        });
        let tail = [
            "config",
            "--file",
            config.to_str().unwrap(),
            flag,
            "--null",
            "--list",
        ];
        assert_eq!(cmd.get_current_dir(), None);
        check_command(cmd, &[fixed, &tail].concat(), &[global]);
    }
}

#[test]
fn route_failures_name_the_question_and_only_var_accepts_empty_exit_one() {
    use crate::hands::git::corpus::Ordinary;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    with_routes(&f, |routes| {
        let read = |question: RouteQuestion, code, stdout: &[u8]| {
            let invocation = Invocation::Route {
                routes,
                question: question.clone(),
            };
            routes.read_with(
                invocation,
                |bytes| match question {
                    RouteQuestion::Version => GitVersion::parse(bytes).map(drop),
                    RouteQuestion::ConfigList => ConfigListing::report(bytes).map(drop),
                    RouteQuestion::VarGlobal => answers::global_paths(bytes).map(drop),
                    _ => panic!("unexpected question"),
                },
                |_, _| Ran::Exited {
                    status: ExitStatusKind::Code(code),
                    stdout: stdout.to_vec(),
                    first_line: None,
                },
            )
        };
        use RouteQuestion::{ConfigList, VarGlobal, Version};
        let malformed = |shape| Unanswered::Malformed(shape);
        let one = Unanswered::Failed(ExitStatusKind::Code(1));
        assert_eq!(read(VarGlobal, 1, b""), Ok(()));
        for (question, code, stdout, cause) in [
            (
                Version,
                0,
                b"not a version\n".as_slice(),
                malformed(AnswerShape::UnparsableVersion),
            ),
            (
                ConfigList,
                0,
                b"local\0blob:HEAD:cfg\0x.y\0",
                malformed(AnswerShape::UnknownOrigin),
            ),
            (
                ConfigList,
                0,
                b"other\0file:a\0x.y\0",
                malformed(AnswerShape::UnknownScope),
            ),
            (ConfigList, 1, b"", one.clone()),
            (VarGlobal, 1, b"/config\n", one),
        ] {
            assert_eq!(
                read(question.clone(), code, stdout),
                Err(GitPinError::Arm(ArmRefusal::Question {
                    repository: CanonicalPath::of(&f.repo).unwrap(),
                    question: Question::Route(question),
                    cause,
                    diagnostic: None
                }))
            );
        }
    });
}

#[test]
fn a_reported_worktree_origin_refuses_step_two_at_its_own_path() {
    use crate::hands::git::corpus::Ordinary;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = GitEnvironment::from(&f);
    let observed = ObservedEnv::judge(&git.inherited).unwrap();
    let routes = Routes {
        git: &git,
        observed: &observed,
        entry: &f.repo,
        trust: GitPinTrust::Namespace,
    };
    let common = f.repo.join(".git");
    let reported = f.root.join("outside.worktree");
    let report = format!(
        "worktree\0file:{}\0fixture.observation\nvalue\0",
        reported.display()
    )
    .into_bytes();
    let seen = RefCell::new(Vec::new());
    let error = routes
        .check_operated_with(&common, |invocation, _| {
            seen.borrow_mut().push(invocation.question());
            match invocation.question() {
                Question::Route(RouteQuestion::ConfigFile(_))
                | Question::Engine(EngineQuestion::Decision0164(
                    crate::hands::git::ask::Listing::IncludingFile,
                )) => Ran::Exited {
                    status: ExitStatusKind::Code(0),
                    stdout: Vec::new(),
                    first_line: None,
                },
                Question::Route(RouteQuestion::ConfigList) => Ran::Exited {
                    status: ExitStatusKind::Code(0),
                    stdout: report.clone(),
                    first_line: None,
                },
                other => panic!("unexpected question {other:?}"),
            }
        })
        .unwrap_err();
    assert_eq!(
        error,
        GitPinError::WorktreeConfigEnabled {
            path: CanonicalPath::of(&reported).unwrap(),
        }
    );
    assert_eq!(
        seen.into_inner(),
        vec![
            Question::Route(RouteQuestion::ConfigFile(
                CanonicalPath::of(&common.join("config")).unwrap()
            )),
            Question::Engine(EngineQuestion::Decision0164(
                crate::hands::git::ask::Listing::IncludingFile,
            )),
            Question::Route(RouteQuestion::ConfigList),
        ]
    );
}
